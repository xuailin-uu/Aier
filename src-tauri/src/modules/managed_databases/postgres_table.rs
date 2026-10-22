use super::domain::{
    DatabaseColumnEdit, DatabaseEditValue, DatabaseRowChange, DatabaseTableColumn,
    DatabaseTableDefinition, DatabaseTableSaveResult, DatabaseTransactionMode,
    DatabaseTransactionState, MAX_EDIT_VALUE_BYTES, MAX_TABLE_CHANGE_BYTES, MAX_TABLE_CHANGES,
    MAX_TABLE_PREVIEW_BYTES, MAX_TABLE_SCHEMA_COLUMNS, PreviewDatabaseCellRequest,
    SaveDatabaseTableRequest, invalid, validate_database_name,
};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::managed_databases::postgres::{PostgresSession, db_error};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use futures::TryStreamExt;
use sha2::{Digest, Sha256};
use sqlx::{
    Arguments, Executor, Row, SqlSafeStr,
    postgres::{PgArguments, PgConnection},
};
use std::collections::HashSet;

pub(super) fn validate_save_request(request: &SaveDatabaseTableRequest) -> AppResult<()> {
    if request.changes.is_empty() || request.changes.len() > MAX_TABLE_CHANGES {
        return Err(invalid("changes", "每次保存应为 1—100 行变更"));
    }
    validate_database_name(&request.database)?;
    validate_database_name(&request.table)?;
    validate_database_name(
        request
            .schema
            .as_deref()
            .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?,
    )?;
    let mut bytes = 0usize;
    for change in &request.changes {
        bytes = bytes.saturating_add(256);
        let mut add_edits = |edits: &[DatabaseColumnEdit]| -> AppResult<()> {
            if edits.len() > 255 {
                return Err(invalid("values", "变更字段超过 255 项预算"));
            }
            for edit in edits {
                validate_database_name(&edit.column)?;
                bytes = bytes.saturating_add(edit.column.len()).saturating_add(32);
                match &edit.value {
                    DatabaseEditValue::Scalar { value } => {
                        if value.len() > MAX_EDIT_VALUE_BYTES {
                            return Err(invalid("value", "单个编辑值最多 256 KiB"));
                        }
                        bytes = bytes.saturating_add(value.len());
                    }
                    DatabaseEditValue::Binary { base64 } => {
                        if base64.len() > MAX_EDIT_VALUE_BYTES * 4 / 3 + 4 {
                            return Err(invalid("value", "单个编辑值最多 256 KiB"));
                        }
                        bytes = bytes.saturating_add(base64.len());
                    }
                    DatabaseEditValue::Null | DatabaseEditValue::Default => {
                        bytes = bytes.saturating_add(1)
                    }
                }
                if bytes > MAX_TABLE_CHANGE_BYTES {
                    return Err(invalid("changes", "表变更超过 1 MiB 预算"));
                }
            }
            Ok(())
        };
        match change {
            DatabaseRowChange::Insert { values } => add_edits(values)?,
            DatabaseRowChange::Update {
                original_key,
                original_hash,
                values,
            } => {
                if !hash_valid(original_hash) {
                    return Err(invalid("originalHash", "原始行摘要无效"));
                }
                add_edits(original_key)?;
                add_edits(values)?;
            }
            DatabaseRowChange::Delete {
                original_key,
                original_hash,
            } => {
                if !hash_valid(original_hash) {
                    return Err(invalid("originalHash", "原始行摘要无效"));
                }
                add_edits(original_key)?;
            }
        }
    }
    Ok(())
}

pub(super) fn validate_save_request_sqlite(request: &SaveDatabaseTableRequest) -> AppResult<()> {
    if request.schema.is_some() {
        return Err(invalid("schema", "SQLite 表请求不能指定 Schema"));
    }
    let mut normalized = request.clone();
    normalized.schema = Some("main".into());
    validate_save_request(&normalized)
}

