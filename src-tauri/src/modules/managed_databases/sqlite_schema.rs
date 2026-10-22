use super::{
    domain::*,
    service::{ManagedDatabaseService, busy},
    sqlite::{SqliteConnection as ManagedSqliteConnection, driver_error},
};
use crate::error::{AppErrorDto, AppResult};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{ConnectOptions, Connection as _, Row, SqliteConnection};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

#[derive(Serialize)]
struct OperationSnapshot {
    source_hash: Option<String>,
    target_exists: bool,
    dependent_objects_hash: Option<String>,
}

#[derive(Serialize)]
struct TokenPayload<'a> {
    operation: &'a DatabaseTableOperation,
    snapshot: &'a OperationSnapshot,
}

struct PreparedOperation {
    preview: DatabaseTableOperationPreview,
    action: &'static str,
    target_table: String,
    copy_data: bool,
}

fn unsupported(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

fn schema_error(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.schema_invalid", message)
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn token(operation: &DatabaseTableOperation, snapshot: &OperationSnapshot) -> AppResult<String> {
    let payload = serde_json::to_vec(&TokenPayload {
        operation,
        snapshot,
    })
    .map_err(|_| schema_error("SQLite 表操作预览无法编码"))?;
    Ok(hash(&payload))
}

fn name_target(operation: &DatabaseTableOperation) -> (&str, &str, &str) {
    match operation {
        DatabaseTableOperation::Create {
            database, table, ..
        } => (database, table, table),
        DatabaseTableOperation::Alter {
            database, table, ..
        }
        | DatabaseTableOperation::Drop {
            database, table, ..
        } => (database, table, table),
        DatabaseTableOperation::Rename {
            database,
            table,
            new_table,
            ..
        } => (database, table, new_table),
        DatabaseTableOperation::Copy {
            database,
            source_table,
            target_table,
            ..
        } => (database, source_table, target_table),
    }
}

async fn table_exists(connection: &mut SqliteConnection, table: &str) -> AppResult<bool> {
    sqlx::query_scalar::<_, i64>("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=? COLLATE BINARY AND type IN ('table','view'))")
        .bind(table).fetch_one(&mut *connection).await.map(|value| value != 0).map_err(driver_error)
}

async fn dependent_objects_hash(connection: &mut SqliteConnection) -> AppResult<String> {
    let rows = sqlx::query("SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE type IN ('view','trigger') ORDER BY type,name COLLATE BINARY LIMIT 513")
        .fetch_all(&mut *connection).await.map_err(driver_error)?;
    if rows.len() > 512 {
        return Err(unsupported(
            "SQLite 视图和触发器总数超过 512 项，不能安全预览结构重建",
        ));
    }
    let mut objects = Vec::with_capacity(rows.len());
    let mut total_bytes = 0usize;
    for row in rows {
        let object_type: String = row.try_get("type").map_err(driver_error)?;
        let name: String = row.try_get("name").map_err(driver_error)?;
        let table: String = row.try_get("tbl_name").map_err(driver_error)?;
        let sql: Option<String> = row.try_get("sql").map_err(driver_error)?;
        if let Some(sql) = &sql {
            if sql.len() > 64 * 1024 {
                return Err(unsupported(
                    "SQLite 视图或触发器定义超过 64 KiB，不能安全预览结构重建",
                ));
            }
            total_bytes = total_bytes.saturating_add(sql.len());
        }
        if total_bytes > 4 * 1024 * 1024 {
            return Err(unsupported(
                "SQLite 视图和触发器定义总量超过 4 MiB，不能安全预览结构重建",
            ));
        }
        objects.push((object_type, name, table, sql));
    }
    let bytes =
        serde_json::to_vec(&objects).map_err(|_| schema_error("SQLite 依赖对象无法编码"))?;
    Ok(hash(&bytes))
}

async fn read_design(
    connection: &mut SqliteConnection,
    database: &str,
    table: &str,
) -> AppResult<DatabaseTableSchema> {
    validate_database_name(database)?;
    validate_database_name(table)?;
    let row = sqlx::query(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name=? COLLATE BINARY LIMIT 1",
    )
    .bind(table)
    .fetch_optional(&mut *connection)
    .await
    .map_err(driver_error)?
    .ok_or_else(|| AppErrorDto::new("database.not_found", "目标 SQLite 表不存在或不可见"))?;
    let table_sql: String = row.try_get("sql").map_err(driver_error)?;
    if table_sql.len() > 1024 * 1024 {
        return Err(unsupported("SQLite 表定义超过 1 MiB，结构设计器不支持"));
    }
    let upper = table_sql.to_ascii_uppercase();
    let tokens = upper
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>();
    if tokens
        .iter()
        .any(|token| ["CHECK", "STRICT", "COLLATE", "DEFERRABLE", "GENERATED"].contains(token))
        || tokens
            .windows(2)
            .any(|pair| pair == ["WITHOUT", "ROWID"] || pair == ["ON", "CONFLICT"])
        || upper.trim_start().starts_with("CREATE VIRTUAL TABLE")
    {
        return Err(unsupported(
            "该 SQLite 表包含结构设计器暂不支持的检查、排序、生成或严格表约束；请使用受限 SQL 管理",
        ));
    }
    let column_rows = sqlx::query(r#"SELECT cid,name,type,"notnull" AS is_not_null,dflt_value,pk,hidden FROM pragma_table_xinfo(?) ORDER BY cid LIMIT 257"#)
        .bind(table).fetch_all(&mut *connection).await.map_err(driver_error)?;
    if column_rows.is_empty() || column_rows.len() > MAX_TABLE_SCHEMA_COLUMNS {
        return Err(unsupported("SQLite 表字段数量超过 256 项结构设计上限"));
    }
    let mut columns = Vec::with_capacity(column_rows.len());
    for row in &column_rows {
        let hidden: i64 = row.try_get("hidden").map_err(driver_error)?;
        if hidden != 0 {
            return Err(unsupported("含有生成字段的 SQLite 表暂不支持结构重建"));
        }
        let name: String = row.try_get("name").map_err(driver_error)?;
        let native: String = row.try_get("type").map_err(driver_error)?;
        let native = if native.is_empty() {
            "BLOB".into()
        } else {
            native
        };
        let (data_type, length, scale) = parse_type(&native)?;
        let not_null: i64 = row.try_get("is_not_null").map_err(driver_error)?;
        let pk: i64 = row.try_get("pk").map_err(driver_error)?;
        let default: Option<String> = row.try_get("dflt_value").map_err(driver_error)?;
        columns.push(DatabaseTableColumnDesign {
            source_name: Some(name.clone()),
            name,
            data_type,
            enum_values: vec![],
            length,
            scale,
            unsigned: false,
            nullable: not_null == 0 && pk == 0,
            auto_increment: false,
            primary_key_order: (pk > 0).then_some(pk as u32),
            default: parse_default(default.as_deref())?,
            comment: String::new(),
            generated_expression: None,
            generated_stored: false,
        });
    }
    if columns.len() > 256 {
        return Err(unsupported("SQLite 表字段数量超过 256 项"));
    }
    let mut indexes = Vec::new();
    let index_rows = sqlx::query(r#"SELECT name,"unique" AS is_unique,origin,partial FROM pragma_index_list(?) ORDER BY seq LIMIT 65"#)
        .bind(table).fetch_all(&mut *connection).await.map_err(driver_error)?;
    if index_rows.len() > MAX_TABLE_SCHEMA_INDEXES + 1 {
        return Err(unsupported("SQLite 索引数量超过 64 项设计上限"));
    }
    for row in index_rows {
        let origin: String = row.try_get("origin").map_err(driver_error)?;
        if origin == "pk" {
            continue;
        }
        let partial: i64 = row.try_get("partial").map_err(driver_error)?;
        if partial != 0 {
            return Err(unsupported("含有部分索引的 SQLite 表暂不支持结构重建"));
        }
        let stored_name: String = row.try_get("name").map_err(driver_error)?;
        let unique: i64 = row.try_get("is_unique").map_err(driver_error)?;
        let index_rows = sqlx::query(
            "SELECT name,desc,coll,key FROM pragma_index_xinfo(?) ORDER BY seqno LIMIT 17",
        )
        .bind(&stored_name)
        .fetch_all(&mut *connection)
        .await
        .map_err(driver_error)?;
        let mut key_rows = Vec::new();
        for row in index_rows {
            if row.try_get::<i64, _>("key").map_err(driver_error)? != 0 {
                key_rows.push(row);
            }
        }
        if key_rows.is_empty() || key_rows.len() > 16 {
            return Err(unsupported("SQLite 索引字段数超过 16 项"));
        }
        for key in &key_rows {
            let descending: i64 = key.try_get("desc").map_err(driver_error)?;
            let collation: String = key.try_get("coll").map_err(driver_error)?;
            let name: Option<String> = key.try_get("name").map_err(driver_error)?;
            if descending != 0 || !collation.eq_ignore_ascii_case("BINARY") || name.is_none() {
                return Err(unsupported(
                    "含有降序、表达式或非 BINARY 排序的 SQLite 索引暂不支持结构重建",
                ));
            }
        }
        let columns_for_index =
            sqlx::query("SELECT name FROM pragma_index_info(?) ORDER BY seqno LIMIT 17")
                .bind(&stored_name)
                .fetch_all(&mut *connection)
                .await
                .map_err(driver_error)?;
        if columns_for_index.is_empty() || columns_for_index.len() > 16 {
            return Err(unsupported("SQLite 索引字段数超过 16 项"));
        }
        let mut parts = Vec::new();
        for part in columns_for_index {
            let name: Option<String> = part.try_get("name").map_err(driver_error)?;
            let Some(name) = name else {
                return Err(unsupported("表达式索引暂不支持结构重建"));
            };
            parts.push(DatabaseTableIndexColumn {
                column: name,
                prefix_length: None,
            });
        }
        let index_name = if origin == "u" {
            format!("toolbox_unique_{}", indexes.len() + 1)
        } else {
            stored_name
        };
        indexes.push(DatabaseTableIndexDesign {
            name: index_name,
            kind: if unique != 0 {
                DatabaseTableIndexKind::Unique
            } else {
                DatabaseTableIndexKind::Normal
            },
            method: "BTREE".into(),
            columns: parts,
            comment: String::new(),
        });
    }
    let foreign_rows = sqlx::query(r#"SELECT id,seq,"table" AS target_table,"from" AS source_column,"to" AS target_column,on_update,on_delete FROM pragma_foreign_key_list(?) ORDER BY id,seq LIMIT 1025"#)
        .bind(table).fetch_all(&mut *connection).await.map_err(driver_error)?;
    let mut grouped: BTreeMap<i64, Vec<sqlx::sqlite::SqliteRow>> = BTreeMap::new();
    for row in foreign_rows {
        grouped
            .entry(row.try_get("id").map_err(driver_error)?)
            .or_default()
            .push(row);
    }
    if grouped.len() > MAX_TABLE_SCHEMA_FOREIGN_KEYS {
        return Err(unsupported("SQLite 外键数量超过 64 项"));
    }
    let mut foreign_keys = Vec::with_capacity(grouped.len());
    for (id, rows) in grouped {
        let first = rows
            .first()
            .ok_or_else(|| unsupported("SQLite 外键定义为空"))?;
        let referenced_table: String = first.try_get("target_table").map_err(driver_error)?;
        let on_delete = parse_action(
            first
                .try_get::<String, _>("on_delete")
                .map_err(driver_error)?
                .as_str(),
        )?;
        let on_update = parse_action(
            first
                .try_get::<String, _>("on_update")
                .map_err(driver_error)?
                .as_str(),
        )?;
        let mut local = Vec::new();
        let mut referenced = Vec::new();
        for row in rows {
            local.push(
                row.try_get::<String, _>("source_column")
                    .map_err(driver_error)?,
            );
            let target: Option<String> = row.try_get("target_column").map_err(driver_error)?;
            referenced.push(target.unwrap_or_default());
        }
        if referenced.iter().any(String::is_empty) {
            let target_rows = sqlx::query(
                r#"SELECT name,pk FROM pragma_table_xinfo(?) WHERE pk>0 ORDER BY pk LIMIT 17"#,
            )
            .bind(&referenced_table)
            .fetch_all(&mut *connection)
            .await
            .map_err(driver_error)?;
            if target_rows.len() != referenced.len() {
                return Err(unsupported("SQLite 外键省略引用列且目标主键无法无损映射"));
            }
            referenced = target_rows
                .into_iter()
                .map(|row| row.try_get("name").map_err(driver_error))
                .collect::<AppResult<Vec<_>>>()?;
        }
        foreign_keys.push(DatabaseTableForeignKeyDesign {
            name: format!("sqlite_fk_{id}"),
            columns: local,
            referenced_database: database.into(),
            referenced_schema: None,
            referenced_table,
            referenced_columns: referenced,
            on_delete,
            on_update,
        });
    }
    let serialized = serde_json::to_vec(&(&table_sql, &columns, &indexes, &foreign_keys))
        .map_err(|_| schema_error("SQLite 表结构无法编码"))?;
    Ok(DatabaseTableSchema {
        database: database.into(),
        schema: None,
        table: table.into(),
        schema_hash: hash(&serialized),
        design: DatabaseTableDesign {
            engine: "SQLite".into(),
            character_set: "UTF-8".into(),
            collation: "BINARY".into(),
            comment: String::new(),
            columns,
            indexes,
            foreign_keys,
        },
    })
}

fn parse_type(native: &str) -> AppResult<(String, Option<u32>, Option<u32>)> {
    let native = native.trim();
    let upper = native.to_ascii_uppercase();
    let base = upper.split('(').next().unwrap_or(&upper).trim();
    let allowed = [
        "INTEGER", "INT", "SMALLINT", "BIGINT", "REAL", "FLOAT", "DOUBLE", "TEXT", "VARCHAR",
        "CHAR", "BLOB", "NUMERIC", "DECIMAL", "BOOLEAN", "DATE", "DATETIME", "JSON", "JSONB",
    ];
    if !allowed.contains(&base) {
        return Err(unsupported("SQLite 字段声明类型暂不支持结构重建"));
    }
    let data_type = match base {
        "INT" | "SMALLINT" | "BIGINT" => "integer".to_owned(),
        "FLOAT" | "DOUBLE" => "real".to_owned(),
        "CHAR" => "char".to_owned(),
        "VARCHAR" => "varchar".to_owned(),
        "DECIMAL" => "decimal".to_owned(),
        "BOOLEAN" => "boolean".to_owned(),
        "DATE" => "date".to_owned(),
        "DATETIME" => "datetime".to_owned(),
        "JSONB" => "jsonb".to_owned(),
        _ => base.to_ascii_lowercase(),
    };
    let dimensions = match native.split_once('(') {
        Some((_, tail)) => Some(
            tail.strip_suffix(')')
                .ok_or_else(|| unsupported("SQLite 字段长度或精度格式无法解析"))?,
        ),
        None if native.contains(')') => {
            return Err(unsupported("SQLite 字段长度或精度格式无法解析"));
        }
        None => None,
    };
    let (length, scale) = if let Some(dimensions) = dimensions {
        let mut parts = dimensions.split(',');
        let first = parts
            .next()
            .and_then(|part| part.trim().parse::<u32>().ok())
            .ok_or_else(|| unsupported("SQLite 字段长度或精度无法解析"))?;
        let second = parts
            .next()
            .map(|part| part.trim().parse::<u32>())
            .transpose()
            .map_err(|_| unsupported("SQLite 字段小数精度无法解析"))?;
        if parts.next().is_some() {
            return Err(unsupported("SQLite 字段维度超过两项"));
        }
        if base == "DECIMAL" {
            (Some(first), second)
        } else if base == "VARCHAR" || base == "CHAR" {
            (Some(first), None)
        } else {
            return Err(unsupported("该 SQLite 字段声明不支持长度或精度"));
        }
    } else {
        (None, None)
    };
    Ok((data_type, length, scale))
}

fn parse_default(value: Option<&str>) -> AppResult<DatabaseTableDefault> {
    let Some(value) = value else {
        return Ok(DatabaseTableDefault::None);
    };
    let value = value.trim();
    if value.eq_ignore_ascii_case("NULL") {
        return Ok(DatabaseTableDefault::Null);
    }
    if value.eq_ignore_ascii_case("CURRENT_TIMESTAMP") {
        return Ok(DatabaseTableDefault::CurrentTimestamp { precision: None });
    }
    if value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2 {
        return Ok(DatabaseTableDefault::Literal {
            value: value[1..value.len() - 1].replace("''", "'"),
        });
    }
    if value.parse::<f64>().is_ok_and(f64::is_finite)
        || value.eq_ignore_ascii_case("TRUE")
        || value.eq_ignore_ascii_case("FALSE")
    {
        return Ok(DatabaseTableDefault::Literal {
            value: value.into(),
        });
    }
    Err(unsupported("SQLite 默认表达式无法在设计器中无损解析"))
}

fn parse_action(value: &str) -> AppResult<DatabaseForeignKeyAction> {
    match value.to_ascii_uppercase().as_str() {
        "RESTRICT" => Ok(DatabaseForeignKeyAction::Restrict),
        "CASCADE" => Ok(DatabaseForeignKeyAction::Cascade),
        "SET NULL" => Ok(DatabaseForeignKeyAction::SetNull),
        "NO ACTION" => Ok(DatabaseForeignKeyAction::NoAction),
        _ => Err(unsupported("SQLite 外键引用动作暂不支持")),
    }
}

fn action_sql(value: DatabaseForeignKeyAction) -> &'static str {
    match value {
        DatabaseForeignKeyAction::Restrict => "RESTRICT",
        DatabaseForeignKeyAction::Cascade => "CASCADE",
        DatabaseForeignKeyAction::SetNull => "SET NULL",
        DatabaseForeignKeyAction::NoAction => "NO ACTION",
    }
}

fn validate_design(database: &str, design: &DatabaseTableDesign) -> AppResult<()> {
    validate_database_name(database)?;
    if design.engine != "SQLite"
        || design.character_set != "UTF-8"
        || design.collation != "BINARY"
        || !design.comment.is_empty()
    {
        return Err(invalid(
            "design",
            "SQLite 表设计不接受存储引擎、字符集、排序规则或注释设置",
        ));
    }
    if design.columns.is_empty()
        || design.columns.len() > MAX_TABLE_SCHEMA_COLUMNS
        || design.indexes.len() > MAX_TABLE_SCHEMA_INDEXES
        || design.foreign_keys.len() > MAX_TABLE_SCHEMA_FOREIGN_KEYS
    {
        return Err(invalid("design", "SQLite 表结构超过字段、索引或外键预算"));
    }
    let mut names = HashSet::new();
    let mut primary = Vec::new();
    let mut autoincrement = 0usize;
    for column in &design.columns {
        validate_database_name(&column.name)?;
        if !names.insert(column.name.to_ascii_lowercase()) {
            return Err(invalid("columns", "SQLite 字段名不能重复"));
        }
        if column.unsigned
            || !column.comment.is_empty()
            || column.generated_expression.is_some()
            || column.generated_stored
        {
            return Err(unsupported(
                "SQLite 当前不支持 UNSIGNED、字段注释或生成字段设计",
            ));
        }
        let kind = column.data_type.to_ascii_lowercase();
        if ![
            "integer", "int", "smallint", "bigint", "real", "float", "double", "text", "varchar",
            "char", "blob", "numeric", "decimal", "boolean", "date", "datetime", "json", "jsonb",
        ]
        .contains(&kind.as_str())
        {
            return Err(invalid("dataType", "SQLite 字段类型不在支持范围"));
        }
        if (kind == "varchar" || kind == "char") && !matches!(column.length, Some(1..=65535)) {
            return Err(invalid("length", "SQLite 字符字段长度应为 1—65535"));
        }
        if kind == "decimal"
            && (column.length.is_none_or(|value| value == 0 || value > 1000)
                || column
                    .scale
                    .is_some_and(|scale| scale > column.length.unwrap_or(0)))
        {
            return Err(invalid("precision", "SQLite DECIMAL 精度或小数位无效"));
        }
        if !["varchar", "char", "decimal"].contains(&kind.as_str())
            && (column.length.is_some() || column.scale.is_some())
        {
            return Err(invalid("length", "该 SQLite 字段类型不接受长度或精度"));
        }
        if let Some(order) = column.primary_key_order {
            primary.push((order, &column.name));
        }
        if column.auto_increment {
            autoincrement += 1;
        }
        match &column.default {
            DatabaseTableDefault::Literal { value }
                if value.len() > 1024 || value.contains('\0') =>
            {
                return Err(invalid(
                    "default",
                    "SQLite 默认值最多 1024 字节且不能包含空字符",
                ));
            }
            DatabaseTableDefault::Null if !column.nullable => {
                return Err(invalid("default", "非空 SQLite 字段不能使用 NULL 默认值"));
            }
            DatabaseTableDefault::CurrentTimestamp { precision }
                if precision.is_some() || !["date", "datetime"].contains(&kind.as_str()) =>
            {
                return Err(invalid(
                    "default",
                    "SQLite CURRENT_TIMESTAMP 不支持精度且仅接受日期时间字段",
                ));
            }
            DatabaseTableDefault::Preserve => {
                return Err(invalid("default", "SQLite 新结构不能使用未解析的旧默认值"));
            }
            _ => {}
        }
    }
    primary.sort_by_key(|(order, _)| *order);
    if primary.len() > 16
        || primary
            .iter()
            .enumerate()
            .any(|(index, (order, _))| *order as usize != index + 1)
    {
        return Err(invalid(
            "primaryKeyOrder",
            "SQLite 主键序号必须连续且不超过 16 列",
        ));
    }
    if autoincrement > 1 {
        return Err(invalid(
            "autoIncrement",
            "SQLite AUTOINCREMENT 仅允许用于单列 INTEGER 主键",
        ));
    }
    if let Some(auto_column) = design.columns.iter().find(|column| column.auto_increment) {
        let is_primary = primary.len() == 1 && primary[0].1 == auto_column.name.as_str();
        if !is_primary
            || !auto_column.data_type.eq_ignore_ascii_case("integer")
            || auto_column.nullable
        {
            return Err(invalid(
                "autoIncrement",
                "SQLite AUTOINCREMENT 仅允许用于单列 INTEGER 主键",
            ));
        }
    }
    let mut index_names = HashSet::new();
    for index in &design.indexes {
        validate_database_name(&index.name)?;
        if !index_names.insert(index.name.to_ascii_lowercase())
            || ![
                DatabaseTableIndexKind::Normal,
                DatabaseTableIndexKind::Unique,
            ]
            .contains(&index.kind)
            || index.method != "BTREE"
            || !index.comment.is_empty()
            || index.columns.is_empty()
        {
            return Err(invalid("indexes", "SQLite 仅支持普通或唯一 B-tree 索引"));
        }
        let mut columns = HashSet::new();
        for part in &index.columns {
            if part.prefix_length.is_some()
                || !names.contains(&part.column.to_ascii_lowercase())
                || !columns.insert(part.column.to_ascii_lowercase())
            {
                return Err(invalid("indexes", "SQLite 索引列无效或重复"));
            }
        }
    }
    let mut foreign_names = HashSet::new();
    for key in &design.foreign_keys {
        validate_database_name(&key.name)?;
        validate_database_name(&key.referenced_table)?;
        if !foreign_names.insert(key.name.to_ascii_lowercase())
            || key.referenced_database != database
            || key.referenced_schema.is_some()
            || key.columns.is_empty()
            || key.columns.len() != key.referenced_columns.len()
            || key.columns.len() > 16
        {
            return Err(invalid(
                "foreignKeys",
                "SQLite 外键必须指向同一文件且字段配对完整",
            ));
        }
        for (local, remote) in key.columns.iter().zip(&key.referenced_columns) {
            validate_database_name(local)?;
            validate_database_name(remote)?;
            if !names.contains(&local.to_ascii_lowercase()) {
                return Err(invalid("foreignKeys", "SQLite 外键本地字段不存在"));
            }
        }
    }
    Ok(())
}

fn default_sql(value: &DatabaseTableDefault) -> AppResult<String> {
    match value {
        DatabaseTableDefault::None => Ok(String::new()),
        DatabaseTableDefault::Null => Ok(" DEFAULT NULL".into()),
        DatabaseTableDefault::Literal { value } => {
            Ok(format!(" DEFAULT '{}'", value.replace('\'', "''")))
        }
        DatabaseTableDefault::CurrentTimestamp { precision: None } => {
            Ok(" DEFAULT CURRENT_TIMESTAMP".into())
        }
        _ => Err(invalid("default", "SQLite 默认值无效")),
    }
}

fn column_type(column: &DatabaseTableColumnDesign) -> String {
    let kind = column.data_type.to_ascii_uppercase();
    match kind.as_str() {
        "INT" | "SMALLINT" | "BIGINT" => "INTEGER".into(),
        "FLOAT" | "DOUBLE" => "REAL".into(),
        "VARCHAR" | "CHAR" => format!("{kind}({})", column.length.unwrap_or(80)),
        "DECIMAL" => format!(
            "DECIMAL({},{})",
            column.length.unwrap_or(10),
            column.scale.unwrap_or(0)
        ),
        _ => kind,
    }
}

fn create_table_statement(
    database: &str,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<String> {
    validate_design(database, design)?;
    let mut columns = Vec::new();
    for column in &design.columns {
        let mut sql = format!("{} {}", quote(&column.name), column_type(column));
        if column.auto_increment {
            sql.push_str(" PRIMARY KEY AUTOINCREMENT");
        } else {
            sql.push_str(if column.nullable {
                " NULL"
            } else {
                " NOT NULL"
            });
        }
        sql.push_str(&default_sql(&column.default)?);
        columns.push(sql);
    }
    let primary = design
        .columns
        .iter()
        .filter(|column| column.primary_key_order.is_some())
        .collect::<Vec<_>>();
    if primary.len() > 1 || (primary.len() == 1 && !primary[0].auto_increment) {
        let mut ordered = primary;
        ordered.sort_by_key(|column| column.primary_key_order);
        columns.push(format!(
            "PRIMARY KEY ({})",
            ordered
                .iter()
                .map(|column| quote(&column.name))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    for key in &design.foreign_keys {
        columns.push(format!(
            "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {}",
            quote(&key.name),
            key.columns
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(","),
            quote(&key.referenced_table),
            key.referenced_columns
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(","),
            action_sql(key.on_delete),
            action_sql(key.on_update)
        ));
    }
    Ok(format!(
        "CREATE TABLE {} (\n  {}\n)",
        quote(table),
        columns.join(",\n  ")
    ))
}

fn create_index_statements(table: &str, design: &DatabaseTableDesign) -> Vec<String> {
    let mut statements = Vec::with_capacity(design.indexes.len());
    for index in &design.indexes {
        statements.push(format!(
            "CREATE {}INDEX {} ON {} ({})",
            if index.kind == DatabaseTableIndexKind::Unique {
                "UNIQUE "
            } else {
                ""
            },
            quote(&index.name),
            quote(table),
            index
                .columns
                .iter()
                .map(|column| quote(&column.column))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    statements
}

fn create_statements(
    database: &str,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<Vec<String>> {
    let mut statements = vec![create_table_statement(database, table, design)?];
    statements.extend(create_index_statements(table, design));
    Ok(statements)
}

async fn validate_foreign_key_targets(
    connection: &mut SqliteConnection,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<()> {
    for foreign_key in &design.foreign_keys {
        let (target_columns, unique_keys) = if foreign_key
            .referenced_table
            .eq_ignore_ascii_case(table)
        {
            let columns = design
                .columns
                .iter()
                .map(|column| column.name.to_ascii_lowercase())
                .collect::<HashSet<_>>();
            let mut keys = Vec::new();
            let mut primary = design
                .columns
                .iter()
                .filter_map(|column| {
                    column
                        .primary_key_order
                        .map(|order| (order, column.name.to_ascii_lowercase()))
                })
                .collect::<Vec<_>>();
            primary.sort_by_key(|(order, _)| *order);
            if !primary.is_empty() {
                keys.push(
                    primary
                        .into_iter()
                        .map(|(_, name)| name)
                        .collect::<Vec<_>>(),
                );
            }
            keys.extend(
                design
                    .indexes
                    .iter()
                    .filter(|index| index.kind == DatabaseTableIndexKind::Unique)
                    .map(|index| {
                        index
                            .columns
                            .iter()
                            .map(|column| column.column.to_ascii_lowercase())
                            .collect::<Vec<_>>()
                    }),
            );
            (columns, keys)
        } else {
            if !table_exists(connection, &foreign_key.referenced_table).await? {
                return Err(invalid("foreignKeys", "SQLite 外键目标表不存在"));
            }
            let column_rows =
                sqlx::query("SELECT name,pk FROM pragma_table_xinfo(?) ORDER BY cid LIMIT 257")
                    .bind(&foreign_key.referenced_table)
                    .fetch_all(&mut *connection)
                    .await
                    .map_err(driver_error)?;
            let mut columns = HashSet::new();
            let mut primary = Vec::new();
            for row in column_rows {
                let name: String = row.try_get("name").map_err(driver_error)?;
                let order: i64 = row.try_get("pk").map_err(driver_error)?;
                columns.insert(name.to_ascii_lowercase());
                if order > 0 {
                    primary.push((order, name.to_ascii_lowercase()));
                }
            }
            let mut keys = Vec::new();
            primary.sort_by_key(|(order, _)| *order);
            if !primary.is_empty() {
                keys.push(
                    primary
                        .into_iter()
                        .map(|(_, name)| name)
                        .collect::<Vec<_>>(),
                );
            }
            let indexes = sqlx::query("SELECT name FROM pragma_index_list(?) WHERE \"unique\"=1 AND partial=0 ORDER BY seq LIMIT 257")
                .bind(&foreign_key.referenced_table).fetch_all(&mut *connection).await.map_err(driver_error)?;
            for row in indexes {
                let name: String = row.try_get("name").map_err(driver_error)?;
                let parts = sqlx::query(
                    "SELECT name,coll,key FROM pragma_index_xinfo(?) ORDER BY seqno LIMIT 17",
                )
                .bind(&name)
                .fetch_all(&mut *connection)
                .await
                .map_err(driver_error)?;
                let mut key = Vec::new();
                let mut valid = true;
                for part in parts {
                    let is_key: i64 = part.try_get("key").map_err(driver_error)?;
                    if is_key == 0 {
                        continue;
                    }
                    let column: Option<String> = part.try_get("name").map_err(driver_error)?;
                    let collation: String = part.try_get("coll").map_err(driver_error)?;
                    if !collation.eq_ignore_ascii_case("BINARY") {
                        valid = false;
                        break;
                    }
                    if let Some(column) = column {
                        key.push(column.to_ascii_lowercase());
                    } else {
                        valid = false;
                        break;
                    }
                }
                if valid && !key.is_empty() {
                    keys.push(key);
                }
            }
            (columns, keys)
        };
        let referenced = foreign_key
            .referenced_columns
            .iter()
            .map(|column| column.to_ascii_lowercase())
            .collect::<Vec<_>>();
        if referenced
            .iter()
            .any(|column| !target_columns.contains(column))
        {
            return Err(invalid("foreignKeys", "SQLite 外键引用列不存在"));
        }
        if !unique_keys.iter().any(|key| key == &referenced) {
            return Err(invalid(
                "foreignKeys",
                "SQLite 外键必须引用目标表的完整主键或唯一键",
            ));
        }
    }
    Ok(())
}

fn insert_copy_sql(
    source: &DatabaseTableSchema,
    target: &str,
    design: &DatabaseTableDesign,
) -> AppResult<String> {
    let mut targets = Vec::new();
    let mut sources = Vec::new();
    for column in &design.columns {
        if let Some(source_name) = &column.source_name {
            targets.push(quote(&column.name));
            sources.push(quote(source_name));
        } else if column.nullable {
            targets.push(quote(&column.name));
            sources.push("NULL".into());
        } else {
            let default = default_sql(&column.default)?;
            let expression = default
                .strip_prefix(" DEFAULT ")
                .ok_or_else(|| invalid("columns", "新非空字段必须设置可用默认值"))?;
            targets.push(quote(&column.name));
            sources.push(expression.into());
        }
    }
    if targets.is_empty() {
        return Err(invalid("columns", "SQLite 复制表没有可复制字段"));
    }
    Ok(format!(
        "INSERT INTO {} ({}) SELECT {} FROM {}",
        quote(target),
        targets.join(","),
        sources.join(","),
        quote(&source.table)
    ))
}

async fn prepare_operation(
    connection: &mut SqliteConnection,
    _service: &ManagedDatabaseService,
    _connection_id: &str,
    database: &str,
    operation: &DatabaseTableOperation,
    _require_idle: bool,
) -> AppResult<PreparedOperation> {
    let (operation_database, source, target) = name_target(operation);
    if operation_database != database {
        return Err(invalid("database", "SQLite 表操作必须使用当前文件"));
    }
    validate_database_name(source)?;
    validate_database_name(target)?;

    let source_schema = match operation {
        DatabaseTableOperation::Create { .. } => None,
        _ => Some(read_design(connection, database, source).await?),
    };
    let source_hash = source_schema
        .as_ref()
        .map(|schema| schema.schema_hash.clone());
    let target_exists = table_exists(connection, target).await?;
    let dependent_objects_hash = if matches!(operation, DatabaseTableOperation::Alter { .. }) {
        Some(dependent_objects_hash(connection).await?)
    } else {
        None
    };
    let snapshot = OperationSnapshot {
        source_hash,
        target_exists,
        dependent_objects_hash,
    };
    let confirmation_token = token(operation, &snapshot)?;
    let mut statements = Vec::new();
    let impact: String;
    let mut copy_data = false;
    let action = match operation {
        DatabaseTableOperation::Create { design, .. } => {
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "同名 SQLite 表或视图已存在",
                ));
            }
            validate_foreign_key_targets(connection, target, design).await?;
            statements = create_statements(database, target, design)?;
            impact = format!(
                "新建 SQLite 表：{} 个字段、{} 个索引、{} 个外键。",
                design.columns.len(),
                design.indexes.len(),
                design.foreign_keys.len()
            );
            "created"
        }
        DatabaseTableOperation::Alter {
            expected_schema_hash,
            design,
            ..
        } => {
            let source_schema = source_schema
                .as_ref()
                .ok_or_else(|| schema_error("SQLite 源表结构缺失"))?;
            if &source_schema.schema_hash != expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "SQLite 表结构已变化，请重新读取并预览",
                ));
            }
            validate_design(database, design)?;
            validate_foreign_key_targets(connection, source, design).await?;
            let temp = format!("__toolbox_migrate_{}", &confirmation_token[..16]);
            statements.push("PRAGMA foreign_keys=OFF".into());
            statements.push("BEGIN IMMEDIATE".into());
            statements.push(create_table_statement(database, &temp, design)?);
            statements.push(insert_copy_sql(source_schema, &temp, design)?);
            statements.push(format!("DROP TABLE {}", quote(source)));
            statements.push(format!(
                "ALTER TABLE {} RENAME TO {}",
                quote(&temp),
                quote(source)
            ));
            statements.extend(create_index_statements(source, design));
            statements.push("-- recreate preserved triggers".into());
            statements.push("PRAGMA foreign_key_check".into());
            statements.push("COMMIT".into());
            statements.push("PRAGMA foreign_keys=ON".into());
            impact = format!(
                "事务内重建 SQLite 表并复制现有数据；失败时回滚将恢复原表。目标结构含 {} 个字段。",
                design.columns.len()
            );
            "altered"
        }
        DatabaseTableOperation::Drop {
            expected_schema_hash,
            ..
        } => {
            if source_schema
                .as_ref()
                .is_none_or(|schema| &schema.schema_hash != expected_schema_hash)
            {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "SQLite 表结构已变化，请重新读取并预览",
                ));
            }
            statements.push(format!("DROP TABLE {}", quote(source)));
            impact = "删除 SQLite 表及其数据；结构变更会在一个事务中提交。".into();
            "dropped"
        }
        DatabaseTableOperation::Rename {
            expected_schema_hash,
            ..
        } => {
            if source_schema
                .as_ref()
                .is_none_or(|schema| &schema.schema_hash != expected_schema_hash)
            {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "SQLite 表结构已变化，请重新读取并预览",
                ));
            }
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "目标 SQLite 表或视图已存在",
                ));
            }
            statements.push(format!(
                "ALTER TABLE {} RENAME TO {}",
                quote(source),
                quote(target)
            ));
            impact = "重命名 SQLite 表；数据保留在原文件内，变更在事务中提交。".into();
            "renamed"
        }
        DatabaseTableOperation::Copy {
            expected_schema_hash,
            copy_data: include_data,
            ..
        } => {
            let source_schema = source_schema
                .as_ref()
                .ok_or_else(|| schema_error("SQLite 源表结构缺失"))?;
            if &source_schema.schema_hash != expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "SQLite 表结构已变化，请重新读取并预览",
                ));
            }
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "目标 SQLite 表或视图已存在",
                ));
            }
            let design = rebase_design(source, &source_schema.design, target);
            validate_foreign_key_targets(connection, target, &design).await?;
            statements = create_statements(database, target, &design)?;
            copy_data = *include_data;
            if *include_data {
                statements.push(format!(
                    "INSERT INTO {} ({}) SELECT {} FROM {}",
                    quote(target),
                    design
                        .columns
                        .iter()
                        .map(|column| quote(&column.name))
                        .collect::<Vec<_>>()
                        .join(","),
                    design
                        .columns
                        .iter()
                        .map(|column| quote(column.source_name.as_deref().unwrap_or(&column.name)))
                        .collect::<Vec<_>>()
                        .join(","),
                    quote(source)
                ));
            }
            impact = if *include_data {
                "复制 SQLite 表结构及全部数据；失败时回滚目标表。".into()
            } else {
                "仅复制 SQLite 表结构。".into()
            };
            "copied"
        }
    };
    Ok(PreparedOperation {
        preview: DatabaseTableOperationPreview {
            confirmation_token,
            database: database.into(),
            table: target.into(),
            sql: statements,
            impact,
            copy_data,
        },
        action,
        target_table: target.into(),
        copy_data,
    })
}

