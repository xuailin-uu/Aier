use super::super::{table_edit, table_metadata};
use super::*;
use sqlx::Arguments;

impl QueryStream<'_> {
    pub(super) async fn execute_table(
        &mut self,
        connection: &mut MySqlConnection,
        session: &Session,
        operation: Arc<TableWork>,
    ) -> AppResult<()> {
        // Input serialization and JSON/number validation share the existing four
        // bounded blocking slots, and their joins stay owned by the session worker.
        let input = operation.clone();
        self.cpu(move || match input.as_ref() {
            TableWork::Save(request) => table_edit::budget(request),
            TableWork::Preview(request) => {
                if !table_edit::encoded_within(request, 64 * 1024)
                    || !table_metadata::hash_valid(&request.original_hash)
                {
                    return Err(invalid("originalKey", "预览定位参数无效或超过 64 KiB"));
                }
                Ok(())
            }
            TableWork::Browse(_) => Ok(()),
        })
        .await?;
        let (database, table) = match operation.as_ref() {
            TableWork::Browse(r) => (&r.database, &r.table),
            TableWork::Save(r) => (&r.database, &r.table),
            TableWork::Preview(r) => (&r.database, &r.table),
        };
        self.reusable = false;
        let raw = table_metadata::read(connection, database, table).await?;
        session.transaction.write().state = if connection.in_transaction() {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        // Metadata reads have been completely drained. Pure validation failures
        // from here do not discard a previously active user transaction.
        self.reusable = true;
        let mut definition = self.cpu(move || raw.finish()).await?;
        match operation.as_ref() {
            TableWork::Browse(request) => {
                let count_sql = format!(
                    "SELECT CAST(COUNT(*) AS SIGNED) FROM {}",
                    table_metadata::qualified(&definition)
                );
                let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count_sql))
                    .fetch_one(&mut *connection)
                    .await
                    .map_err(query_error)?;
                definition.total_rows = Some(total.to_string());
                let mut fields: Vec<_> = definition
                    .columns
                    .iter()
                    .map(|column| table_metadata::quote(&column.name))
                    .collect();
                if definition.editable {
                    fields.push(format!(
                        "{} AS `__toolbox_row_hash`",
                        table_metadata::fingerprint(&definition)
                    ));
                }
                let order = if definition.key_columns.is_empty() {
                    String::new()
                } else {
                    format!(
                        " ORDER BY {}",
                        definition
                            .key_columns
                            .iter()
                            .map(|name| table_metadata::quote(name))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                };
                let sql = format!(
                    "SELECT {} FROM {}{order} LIMIT {} OFFSET {}",
                    fields.join(","),
                    table_metadata::qualified(&definition),
                    request.page_size.unwrap_or(200),
                    request.offset
                );
                self.send(DatabaseQueryPayload::TableInfo { definition })
                    .await?;
                self.statement(connection, session, sql).await
            }
            TableWork::Save(request) => {
                table_edit::schema(&definition, &request.schema_hash)?;
                let metadata = definition.clone();
                let input = operation.clone();
                let prepared = self
                    .cpu(move || {
                        let TableWork::Save(request) = input.as_ref() else {
                            return Err(invalid("changes", "变更请求无效"));
                        };
                        table_edit::prepare(&metadata, request)
                    })
                    .await?;
                self.save_changes(connection, session, &definition, request, prepared)
                    .await
            }
            TableWork::Preview(request) => {
                self.preview_value(connection, session, &definition, request)
                    .await
            }
        }
    }

    pub(super) async fn cpu<T: Send + 'static>(
        &self,
        operation: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let slot = self
            .inner
            .repository
            .blocking_slots()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        {
            let mut blocking = self.work.task.blocking.lock().await;
            if blocking.is_some() {
                return Err(busy());
            }
            *blocking = Some(tokio::task::spawn_blocking(move || {
                let _slot = slot;
                let _ = sender.send(operation());
            }));
        }
        let result = receiver
            .await
            .map_err(|_| invalid("changes", "表数据校验任务失败"));
        // Await by mutable reference while the handle stays in its lifecycle
        // owner. Cancellation drops only this wait, never the owned handle.
        drain_blocking(&self.work.task).await?;
        result?
    }

    async fn save_changes(
        &mut self,
        connection: &mut MySqlConnection,
        session: &Session,
        definition: &DatabaseTableDefinition,
        request: &SaveDatabaseTableRequest,
        prepared: Vec<table_edit::PreparedChange>,
    ) -> AppResult<()> {
        let table = table_metadata::qualified(definition);
        let predicate = definition
            .key_columns
            .iter()
            .map(|name| format!("{} <=> ?", table_metadata::quote(name)))
            .collect::<Vec<_>>()
            .join(" AND ");
        // Only one potentially long row-fingerprint expression is retained per
        // batch; never multiply a wide table expression by 100 pending changes.
        let lookup = format!(
            "SELECT {} AS row_hash FROM {table} WHERE {predicate} LIMIT 2 FOR UPDATE",
            table_metadata::fingerprint(definition)
        );
        let own_transaction = session.transaction.read().mode
            == DatabaseTransactionMode::AutoCommit
            && !connection.in_transaction();
        self.reusable = false;
        let old_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut *connection)
            .await
            .map_err(query_error)?;
        let strict = old_mode.split(',').any(|mode| mode == "STRICT_ALL_TABLES");
        if !strict {
            let mode = if old_mode.is_empty() {
                "STRICT_ALL_TABLES".into()
            } else {
                format!("{old_mode},STRICT_ALL_TABLES")
            };
            sqlx::query("SET SESSION sql_mode=?")
                .bind(mode)
                .execute(&mut *connection)
                .await
                .map_err(query_error)?;
        }
        if !connection.in_transaction() {
            connection
                .execute("START TRANSACTION")
                .await
                .map_err(query_error)?;
        }
        // Opening the actual table inside the transaction holds its metadata
        // lock. Re-read the schema after that barrier, before applying any row.
        connection
            .execute(sqlx::AssertSqlSafe(table_edit::metadata_barrier(definition)).into_sql_str())
            .await
            .map_err(query_error)?;
        let locked =
            table_metadata::read(connection, &definition.database, &definition.table).await?;
        let locked = self.cpu(move || locked.finish()).await?;
        table_edit::schema(&locked, &request.schema_hash)?;
        let mut result = DatabaseTableSaveResult {
            inserted: 0,
            updated: 0,
            deleted: 0,
            committed: false,
        };
        for change in prepared {
            match change {
                table_edit::PreparedChange::Insert { sql, arguments } => {
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                        .execute(&mut *connection)
                        .await
                        .map_err(query_error)?
                        .rows_affected();
                    if affected != 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "新增结果不符合单行预算，变更已停止",
                        ));
                    }
                    result.inserted += 1;
                }
                table_edit::PreparedChange::Update {
                    sql,
                    arguments,
                    key_arguments,
                    original_hash,
                } => {
                    self.lock_original(connection, &lookup, key_arguments, &original_hash)
                        .await?;
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                        .execute(&mut *connection)
                        .await
                        .map_err(query_error)?
                        .rows_affected();
                    if affected > 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "更新影响范围超出单行，变更已停止",
                        ));
                    }
                    result.updated += 1;
                }
                table_edit::PreparedChange::Delete {
                    sql,
                    arguments,
                    key_arguments,
                    original_hash,
                } => {
                    self.lock_original(connection, &lookup, key_arguments, &original_hash)
                        .await?;
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                        .execute(&mut *connection)
                        .await
                        .map_err(query_error)?
                        .rows_affected();
                    if affected != 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "目标行已变化，删除已停止",
                        ));
                    }
                    result.deleted += 1;
                }
            }
            self.statements_completed += 1;
        }
        if !strict {
            sqlx::query("SET SESSION sql_mode=?")
                .bind(old_mode)
                .execute(&mut *connection)
                .await
                .map_err(query_error)?;
        }
        if own_transaction {
            self.commit_sent = true;
            connection.execute("COMMIT").await.map_err(query_error)?;
            result.committed = true;
        }
        session.transaction.write().state = if connection.in_transaction() {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        self.table_save = Some(result);
        Ok(())
    }
    async fn lock_original(
        &self,
        connection: &mut MySqlConnection,
        sql: &str,
        arguments: sqlx::mysql::MySqlArguments,
        expected: &str,
    ) -> AppResult<()> {
        let hashes: Vec<Option<String>> =
            sqlx::query_scalar_with(sqlx::AssertSqlSafe(sql), arguments)
                .fetch_all(connection)
                .await
                .map_err(query_error)?;
        if hashes.len() != 1 || hashes[0].as_deref() != Some(expected) {
            return Err(AppErrorDto::new(
                "database.conflict",
                "目标行已被修改、删除或无法唯一定位；请刷新核对后重新编辑",
            ));
        }
        Ok(())
    }
    async fn preview_value(
        &mut self,
        connection: &mut MySqlConnection,
        session: &Session,
        definition: &DatabaseTableDefinition,
        request: &PreviewDatabaseCellRequest,
    ) -> AppResult<()> {
        table_edit::schema(definition, &request.schema_hash)?;
        if !definition.editable {
            return Err(AppErrorDto::new(
                "database.unsupported_operation",
                "没有可靠定位键，不能加载完整单元格",
            ));
        }
        let column = definition
            .columns
            .iter()
            .find(|column| column.name == request.column)
            .ok_or_else(|| invalid("column", "预览字段不存在"))?;
        if !table_metadata::preview_type(&column.data_type) {
            return Err(AppErrorDto::new(
                "database.unsupported_operation",
                "当前仅为文本和 JSON 加载完整预览",
            ));
        }
        let (predicate, mut arguments) = table_edit::key(definition, &request.original_key)?;
        arguments
            .add(request.original_hash.as_str())
            .map_err(|_| invalid("originalHash", "摘要无法编码"))?;
        let name = table_metadata::quote(&column.name);
        let sql = format!(
            "SELECT LEFT(CAST(CONVERT({name} USING utf8mb4) AS BINARY),1048577) AS value,CAST(OCTET_LENGTH(CONVERT({name} USING utf8mb4)) AS UNSIGNED) AS total_bytes FROM {} WHERE {predicate} AND {}=? LIMIT 2",
            table_metadata::qualified(definition),
            table_metadata::fingerprint(definition)
        );
        self.reusable = false;
        let rows = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
            .fetch_all(&mut *connection)
            .await
            .map_err(query_error)?;
        if rows.len() != 1 {
            return Err(AppErrorDto::new(
                "database.conflict",
                "预览目标已变化，请刷新后重试",
            ));
        }
        let row = &rows[0];
        let bytes: Option<Vec<u8>> = row.try_get("value").map_err(query_error)?;
        let total: Option<u64> = row.try_get("total_bytes").map_err(query_error)?;
        let is_null = bytes.is_none();
        let bytes = bytes.unwrap_or_default();
        let total = total.unwrap_or(0);
        let truncated = total > MAX_TABLE_PREVIEW_BYTES as u64;
        let mut end = bytes.len().min(MAX_TABLE_PREVIEW_BYTES);
        let text = loop {
            match std::str::from_utf8(&bytes[..end]) {
                Ok(text) => break text,
                Err(_)
                    if truncated
                        && bytes.len().min(MAX_TABLE_PREVIEW_BYTES).saturating_sub(end) < 3
                        && end > 0 =>
                {
                    end -= 1
                }
                Err(_) => {
                    return Err(AppErrorDto::new(
                        "database.unsupported_operation",
                        "长值无法保真转换为 UTF-8，保留只读预览",
                    ));
                }
            }
        };
        self.send(DatabaseQueryPayload::CellPreview {
            column: request.column.clone(),
            original_hash: request.original_hash.clone(),
            total_bytes: total.to_string(),
            truncated,
            is_null,
        })
        .await?;
        let mut offset = 0;
        while offset < text.len() {
            let mut end = (offset + 16 * 1024).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            self.send(DatabaseQueryPayload::CellPreviewChunk {
                text: text[offset..end].into(),
            })
            .await?;
            offset = end;
        }
        session.transaction.write().state = if connection.in_transaction() {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        self.statements_completed = 1;
        Ok(())
    }
}