pub(super) fn validate_preview_request(request: &PreviewDatabaseCellRequest) -> AppResult<()> {
    if request.original_key.is_empty()
        || request.original_key.len() > 16
        || !hash_valid(&request.original_hash)
    {
        return Err(invalid("originalKey", "预览定位参数无效或超过预算"));
    }
    validate_database_name(&request.database)?;
    validate_database_name(
        request
            .schema
            .as_deref()
            .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?,
    )?;
    validate_database_name(&request.table)?;
    validate_database_name(&request.column)?;
    let bytes = request.original_key.iter().fold(0usize, |size, edit| {
        size.saturating_add(edit.column.len())
            .saturating_add(match &edit.value {
                DatabaseEditValue::Scalar { value } => value.len(),
                DatabaseEditValue::Binary { base64 } => base64.len(),
                DatabaseEditValue::Null | DatabaseEditValue::Default => 1,
            })
            .saturating_add(32)
    });
    if bytes > 64 * 1024 {
        return Err(invalid("originalKey", "预览定位参数超过 64 KiB"));
    }
    Ok(())
}

pub(super) fn validate_preview_request_sqlite(
    request: &PreviewDatabaseCellRequest,
) -> AppResult<()> {
    if request.schema.is_some() {
        return Err(invalid("schema", "SQLite 单元格请求不能指定 Schema"));
    }
    let mut normalized = request.clone();
    normalized.schema = Some("main".into());
    validate_preview_request(&normalized)
}

fn hash_valid(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn pg_cast(column: &DatabaseTableColumn) -> Option<&'static str> {
    match column.native_type.as_str() {
        "BOOL" => Some("boolean"),
        "INT2" => Some("smallint"),
        "INT4" => Some("integer"),
        "INT8" => Some("bigint"),
        "NUMERIC" => Some("numeric"),
        "FLOAT4" => Some("real"),
        "FLOAT8" => Some("double precision"),
        "TEXT" => Some("text"),
        "VARCHAR" => Some("varchar"),
        "BPCHAR" => Some("bpchar"),
        "DATE" => Some("date"),
        "TIME" => Some("time without time zone"),
        "TIMESTAMP" => Some("timestamp without time zone"),
        "TIMESTAMPTZ" => Some("timestamp with time zone"),
        "UUID" => Some("uuid"),
        "JSON" => Some("json"),
        "JSONB" => Some("jsonb"),
        _ => None,
    }
}

fn validate_scalar(column: &DatabaseTableColumn, value: &str) -> AppResult<()> {
    if value.len() > MAX_EDIT_VALUE_BYTES {
        return Err(invalid("value", "单个编辑值最多 256 KiB"));
    }
    let valid = match column.native_type.as_str() {
        "BOOL" => matches!(value, "0" | "1"),
        "INT2" => value.parse::<i16>().is_ok(),
        "INT4" => value.parse::<i32>().is_ok(),
        "INT8" => value.parse::<i64>().is_ok(),
        "NUMERIC" => decimal_valid(
            value,
            column.numeric_precision.unwrap_or(1000),
            column.numeric_scale.unwrap_or(1000),
        ),
        "FLOAT4" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "FLOAT8" => value.parse::<f64>().is_ok_and(f64::is_finite),
        "TEXT" | "VARCHAR" | "BPCHAR" => column
            .max_characters
            .as_ref()
            .and_then(|maximum| maximum.parse::<u64>().ok())
            .is_none_or(|maximum| value.chars().count() as u64 <= maximum),
        "DATE" => NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok(),
        "TIME" => NaiveTime::parse_from_str(value, "%H:%M:%S%.f").is_ok(),
        "TIMESTAMP" => {
            NaiveDateTime::parse_from_str(&value.replace('T', " "), "%Y-%m-%d %H:%M:%S%.f").is_ok()
        }
        "TIMESTAMPTZ" => chrono::DateTime::parse_from_rfc3339(value).is_ok(),
        "UUID" => uuid::Uuid::parse_str(value).is_ok(),
        "JSON" | "JSONB" => serde_json::from_str::<serde_json::Value>(value).is_ok(),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(
            "value",
            "值格式、范围或长度无效；请使用目标 PostgreSQL 类型允许的值",
        ))
    }
}