fn rebase_design(
    source_table: &str,
    source: &DatabaseTableDesign,
    target: &str,
) -> DatabaseTableDesign {
    let mut design = source.clone();
    for column in &mut design.columns {
        column.source_name = Some(column.name.clone());
    }
    for (index, item) in design.indexes.iter_mut().enumerate() {
        item.name = format!("sqlite_idx_copy_{}_{}", target.len(), index + 1);
    }
    for (index, foreign) in design.foreign_keys.iter_mut().enumerate() {
        foreign.name = format!("sqlite_fk_copy_{}_{}", target.len(), index + 1);
        if foreign.referenced_table == source_table {
            foreign.referenced_table = target.to_owned();
        }
    }
    design
}

async fn connect_file(
    connection: &ManagedSqliteConnection,
    read_only: bool,
) -> AppResult<SqliteConnection> {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&connection.path)
        .create_if_missing(false)
        .read_only(read_only)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .disable_statement_logging();
    tokio::time::timeout(
        Duration::from_secs(10),
        SqliteConnection::connect_with(&options),
    )
    .await
    .map_err(|_| AppErrorDto::new("database.timeout", "SQLite 结构操作连接超时").retryable())?
    .map_err(driver_error)
}

impl ManagedDatabaseService {
    pub(super) async fn load_table_schema_sqlite(
        &self,
        owner: &str,
        request: LoadDatabaseTableSchemaRequest,
    ) -> AppResult<DatabaseTableSchema> {
        self.accepting()?;
        if request.schema.is_some() {
            return Err(invalid("schema", "SQLite 文件不包含 Schema 层级"));
        }
        let connection = self.connected_sqlite(owner, &request.connection_id)?;
        if request.database != connection.file_name {
            return Err(invalid("database", "SQLite 表结构请求必须匹配当前文件"));
        }
        let _read = self.0.read_slots.try_acquire().map_err(|_| busy())?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let mut client = connect_file(&connection, true).await?;
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            read_design(&mut client, &request.database, &request.table),
        )
        .await
        .map_err(|_| AppErrorDto::new("database.timeout", "读取 SQLite 表结构超时").retryable())?;
        let _ = tokio::time::timeout(Duration::from_secs(1), client.close()).await;
        result
    }

    pub(super) async fn preview_table_operation_sqlite(
        &self,
        owner: &str,
        request: DatabaseTableOperationRequest,
    ) -> AppResult<DatabaseTableOperationPreview> {
        self.accepting()?;
        if request.schema.is_some() {
            return Err(invalid("schema", "SQLite 文件不包含 Schema 层级"));
        }
        let (database, _, _) = name_target(&request.operation);
        let connection = self.connected_sqlite(owner, &request.connection_id)?;
        if database != connection.file_name {
            return Err(invalid("database", "SQLite 表操作必须匹配当前文件"));
        }
        let _read = self.0.read_slots.try_acquire().map_err(|_| busy())?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let mut client = connect_file(&connection, true).await?;
        let prepared = tokio::time::timeout(
            Duration::from_secs(10),
            prepare_operation(
                &mut client,
                self,
                &request.connection_id,
                &connection.file_name,
                &request.operation,
                false,
            ),
        )
        .await
        .map_err(|_| {
            AppErrorDto::new("database.timeout", "预览 SQLite 表操作超时").retryable()
        })??;
        let _ = tokio::time::timeout(Duration::from_secs(1), client.close()).await;
        Ok(prepared.preview)
    }

    pub(super) async fn execute_table_operation_sqlite(
        &self,
        owner: &str,
        request: ExecuteDatabaseTableOperationRequest,
    ) -> AppResult<DatabaseTableOperationResult> {
        self.accepting()?;
        if request.schema.is_some() {
            return Err(invalid("schema", "SQLite 文件不包含 Schema 层级"));
        }
        if request.confirmation_token.len() != 64
            || !request
                .confirmation_token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid(
                "confirmationToken",
                "SQLite 表操作预览已失效，请重新预览",
            ));
        }
        let (database, _, _) = name_target(&request.operation);
        let connection = self.connected_sqlite(owner, &request.connection_id)?;
        if database != connection.file_name {
            return Err(invalid("database", "SQLite 表操作必须匹配当前文件"));
        }
        if connection.read_only {
            return Err(AppErrorDto::new(
                "database.permission_denied",
                "SQLite 连接处于只读模式，不能修改表结构",
            ));
        }
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let _change = self.reserve_database_schema_change(&request.connection_id, database)?;
        let mut client = connect_file(&connection, false).await?;
        let migration = matches!(request.operation, DatabaseTableOperation::Alter { .. });
        if migration {
            sqlx::query("PRAGMA foreign_keys=OFF")
                .execute(&mut client)
                .await
                .map_err(driver_error)?;
        }
        let result = async {
            sqlx::query("BEGIN IMMEDIATE").execute(&mut client).await.map_err(driver_error)?;
            let prepared = prepare_operation(&mut client, self, &request.connection_id, database, &request.operation, true).await?;
            if prepared.preview.confirmation_token != request.confirmation_token { return Err(AppErrorDto::new("database.schema_changed", "SQLite 表结构或操作影响已变化，请重新预览")); }
            let mut copied_rows = None;
            match &request.operation {
                DatabaseTableOperation::Alter { table, design, .. } => {
                    let temp = prepared.preview.sql.iter().find_map(|sql| sql.strip_prefix("CREATE TABLE ")).and_then(|tail| tail.split_whitespace().next()).map(|value| value.trim_matches('"').to_owned()).ok_or_else(|| schema_error("SQLite 临时表名无法解析"))?;
                    let create_table = create_table_statement(database, &temp, design)?;
                    sqlx::raw_sql(sqlx::AssertSqlSafe(create_table.as_str())).execute(&mut client).await.map_err(driver_error)?;
                    let source = read_design(&mut client, database, table).await?;
                    let copy_sql = insert_copy_sql(&source, &temp, design)?;
                    copied_rows = Some(sqlx::raw_sql(sqlx::AssertSqlSafe(copy_sql.as_str())).execute(&mut client).await.map_err(driver_error)?.rows_affected());
                    let trigger_rows = sqlx::query("SELECT sql FROM sqlite_schema WHERE type='trigger' AND tbl_name=? AND sql IS NOT NULL ORDER BY name COLLATE BINARY LIMIT 257").bind(table).fetch_all(&mut client).await.map_err(driver_error)?;
                    if trigger_rows.len() > 256 { return Err(unsupported("SQLite 表触发器数量超过 256 项，不能安全重建")); }
                    let triggers = trigger_rows.into_iter().map(|row| row.try_get::<String, _>("sql").map_err(driver_error)).collect::<AppResult<Vec<_>>>()?;
                    if triggers.iter().any(|trigger| trigger.len() > 64 * 1024) { return Err(unsupported("SQLite 表触发器定义超过 64 KiB，不能安全重建")); }
                    let external_triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_schema WHERE type='trigger' AND tbl_name<>?").bind(table).fetch_one(&mut client).await.map_err(driver_error)?;
                    if external_triggers > 0 { return Err(unsupported("数据库含有其他表的触发器；为避免失效引用，暂不重建该表")); }
                    let view_rows = sqlx::query("SELECT name,sql FROM sqlite_schema WHERE type='view' AND sql IS NOT NULL ORDER BY name COLLATE BINARY LIMIT 257").fetch_all(&mut client).await.map_err(driver_error)?;
                    if view_rows.len() > 256 { return Err(unsupported("SQLite 视图数量超过 256 项，不能安全重建")); }
                    let views = view_rows.into_iter().map(|row| Ok((row.try_get::<String, _>("name").map_err(driver_error)?, row.try_get::<String, _>("sql").map_err(driver_error)?))).collect::<AppResult<Vec<_>>>()?;
                    if views.iter().any(|(_, sql)| sql.len() > 64 * 1024) { return Err(unsupported("SQLite 视图定义超过 64 KiB，不能安全重建")); }
                    for (view, _) in &views {
                        let drop_view = format!("DROP VIEW {}", quote(view));
                        sqlx::raw_sql(sqlx::AssertSqlSafe(drop_view.as_str())).execute(&mut client).await.map_err(driver_error)?;
                    }
                    let source_drop = format!("DROP TABLE {}", quote(table));
                    sqlx::raw_sql(sqlx::AssertSqlSafe(source_drop.as_str())).execute(&mut client).await.map_err(driver_error)?;
                    let rename = format!("ALTER TABLE {} RENAME TO {}", quote(&temp), quote(table));
                    sqlx::raw_sql(sqlx::AssertSqlSafe(rename.as_str())).execute(&mut client).await.map_err(driver_error)?;
                    for index in &design.indexes {
                        let ddl = format!("CREATE {}INDEX {} ON {} ({})", if index.kind == DatabaseTableIndexKind::Unique { "UNIQUE " } else { "" }, quote(&index.name), quote(table), index.columns.iter().map(|column| quote(&column.column)).collect::<Vec<_>>().join(","));
                        sqlx::raw_sql(sqlx::AssertSqlSafe(ddl.as_str())).execute(&mut client).await.map_err(driver_error)?;
                    }
                    for trigger in triggers { sqlx::raw_sql(sqlx::AssertSqlSafe(trigger.as_str())).execute(&mut client).await.map_err(driver_error)?; }
                    for (_, view_sql) in &views { sqlx::raw_sql(sqlx::AssertSqlSafe(view_sql.as_str())).execute(&mut client).await.map_err(driver_error)?; }
                    let violations = sqlx::query("PRAGMA foreign_key_check").fetch_optional(&mut client).await.map_err(driver_error)?;
                    if violations.is_some() { return Err(AppErrorDto::new("database.conflict", "SQLite 表重建会产生外键违规，原表已回滚恢复")); }
                }
                _ => {
                    for statement in &prepared.preview.sql {
                        if statement.starts_with("--") || statement == "PRAGMA foreign_keys=OFF" || statement == "BEGIN IMMEDIATE" || statement == "PRAGMA foreign_key_check" || statement == "COMMIT" || statement == "PRAGMA foreign_keys=ON" { continue; }
                        let result = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.as_str())).execute(&mut client).await.map_err(driver_error)?;
                        if prepared.copy_data && statement.starts_with("INSERT INTO ") { copied_rows = Some(result.rows_affected()); }
                    }
                }
            }
            sqlx::query("COMMIT").execute(&mut client).await.map_err(driver_error)?;
            Ok::<_, AppErrorDto>((prepared, copied_rows))
        }.await;
        let response = match result {
            Ok((prepared, copied_rows)) => {
                if migration {
                    sqlx::query("PRAGMA foreign_keys=ON")
                        .execute(&mut client)
                        .await
                        .map_err(driver_error)?;
                }
                Ok(DatabaseTableOperationResult {
                    database: prepared.preview.database,
                    table: prepared.target_table,
                    action: prepared.action.into(),
                    complete: true,
                    copied_rows: copied_rows.map(|count| count.to_string()),
                    warning: None,
                })
            }
            Err(error) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut client).await;
                if migration {
                    let _ = sqlx::query("PRAGMA foreign_keys=ON")
                        .execute(&mut client)
                        .await;
                }
                Err(error)
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(1), client.close()).await;
        response
    }
}
