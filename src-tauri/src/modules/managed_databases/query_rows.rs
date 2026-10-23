use super::*;

impl QueryStream<'_> {
    pub(super) async fn statement(
        &mut self,
        connection: &mut MySqlConnection,
        session: &Session,
        sql: String,
    ) -> AppResult<()> {
        self.planned_statement(connection, session, sql, false)
            .await
    }
    pub(super) async fn planned_statement(
        &mut self,
        connection: &mut MySqlConnection,
        session: &Session,
        sql: String,
        text_protocol: bool,
    ) -> AppResult<()> {
        self.reusable = false;
        if text_protocol {
            // The planner only marks a complete, bounded stored-function DDL.
            // MySQL cannot prepare CREATE/DROP FUNCTION; send that one validated
            // statement using text protocol under the same owned query task.
            self.send(DatabaseQueryPayload::Columns {
                columns: Vec::new(),
            })
            .await?;
            let result = connection
                .execute(sqlx::AssertSqlSafe(sql).into_sql_str())
                .await
                .map_err(query_error)?;
            session.transaction.write().state = if connection.in_transaction() {
                DatabaseTransactionState::Active
            } else {
                DatabaseTransactionState::Idle
            };
            self.statements_completed += 1;
            return self
                .send(DatabaseQueryPayload::ResultEnd {
                    rows: 0,
                    affected_rows: result.rows_affected().to_string(),
                })
                .await;
        }
        let statement = connection
            .prepare(sqlx::AssertSqlSafe(sql).into_sql_str())
            .await
            .map_err(query_error)?;
        let columns = query_values::columns(statement.columns());
        self.send(DatabaseQueryPayload::Columns { columns }).await?;
        let mut rows = connection.fetch_many(statement.query());
        let mut affected = 0u64;
        let mut batch = Vec::new();
        let mut batch_bytes = 0usize;
        let mut count = 0u32;
        while let Some(item) = rows.try_next().await.map_err(query_error)? {
            let row = match item {
                Either::Left(result) => {
                    affected = affected.saturating_add(result.rows_affected());
                    continue;
                }
                Either::Right(row) => row,
            };
            if self.rows >= MAX_QUERY_ROWS {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "结果已达到 10000 行上限，会话已关闭",
                ));
            }
            let values = query_values::row(&row)?;
            let size = serde_json::to_vec(&values)
                .map_err(|_| limit("无法编码结果行"))?
                .len();
            // Leave room for frame labels, separators and sequence ids.
            if size > MAX_FRAME_BYTES - 2048 {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "单行结果超过 254 KiB 上限，会话已关闭",
                ));
            }
            if !batch.is_empty()
                && (batch.len() >= 200 || batch_bytes + size > MAX_FRAME_BYTES - 2048)
            {
                self.send(DatabaseQueryPayload::Rows {
                    rows: std::mem::take(&mut batch),
                })
                .await?;
                batch_bytes = 0;
            }
            self.rows += 1;
            count += 1;
            batch_bytes += size + 1;
            batch.push(values);
            if batch.len() == 200 {
                self.send(DatabaseQueryPayload::Rows {
                    rows: std::mem::take(&mut batch),
                })
                .await?;
                batch_bytes = 0;
            }
        }
        drop(rows);
        session.transaction.write().state = if connection.in_transaction() {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        self.statements_completed += 1;
        if !batch.is_empty() {
            self.send(DatabaseQueryPayload::Rows { rows: batch })
                .await?;
        }
        self.send(DatabaseQueryPayload::ResultEnd {
            rows: count,
            affected_rows: affected.to_string(),
        })
        .await?;
        Ok(())
    }
}