fn decimal_valid(value: &str, precision: u32, scale: u32) -> bool {
    let unsigned = value
        .strip_prefix('-')
        .or_else(|| value.strip_prefix('+'))
        .unwrap_or(value);
    let mut parts = unsigned.split('.');
    let integer = parts.next().unwrap_or("");
    let fraction = parts.next();
    if parts.next().is_some()
        || integer.is_empty()
        || !integer.bytes().all(|byte| byte.is_ascii_digit())
        || fraction
            .is_some_and(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    let integer_digits = integer.trim_start_matches('0').len();
    let fractional_digits = fraction.map_or(0, str::len);
    fractional_digits <= scale as usize
        && integer_digits <= precision.saturating_sub(scale) as usize
        && value.len() <= 128
}

fn bind_value(
    arguments: &mut PgArguments,
    column: &DatabaseTableColumn,
    value: &DatabaseEditValue,
    key: bool,
    index: usize,
) -> AppResult<String> {
    let cast =
        pg_cast(column).ok_or_else(|| invalid("column", "该 PostgreSQL 类型暂不支持安全写入"))?;
    match value {
        DatabaseEditValue::Null if column.nullable && !key => arguments
            .add(Option::<String>::None)
            .map_err(|_| invalid("value", "NULL 值无法编码"))?,
        DatabaseEditValue::Scalar { value } => {
            validate_scalar(column, value)?;
            arguments
                .add(value.clone())
                .map_err(|_| invalid("value", "值无法编码"))?;
        }
        DatabaseEditValue::Binary { base64 } if column.native_type == "BYTEA" && !key => {
            if base64.len() > MAX_EDIT_VALUE_BYTES * 4 / 3 + 4 {
                return Err(invalid("value", "单个编辑值最多 256 KiB"));
            }
            let bytes = STANDARD
                .decode(base64)
                .map_err(|_| invalid("value", "二进制值编码无效"))?;
            if bytes.len() > MAX_EDIT_VALUE_BYTES {
                return Err(invalid("value", "单个编辑值最多 256 KiB"));
            }
            arguments
                .add(bytes)
                .map_err(|_| invalid("value", "二进制值无法编码"))?;
        }
        DatabaseEditValue::Default if !key && column.has_default => {
            return Err(invalid("value", "DEFAULT 不需要绑定参数"));
        }
        _ => return Err(invalid("value", "此字段不接受所选值类型")),
    }
    Ok(String::from("$") + &index.to_string() + "::" + cast)
}

fn key_predicate(
    definition: &DatabaseTableDefinition,
    values: &[DatabaseColumnEdit],
    arguments: &mut PgArguments,
    offset: usize,
) -> AppResult<String> {
    if definition.key_columns.is_empty() || values.len() != definition.key_columns.len() {
        return Err(invalid("originalKey", "缺少完整的 PostgreSQL 主键"));
    }
    let mut seen = HashSet::new();
    let mut predicates = Vec::with_capacity(definition.key_columns.len());
    for (index, name) in definition.key_columns.iter().enumerate() {
        let input = values
            .iter()
            .find(|edit| &edit.column == name)
            .ok_or_else(|| invalid("originalKey", "PostgreSQL 主键字段不完整"))?;
        if !seen.insert(&input.column) {
            return Err(invalid("originalKey", "PostgreSQL 主键字段重复"));
        }
        let column = definition
            .columns
            .iter()
            .find(|column| &column.name == name)
            .ok_or_else(|| invalid("originalKey", "PostgreSQL 主键定义无效"))?;
        let placeholder = bind_value(arguments, column, &input.value, true, offset + index + 1)?;
        predicates.push(format!(
            "{} IS NOT DISTINCT FROM {placeholder}",
            quote(name)?
        ));
    }
    Ok(predicates.join(" AND "))
}

enum PreparedChange {
    Insert {
        sql: String,
        arguments: PgArguments,
    },
    Update {
        sql: String,
        arguments: PgArguments,
        key_predicate: String,
        key_arguments: PgArguments,
        original_hash: String,
    },
    Delete {
        sql: String,
        arguments: PgArguments,
        key_predicate: String,
        key_arguments: PgArguments,
        original_hash: String,
    },
}

fn validate_edits<'a>(
    definition: &'a DatabaseTableDefinition,
    edits: &'a [DatabaseColumnEdit],
) -> AppResult<Vec<(&'a DatabaseTableColumn, &'a DatabaseEditValue)>> {
    if edits.len() > 255 {
        return Err(invalid("values", "变更字段超过 255 项预算"));
    }
    let mut seen = HashSet::new();
    let mut output = Vec::with_capacity(edits.len());
    for edit in edits {
        validate_database_name(&edit.column)?;
        if !seen.insert(edit.column.as_str()) {
            return Err(invalid("values", "同一字段不能重复提交"));
        }
        let column = definition
            .columns
            .iter()
            .find(|column| column.name == edit.column)
            .ok_or_else(|| invalid("column", "变更字段不存在"))?;
        if !column.editable || column.generated {
            return Err(invalid("column", "该 PostgreSQL 字段为只读"));
        }
        match &edit.value {
            DatabaseEditValue::Scalar { value } => validate_scalar(column, value)?,
            DatabaseEditValue::Null if column.nullable => {}
            DatabaseEditValue::Null => {
                return Err(invalid("value", "该字段不允许 NULL"));
            }
            DatabaseEditValue::Default if column.has_default => {}
            DatabaseEditValue::Default => {
                return Err(invalid("value", "该字段没有可用默认值"));
            }
            DatabaseEditValue::Binary { .. } => {
                return Err(invalid("value", "该 PostgreSQL 二进制类型暂不支持安全写入"));
            }
        }
        output.push((column, &edit.value));
    }
    Ok(output)
}

