use super::{domain::*, query::query_error};
use crate::error::{AppErrorDto, AppResult};
use futures::TryStreamExt;
use sha2::{Digest, Sha256};
use sqlx::{Row, mysql::MySqlConnection};
use std::collections::{BTreeMap, HashSet};

pub(super) fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}
pub(super) fn qualified(definition: &DatabaseTableDefinition) -> String {
    format!(
        "{}.{}",
        quote(&definition.database),
        quote(&definition.table)
    )
}
pub(super) fn fingerprint(definition: &DatabaseTableDefinition) -> String {
    // Length prefixes, explicit NULL markers and binary casts preserve case,
    // trailing bytes and field boundaries independently of column collations.
    let fields: Vec<_> = definition.columns.iter().map(|column| {
        let name=quote(&column.name);
        format!("IF({name} IS NULL,'N;',CONCAT('V',OCTET_LENGTH(CAST({name} AS BINARY)),':',CAST({name} AS BINARY),';'))")
    }).collect();
    format!("SHA2(CONCAT({}),256)", fields.join(","))
}
pub(super) fn scalar_type(kind: &str) -> bool {
    matches!(
        kind,
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "bigint"
            | "decimal"
            | "float"
            | "double"
            | "year"
            | "char"
            | "varchar"
            | "tinytext"
            | "text"
            | "mediumtext"
            | "longtext"
            | "enum"
            | "set"
            | "json"
            | "date"
            | "datetime"
            | "timestamp"
            | "time"
    )
}
pub(super) fn preview_type(kind: &str) -> bool {
    matches!(
        kind,
        "char"
            | "varchar"
            | "tinytext"
            | "text"
            | "mediumtext"
            | "longtext"
            | "enum"
            | "set"
            | "json"
    )
}
pub(super) fn hash_valid(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn unsupported(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

type UniqueIndexes = BTreeMap<String, Vec<(Option<String>, Option<u64>, u64)>>;
pub(super) struct RawTable {
    database: String,
    table: String,
    table_type: String,
    engine: Option<String>,
    columns: Vec<DatabaseTableColumn>,
    indexes: UniqueIndexes,
}

pub(super) async fn read(
    connection: &mut MySqlConnection,
    database: &str,
    table: &str,
) -> AppResult<RawTable> {
    validate_database_name(database)?;
    validate_database_name(table)?;
    let header=sqlx::query("SELECT TABLE_TYPE, ENGINE FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ?")
        .bind(database).bind(table).fetch_optional(&mut *connection).await.map_err(query_error)?
        .ok_or_else(||AppErrorDto::new("database.not_found","表不存在或当前账号不可见"))?;
    let table_type: String = header.try_get("TABLE_TYPE").map_err(query_error)?;
    let engine: Option<String> = header.try_get("ENGINE").map_err(query_error)?;
    if table_type.len() > 64 || engine.as_ref().is_some_and(|value| value.len() > 64) {
        return Err(unsupported("表属性超过预算"));
    }
    let mut columns = Vec::new();
    let mut bytes = 0usize;
    {
        let mut rows=sqlx::query("SELECT COLUMN_NAME,DATA_TYPE,LEFT(COLUMN_TYPE,4096) native_type,SHA2(COLUMN_TYPE,256) type_hash,SHA2(CONCAT(COALESCE(EXTRA,''),'|',COALESCE(GENERATION_EXPRESSION,'')),256) expression_hash,IS_NULLABLE,EXTRA,(GENERATION_EXPRESSION<>'') is_generated,(COLUMN_DEFAULT IS NOT NULL) has_default,SHA2(COALESCE(COLUMN_DEFAULT,''),256) default_hash,COLLATION_NAME,CAST(NUMERIC_PRECISION AS UNSIGNED) NUMERIC_PRECISION,CAST(NUMERIC_SCALE AS UNSIGNED) NUMERIC_SCALE,CAST(CHARACTER_MAXIMUM_LENGTH AS UNSIGNED) CHARACTER_MAXIMUM_LENGTH FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY ORDINAL_POSITION LIMIT 257")
            .bind(database).bind(table).fetch(&mut *connection);
        while let Some(row) = rows.try_next().await.map_err(query_error)? {
            if columns.len() == 256 {
                return Err(unsupported("编辑器最多读取 256 列"));
            }
            let name: String = row.try_get("COLUMN_NAME").map_err(query_error)?;
            validate_database_name(&name)?;
            let data_type: String = row.try_get("DATA_TYPE").map_err(query_error)?;
            let extra: String = row.try_get("EXTRA").map_err(query_error)?;
            let nullable: String = row.try_get("IS_NULLABLE").map_err(query_error)?;
            let generated: i64 = row.try_get("is_generated").map_err(query_error)?;
            let has_default: i64 = row.try_get("has_default").map_err(query_error)?;
            let precision: Option<u64> = row.try_get("NUMERIC_PRECISION").map_err(query_error)?;
            let scale: Option<u64> = row.try_get("NUMERIC_SCALE").map_err(query_error)?;
            let maximum: Option<u64> = row
                .try_get("CHARACTER_MAXIMUM_LENGTH")
                .map_err(query_error)?;
            let column = DatabaseTableColumn {
                name,
                data_type: data_type.clone(),
                native_type: row.try_get("native_type").map_err(query_error)?,
                type_hash: row.try_get("type_hash").map_err(query_error)?,
                expression_hash: row.try_get("expression_hash").map_err(query_error)?,
                nullable: nullable == "YES",
                generated: generated != 0,
                auto_increment: extra.contains("auto_increment"),
                has_default: has_default != 0
                    || nullable == "YES"
                    || extra.contains("auto_increment"),
                default_hash: row.try_get("default_hash").map_err(query_error)?,
                collation: row.try_get("COLLATION_NAME").map_err(query_error)?,
                numeric_precision: precision.and_then(|n| n.try_into().ok()),
                numeric_scale: scale.and_then(|n| n.try_into().ok()),
                max_characters: maximum.map(|n| n.to_string()),
                editable: generated == 0 && scalar_type(&data_type),
            };
            bytes += 512
                + column.name.len()
                + column.native_type.len()
                + column.collation.as_ref().map_or(0, String::len);
            if bytes > 192 * 1024 {
                return Err(unsupported(
                    "表定义超过编辑器 192 KiB 预算，请使用 SQL 查询",
                ));
            }
            columns.push(column);
        }
    }
    if columns.is_empty() {
        return Err(unsupported("表没有可读取字段"));
    }
    let mut indexes = UniqueIndexes::new();
    {
        let mut rows=sqlx::query("SELECT INDEX_NAME,COLUMN_NAME,CAST(SUB_PART AS UNSIGNED) SUB_PART,CAST(SEQ_IN_INDEX AS UNSIGNED) SEQ_IN_INDEX FROM information_schema.STATISTICS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? AND NON_UNIQUE=0 ORDER BY INDEX_NAME,SEQ_IN_INDEX LIMIT 1025")
            .bind(database).bind(table).fetch(&mut *connection);
        let mut count = 0;
        while let Some(row) = rows.try_next().await.map_err(query_error)? {
            count += 1;
            if count > 1024 {
                return Err(unsupported("唯一索引定义超过 1024 项预算"));
            }
            let name: String = row.try_get("INDEX_NAME").map_err(query_error)?;
            validate_database_name(&name)?;
            let column: Option<String> = row.try_get("COLUMN_NAME").map_err(query_error)?;
            if let Some(column) = &column {
                validate_database_name(column)?;
            }
            let prefix: Option<u64> = row.try_get("SUB_PART").map_err(query_error)?;
            let ordinal: u64 = row.try_get("SEQ_IN_INDEX").map_err(query_error)?;
            bytes += name.len() + column.as_ref().map_or(0, String::len) + 32;
            if bytes > 512 * 1024 {
                return Err(unsupported("表定义超过 512 KiB 预算"));
            }
            indexes
                .entry(name)
                .or_default()
                .push((column, prefix, ordinal));
        }
    }
    Ok(RawTable {
        database: database.into(),
        table: table.into(),
        table_type,
        engine,
        columns,
        indexes,
    })
}
impl RawTable {
    pub(super) fn finish(self) -> AppResult<DatabaseTableDefinition> {
        let Self {
            database,
            table,
            table_type,
            engine,
            columns,
            indexes,
        } = self;
        let mut candidates: Vec<_> = indexes.iter().collect();
        candidates.sort_by_key(|(name, _)| (*name != "PRIMARY", *name));
        let key_columns = candidates
            .into_iter()
            .find_map(|(_, parts)| {
                if parts.is_empty() || parts.len() > 16 {
                    return None;
                }
                let names: Option<Vec<_>> = parts
                    .iter()
                    .map(|(name, prefix, _)| if prefix.is_none() { name.clone() } else { None })
                    .collect();
                let names = names?;
                let mut seen = HashSet::new();
                if names.iter().all(|name| {
                    seen.insert(name)
                        && columns.iter().any(|column| {
                            &column.name == name
                                && !column.nullable
                                && (scalar_type(&column.data_type)
                                    || matches!(column.data_type.as_str(), "binary" | "varbinary"))
                        })
                }) {
                    Some(names)
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let encoded =
            serde_json::to_vec(&(&database, &table, &table_type, &engine, &columns, &indexes))
                .map_err(|_| unsupported("表定义无法编码"))?;
        if encoded.len() > 512 * 1024 {
            return Err(unsupported("表定义超过 512 KiB 预算"));
        }
        let schema_hash = format!("{:x}", Sha256::digest(encoded));
        let read_only_reason = if table_type != "BASE TABLE" {
            Some("视图仅支持浏览".into())
        } else if engine.as_deref() != Some("InnoDB") {
            Some("当前仅编辑 InnoDB 事务表".into())
        } else if columns.len() > 255 {
            Some("256 列表仅支持浏览，编辑定位摘要需要一个结果列".into())
        } else if key_columns.is_empty() {
            Some("没有完整、非空且类型受支持的主键或唯一键，不能可靠定位行".into())
        } else {
            None
        };
        Ok(DatabaseTableDefinition {
            total_rows: None,
            database,
            schema: None,
            table,
            engine,
            schema_hash,
            columns,
            key_columns,
            editable: read_only_reason.is_none(),
            read_only_reason,
        })
    }
}