fn prepare(
    definition: &DatabaseTableDefinition,
    request: &SaveDatabaseTableRequest,
) -> AppResult<Vec<PreparedChange>> {
    let table = qualified(definition)?;
    let mut prepared = Vec::with_capacity(request.changes.len());
    for change in &request.changes {
        match change {
            DatabaseRowChange::Insert { values } => {
                let edits = validate_edits(definition, values)?;
                let mut arguments = PgArguments::default();
                let mut names = Vec::with_capacity(edits.len());
                let mut placeholders = Vec::with_capacity(edits.len());
                let mut index = 0;
                for (column, value) in edits {
                    names.push(quote(&column.name)?);
                    if matches!(value, DatabaseEditValue::Default) {
                        placeholders.push("DEFAULT".to_owned());
                    } else {
                        index += 1;
                        placeholders.push(bind_value(&mut arguments, column, value, false, index)?);
                    }
                }
                let sql = if names.is_empty() {
                    format!("INSERT INTO {table} DEFAULT VALUES")
                } else {
                    format!(
                        "INSERT INTO {table} ({}) VALUES ({})",
                        names.join(","),
                        placeholders.join(",")
                    )
                };
                prepared.push(PreparedChange::Insert { sql, arguments });
            }
            DatabaseRowChange::Update {
                original_key,
                original_hash,
                values,
            } => {
                let edits = validate_edits(definition, values)?;
                if edits.is_empty() {
                    return Err(invalid("values", "更新至少需要一个字段"));
                }
                let mut arguments = PgArguments::default();
                let mut assignments = Vec::with_capacity(edits.len());
                let mut index = 0;
                for (column, value) in edits {
                    let name = quote(&column.name)?;
                    if matches!(value, DatabaseEditValue::Default) {
                        assignments.push(format!("{name}=DEFAULT"));
                    } else {
                        index += 1;
                        let placeholder = bind_value(&mut arguments, column, value, false, index)?;
                        assignments.push(format!("{name}={placeholder}"));
                    }
                }
                let predicate = key_predicate(definition, original_key, &mut arguments, index)?;
                let mut key_arguments = PgArguments::default();
                let key_predicate = key_predicate(definition, original_key, &mut key_arguments, 0)?;
                prepared.push(PreparedChange::Update {
                    sql: format!(
                        "UPDATE {table} SET {} WHERE {predicate}",
                        assignments.join(",")
                    ),
                    arguments,
                    key_predicate,
                    key_arguments,
                    original_hash: original_hash.to_ascii_lowercase(),
                });
            }
            DatabaseRowChange::Delete {
                original_key,
                original_hash,
            } => {
                let mut arguments = PgArguments::default();
                let predicate = key_predicate(definition, original_key, &mut arguments, 0)?;
                let mut key_arguments = PgArguments::default();
                let key_predicate = key_predicate(definition, original_key, &mut key_arguments, 0)?;
                prepared.push(PreparedChange::Delete {
                    sql: format!("DELETE FROM {table} WHERE {predicate}"),
                    arguments,
                    key_predicate,
                    key_arguments,
                    original_hash: original_hash.to_ascii_lowercase(),
                });
            }
        }
    }
    Ok(prepared)
}

async fn verify_original(
    connection: &mut PgConnection,
    table: &str,
    fingerprint: &str,
    predicate: &str,
    arguments: PgArguments,
    expected: &str,
) -> AppResult<()> {
    let sql = format!(
        "SELECT {fingerprint} AS row_hash FROM {table} WHERE {predicate} LIMIT 2 FOR UPDATE"
    );
    let hashes: Vec<String> = sqlx::query_scalar_with(sqlx::AssertSqlSafe(sql), arguments)
        .fetch_all(&mut *connection)
        .await
        .map_err(db_error)?;
    if hashes.len() != 1 || hashes.first().map(String::as_str) != Some(expected) {
        return Err(AppErrorDto::new(
            "database.conflict",
            "目标行已被修改、删除或无法唯一定位；请刷新核对后重新编辑",
        ));
    }
    Ok(())
}

pub(super) async fn save(
    connection: &mut PgConnection,
    session: &PostgresSession,
    request: &SaveDatabaseTableRequest,
) -> AppResult<DatabaseTableSaveResult> {
    validate_save_request(request)?;
    validate_database_name(&request.database)?;
    validate_database_name(&request.table)?;
    let schema = request
        .schema
        .as_deref()
        .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
    validate_database_name(schema)?;
    let definition = read(connection, &request.database, schema, &request.table).await?;
    if definition.schema_hash != request.schema_hash {
        return Err(AppErrorDto::new(
            "database.schema_changed",
            "表结构已变化，请刷新表格后重新编辑",
        ));
    }
    if !definition.editable {
        return Err(unsupported(
            definition
                .read_only_reason
                .as_deref()
                .unwrap_or("当前 PostgreSQL 表只支持浏览"),
        ));
    }
    let prepared = prepare(&definition, request)?;
    let table = qualified(&definition)?;
    let fingerprint = fingerprint(&definition)?;
    let status = *session.transaction.read();
    let own_transaction = status.mode == DatabaseTransactionMode::AutoCommit
        && status.state != DatabaseTransactionState::Active;
    if status.state != DatabaseTransactionState::Active {
        sqlx::query("BEGIN")
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        session.transaction.write().state = DatabaseTransactionState::Active;
    }
    connection
        .execute(
            sqlx::AssertSqlSafe(format!("LOCK TABLE {table} IN ROW EXCLUSIVE MODE")).into_sql_str(),
        )
        .await
        .map_err(db_error)?;
    let locked = read(connection, &request.database, schema, &request.table).await?;
    if locked.schema_hash != request.schema_hash {
        return Err(AppErrorDto::new(
            "database.schema_changed",
            "表结构已变化，请刷新表格后重新编辑",
        ));
    }
    let mut result = DatabaseTableSaveResult {
        inserted: 0,
        updated: 0,
        deleted: 0,
        committed: false,
    };
    for change in prepared {
        match change {
            PreparedChange::Insert { sql, arguments } => {
                let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?
                    .rows_affected();
                if affected != 1 {
                    return Err(AppErrorDto::new(
                        "database.conflict",
                        "新增结果不符合单行预算，变更已停止",
                    ));
                }
                result.inserted += 1;
            }
            PreparedChange::Update {
                sql,
                arguments,
                key_predicate,
                key_arguments,
                original_hash,
            } => {
                verify_original(
                    connection,
                    &table,
                    &fingerprint,
                    &key_predicate,
                    key_arguments,
                    &original_hash,
                )
                .await?;
                let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?
                    .rows_affected();
                if affected != 1 {
                    return Err(AppErrorDto::new(
                        "database.conflict",
                        "更新目标已变化，或影响范围超出单行预算",
                    ));
                }
                result.updated += 1;
            }
            PreparedChange::Delete {
                sql,
                arguments,
                key_predicate,
                key_arguments,
                original_hash,
            } => {
                verify_original(
                    connection,
                    &table,
                    &fingerprint,
                    &key_predicate,
                    key_arguments,
                    &original_hash,
                )
                .await?;
                let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?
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
    }
    if own_transaction {
        sqlx::query("COMMIT")
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        result.committed = true;
        session.transaction.write().state = DatabaseTransactionState::Idle;
    }
    Ok(result)
}

pub(super) struct PreviewContent {
    pub total_bytes: String,
    pub truncated: bool,
    pub is_null: bool,
    pub text: String,
}

pub(super) async fn preview(
    connection: &mut PgConnection,
    request: &PreviewDatabaseCellRequest,
) -> AppResult<PreviewContent> {
    validate_preview_request(request)?;
    let schema = request
        .schema
        .as_deref()
        .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
    let definition = read(connection, &request.database, schema, &request.table).await?;
    if definition.schema_hash != request.schema_hash {
        return Err(AppErrorDto::new(
            "database.schema_changed",
            "表结构已变化，请刷新表格后重新预览",
        ));
    }
    if !definition.editable {
        return Err(unsupported("没有可靠定位键，不能加载完整单元格"));
    }
    let column = definition
        .columns
        .iter()
        .find(|column| column.name == request.column)
        .ok_or_else(|| invalid("column", "预览字段不存在"))?;
    if !matches!(
        column.native_type.as_str(),
        "TEXT" | "VARCHAR" | "BPCHAR" | "JSON" | "JSONB"
    ) {
        return Err(unsupported("当前仅为文本和 JSON 加载完整预览"));
    }
    let mut arguments = PgArguments::default();
    let predicate = key_predicate(&definition, &request.original_key, &mut arguments, 0)?;
    let hash_index = definition.key_columns.len() + 1;
    arguments
        .add(request.original_hash.to_ascii_lowercase())
        .map_err(|_| invalid("originalHash", "摘要无法编码"))?;
    let name = quote(&column.name)?;
    let table = qualified(&definition)?;
    let fingerprint = fingerprint(&definition)?;
    let sql = format!(
        "SELECT substring(convert_to(({name})::text,'UTF8') from 1 for {}) AS value,octet_length(convert_to(({name})::text,'UTF8'))::bigint AS total_bytes FROM {table} WHERE {predicate} AND {fingerprint}=$",
        MAX_TABLE_PREVIEW_BYTES + 1
    ) + &hash_index.to_string()
        + " LIMIT 2";
    let rows = sqlx::query_with(sqlx::AssertSqlSafe(sql), arguments)
        .fetch_all(&mut *connection)
        .await
        .map_err(db_error)?;
    if rows.len() != 1 {
        return Err(AppErrorDto::new(
            "database.conflict",
            "预览目标已变化，请刷新后重试",
        ));
    }
    let bytes: Option<Vec<u8>> = rows[0].try_get("value").map_err(db_error)?;
    let total: Option<i64> = rows[0].try_get("total_bytes").map_err(db_error)?;
    let is_null = bytes.is_none();
    let bytes = bytes.unwrap_or_default();
    let total = total.unwrap_or(0).max(0) as u64;
    let truncated = total > MAX_TABLE_PREVIEW_BYTES as u64;
    let mut end = bytes.len().min(MAX_TABLE_PREVIEW_BYTES);
    let text = loop {
        match std::str::from_utf8(&bytes[..end]) {
            Ok(text) => break text.to_owned(),
            Err(error) if error.error_len().is_none() && end > 0 => {
                end -= 1;
            }
            Err(_) => {
                return Err(unsupported("长值无法保真转换为 UTF-8，保留只读预览"));
            }
        }
    };
    Ok(PreviewContent {
        total_bytes: total.to_string(),
        truncated,
        is_null,
        text,
    })
}

fn qualified(definition: &DatabaseTableDefinition) -> AppResult<String> {
    let schema = definition
        .schema
        .as_deref()
        .ok_or_else(|| invalid("schema", "PostgreSQL 表定义缺少 Schema"))?;
    Ok(format!("{}.{}", quote(schema)?, quote(&definition.table)?))
}

fn unsupported(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

fn editable_type(native_type: &str) -> bool {
    matches!(
        native_type,
        "BOOL"
            | "INT2"
            | "INT4"
            | "INT8"
            | "NUMERIC"
            | "FLOAT4"
            | "FLOAT8"
            | "TEXT"
            | "VARCHAR"
            | "BPCHAR"
            | "DATE"
            | "TIME"
            | "TIMETZ"
            | "TIMESTAMP"
            | "TIMESTAMPTZ"
            | "UUID"
            | "JSON"
            | "JSONB"
    )
}

pub(super) fn quote(name: &str) -> AppResult<String> {
    validate_database_name(name)?;
    if name.len() > 63 {
        return Err(invalid(
            "table",
            "PostgreSQL 标识符不能超过 63 个 UTF-8 字节",
        ));
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

pub(super) fn fingerprint(definition: &DatabaseTableDefinition) -> AppResult<String> {
    let fields = definition
        .columns
        .iter()
        .map(|column| {
            let name = quote(&column.name)?;
            Ok(format!(
                "CASE WHEN {name} IS NULL THEN 'N;' ELSE concat('V',octet_length(convert_to(({name})::text,'UTF8'))::text,':',encode(convert_to(({name})::text,'UTF8'),'hex'),';') END"
            ))
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(format!(
        "encode(sha256(convert_to(concat({}),'UTF8')),'hex')",
        fields.join(",")
    ))
}

pub(super) async fn read(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    table: &str,
) -> AppResult<DatabaseTableDefinition> {
    validate_database_name(database)?;
    validate_database_name(schema)?;
    validate_database_name(table)?;
    let current_database: String = sqlx::query_scalar("SELECT pg_catalog.current_database()")
        .fetch_one(&mut *connection)
        .await
        .map_err(db_error)?;
    if current_database != database {
        return Err(invalid("database", "PostgreSQL 表请求数据库与会话不匹配"));
    }
    let relkind: String = sqlx::query_scalar(
        "SELECT c.relkind::text FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND c.relname=$2",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(&mut *connection)
    .await
    .map_err(db_error)?
    .ok_or_else(|| AppErrorDto::new("database.not_found", "表不存在或当前账号不可见"))?;

    let mut columns = Vec::new();
    let mut metadata_bytes = 0usize;
    let mut rows = sqlx::query(
        "SELECT column_name,data_type,udt_name,is_nullable,is_identity,is_generated,column_default,numeric_precision::bigint AS numeric_precision,numeric_scale::bigint AS numeric_scale,character_maximum_length::bigint AS character_maximum_length FROM information_schema.columns WHERE table_catalog=$1 AND table_schema=$2 AND table_name=$3 ORDER BY ordinal_position LIMIT 257",
    )
    .bind(database)
    .bind(schema)
    .bind(table)
    .fetch(&mut *connection);
    while let Some(row) = rows.try_next().await.map_err(db_error)? {
        if columns.len() == MAX_TABLE_SCHEMA_COLUMNS {
            return Err(unsupported("表定义超过 256 列预算"));
        }
        let name: String = row.try_get("column_name").map_err(db_error)?;
        validate_database_name(&name)?;
        let data_type: String = row.try_get("data_type").map_err(db_error)?;
        let udt_name: String = row.try_get("udt_name").map_err(db_error)?;
        let nullable: String = row.try_get("is_nullable").map_err(db_error)?;
        let identity: String = row.try_get("is_identity").map_err(db_error)?;
        let generated_value: String = row.try_get("is_generated").map_err(db_error)?;
        let default: Option<String> = row.try_get("column_default").map_err(db_error)?;
        let generated = generated_value != "NEVER" || identity == "YES";
        let auto_increment = identity == "YES"
            || default
                .as_deref()
                .is_some_and(|value| value.starts_with("nextval("));
        let native_type = udt_name.to_ascii_uppercase();
        let type_hash = format!(
            "{:x}",
            Sha256::digest(format!("{data_type}|{udt_name}").as_bytes())
        );
        let default_hash = format!(
            "{:x}",
            Sha256::digest(default.as_deref().unwrap_or("").as_bytes())
        );
        let precision: Option<i64> = row.try_get("numeric_precision").map_err(db_error)?;
        let scale: Option<i64> = row.try_get("numeric_scale").map_err(db_error)?;
        let maximum: Option<i64> = row.try_get("character_maximum_length").map_err(db_error)?;
        let editable = editable_type(&native_type) && !generated;
        let column = DatabaseTableColumn {
            name,
            data_type: data_type.clone(),
            native_type,
            type_hash,
            expression_hash: format!("{:x}", Sha256::digest(generated_value.as_bytes())),
            nullable: nullable == "YES",
            generated,
            auto_increment,
            has_default: default.is_some() || nullable == "YES" || generated,
            default_hash,
            collation: None,
            numeric_precision: precision.and_then(|value| value.try_into().ok()),
            numeric_scale: scale.and_then(|value| value.try_into().ok()),
            max_characters: maximum.map(|value| value.to_string()),
            editable,
        };
        metadata_bytes = metadata_bytes
            .saturating_add(512)
            .saturating_add(column.name.len())
            .saturating_add(column.native_type.len())
            .saturating_add(column.data_type.len());
        if metadata_bytes > 192 * 1024 {
            return Err(unsupported("表定义超过 192 KiB 预算"));
        }
        columns.push(column);
    }
    drop(rows);
    if columns.is_empty() {
        return Err(unsupported("表没有可读取字段"));
    }
    let mut key_columns = Vec::new();
    let mut key_rows = sqlx::query(
        "SELECT a.attname FROM pg_catalog.pg_class t JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace JOIN pg_catalog.pg_index i ON i.indrelid=t.oid AND i.indisprimary CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum,ordinality) JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.attnum WHERE n.nspname=$1 AND t.relname=$2 AND k.ordinality<=i.indnkeyatts ORDER BY k.ordinality LIMIT 17",
    )
    .bind(schema)
    .bind(table)
    .fetch(&mut *connection);
    while let Some(row) = key_rows.try_next().await.map_err(db_error)? {
        if key_columns.len() == 16 {
            return Err(unsupported("PostgreSQL 主键超过 16 列预算"));
        }
        let name: String = row.try_get("attname").map_err(db_error)?;
        if !columns.iter().any(|column| column.name == name) {
            return Err(unsupported("PostgreSQL 主键定义无法读取"));
        }
        key_columns.push(name);
    }
    let read_only_reason = if relkind != "r" && relkind != "p" {
        Some("视图仅支持浏览".into())
    } else if key_columns.is_empty() {
        Some("没有主键，不能可靠定位和编辑行".into())
    } else if key_columns.iter().any(|name| {
        columns
            .iter()
            .find(|column| &column.name == name)
            .is_none_or(|column| !column.editable || column.nullable)
    }) {
        Some("主键类型不支持安全编辑".into())
    } else if columns.len() > 255 {
        Some("256 列表仅支持浏览，行摘要需要一个结果列".into())
    } else {
        None
    };
    let hash_source =
        serde_json::to_vec(&(database, schema, table, &relkind, &columns, &key_columns))
            .map_err(|_| unsupported("表定义无法编码"))?;
    if hash_source.len() > 512 * 1024 {
        return Err(unsupported("表定义超过 512 KiB 预算"));
    }
    Ok(DatabaseTableDefinition {
        total_rows: None,
        database: database.into(),
        schema: Some(schema.into()),
        table: table.into(),
        engine: Some("PostgreSQL".into()),
        schema_hash: format!("{:x}", Sha256::digest(hash_source)),
        columns,
        key_columns,
        editable: read_only_reason.is_none(),
        read_only_reason,
    })
}
