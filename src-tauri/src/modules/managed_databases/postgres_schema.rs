use super::{
    domain::{
        self, DatabaseForeignKeyAction, DatabaseTableColumnDesign, DatabaseTableDefault,
        DatabaseTableDesign, DatabaseTableForeignKeyDesign, DatabaseTableIndexColumn,
        DatabaseTableIndexDesign, DatabaseTableIndexKind, DatabaseTableOperation,
        DatabaseTableOperationPreview, DatabaseTableOperationResult, DatabaseTableSchema,
        validate_database_name,
    },
    postgres::{PostgresConnection, db_error},
    service::{ManagedDatabaseService, busy},
    table_domain::MAX_TABLE_SCHEMA_COLUMNS,
};
use crate::error::{AppErrorDto, AppResult};
use futures::TryStreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Connection as _, Row, postgres::PgConnection};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

fn unsupported(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

pub(super) fn quote(value: &str) -> AppResult<String> {
    validate_database_name(value)?;
    if value.len() > 63 {
        return Err(domain::invalid(
            "identifier",
            "PostgreSQL 标识符不能超过 63 个 UTF-8 字节",
        ));
    }
    Ok(format!("\"{}\"", value.replace('"', "\"\"")))
}

fn qualified(schema: &str, table: &str) -> AppResult<String> {
    Ok(format!("{}.{}", quote(schema)?, quote(table)?))
}

fn literal(value: &str) -> AppResult<String> {
    if value.len() > 2048 || value.chars().any(char::is_control) {
        return Err(domain::invalid("value", "文本超过预算或包含控制字符"));
    }
    Ok(format!("'{}'", value.replace('\'', "''")))
}

pub(super) fn type_sql(column: &DatabaseTableColumnDesign) -> AppResult<String> {
    if column.unsigned
        || !column.enum_values.is_empty()
        || column.generated_expression.is_some()
        || column.generated_stored
    {
        return Err(unsupported(
            "PostgreSQL 不支持 MySQL 无符号、ENUM/SET 或生成表达式选项",
        ));
    }
    let kind = column.data_type.to_ascii_lowercase();
    let sized = matches!(kind.as_str(), "varchar" | "char");
    let numeric = kind == "numeric";
    let valid = matches!(
        kind.as_str(),
        "smallint"
            | "integer"
            | "bigint"
            | "numeric"
            | "real"
            | "double precision"
            | "boolean"
            | "text"
            | "varchar"
            | "char"
            | "bytea"
            | "date"
            | "time"
            | "timestamp"
            | "timestamptz"
            | "uuid"
            | "json"
            | "jsonb"
    );
    if !valid {
        return Err(domain::invalid(
            "dataType",
            "PostgreSQL 字段类型不在安全白名单内",
        ));
    }
    if sized {
        let length = column
            .length
            .ok_or_else(|| domain::invalid("length", "CHAR/VARCHAR 必须指定长度"))?;
        let maximum = 10_485_760;
        if length == 0 || length > maximum || column.scale.is_some() {
            return Err(domain::invalid("length", "字符长度或小数位无效"));
        }
        Ok(format!("{kind}({length})"))
    } else if numeric {
        match (column.length, column.scale) {
            (Some(precision), Some(scale))
                if (1..=1000).contains(&precision) && scale <= precision =>
            {
                Ok(format!("{kind}({precision},{scale})"))
            }
            (Some(precision), None) if (1..=1000).contains(&precision) => {
                Ok(format!("{kind}({precision})"))
            }
            (None, None) => Ok(kind),
            _ => Err(domain::invalid("precision", "NUMERIC 精度或小数位无效")),
        }
    } else if column.length.is_some() || column.scale.is_some() {
        Err(domain::invalid(
            "length",
            "此 PostgreSQL 类型不接受长度或小数位",
        ))
    } else {
        Ok(kind)
    }
}

fn default_sql(
    column: &DatabaseTableColumnDesign,
    allow_preserve: bool,
) -> AppResult<Option<String>> {
    match &column.default {
        DatabaseTableDefault::Preserve if allow_preserve => Ok(None),
        DatabaseTableDefault::Preserve => Err(domain::invalid("default", "新字段不能保留旧默认值")),
        DatabaseTableDefault::None => Ok(None),
        DatabaseTableDefault::Null if column.nullable => Ok(Some("NULL".into())),
        DatabaseTableDefault::Null => {
            Err(domain::invalid("default", "非空字段不能使用 NULL 默认值"))
        }
        DatabaseTableDefault::Literal { value } => Ok(Some(literal(value)?)),
        DatabaseTableDefault::CurrentTimestamp { precision }
            if matches!(column.data_type.as_str(), "timestamp" | "timestamptz")
                && precision.is_none_or(|value| value <= 6) =>
        {
            Ok(Some(precision.map_or_else(
                || "CURRENT_TIMESTAMP".into(),
                |value| format!("CURRENT_TIMESTAMP({value})"),
            )))
        }
        DatabaseTableDefault::CurrentTimestamp { .. } => Err(domain::invalid(
            "default",
            "CURRENT_TIMESTAMP 仅适用于时间戳类型，精度最多 6",
        )),
    }
}

fn validate_design(database: &str, schema: &str, design: &DatabaseTableDesign) -> AppResult<()> {
    validate_database_name(database)?;
    validate_database_name(schema)?;
    if design.engine != "PostgreSQL"
        || !design.character_set.is_empty()
        || !design.collation.is_empty()
        || design.columns.is_empty()
        || design.columns.len() > MAX_TABLE_SCHEMA_COLUMNS
        || design.indexes.len() > 64
        || design.foreign_keys.len() > 64
    {
        return Err(domain::invalid(
            "design",
            "PostgreSQL 表设计含不支持的引擎选项或超出结构预算",
        ));
    }
    if design.comment.len() > 2048 || design.comment.chars().any(char::is_control) {
        return Err(domain::invalid("comment", "表注释超过预算或包含控制字符"));
    }
    let mut names = HashSet::new();
    let mut primary = Vec::new();
    for column in &design.columns {
        validate_database_name(&column.name)?;
        if !names.insert(column.name.as_str()) {
            return Err(domain::invalid("columns", "字段名称不能重复"));
        }
        if column.comment.len() > 1024 || column.comment.chars().any(char::is_control) {
            return Err(domain::invalid("comment", "字段注释超过预算或包含控制字符"));
        }
        let _ = type_sql(column)?;
        let _ = default_sql(column, column.source_name.is_some())?;
        if column.auto_increment
            && (column.nullable
                || !matches!(column.data_type.as_str(), "smallint" | "integer" | "bigint"))
        {
            return Err(domain::invalid(
                "autoIncrement",
                "IDENTITY 仅支持非空整数列",
            ));
        }
        if let Some(order) = column.primary_key_order {
            primary.push((order, column.name.as_str()));
        }
    }
    primary.sort_by_key(|value| value.0);
    if primary.len() > 16
        || primary
            .iter()
            .enumerate()
            .any(|(index, value)| value.0 as usize != index + 1)
    {
        return Err(domain::invalid(
            "primaryKeyOrder",
            "主键顺序必须从 1 开始连续且最多 16 列",
        ));
    }
    let mut index_names = HashSet::new();
    for index in &design.indexes {
        validate_database_name(&index.name)?;
        if !index_names.insert(index.name.as_str())
            || index.columns.is_empty()
            || index.columns.len() > 16
            || index.comment.len() > 1024
            || index.comment.chars().any(char::is_control)
            || !matches!(
                index.kind,
                DatabaseTableIndexKind::Normal | DatabaseTableIndexKind::Unique
            )
            || !matches!(index.method.to_ascii_lowercase().as_str(), "btree" | "hash")
        {
            return Err(domain::invalid(
                "indexes",
                "PostgreSQL 仅支持 1—16 列的 BTREE/HASH 普通或唯一索引",
            ));
        }
        let mut indexed = HashSet::new();
        for part in &index.columns {
            validate_database_name(&part.column)?;
            if part.prefix_length.is_some()
                || !names.contains(part.column.as_str())
                || !indexed.insert(part.column.as_str())
            {
                return Err(domain::invalid("indexes", "索引字段不存在、重复或含前缀"));
            }
        }
    }
    for foreign in &design.foreign_keys {
        validate_database_name(&foreign.name)?;
        validate_database_name(&foreign.referenced_database)?;
        validate_database_name(&foreign.referenced_table)?;
        let referenced_schema = foreign
            .referenced_schema
            .as_deref()
            .ok_or_else(|| domain::invalid("referencedSchema", "PostgreSQL 外键需要引用 Schema"))?;
        validate_database_name(referenced_schema)?;
        if foreign.referenced_database != database
            || foreign.columns.is_empty()
            || foreign.columns.len() > 16
            || foreign.columns.len() != foreign.referenced_columns.len()
        {
            return Err(domain::invalid(
                "foreignKeys",
                "PostgreSQL 外键必须在同一数据库中有完整的复合字段映射",
            ));
        }
        for name in &foreign.columns {
            if !names.contains(name.as_str()) {
                return Err(domain::invalid("foreignKeys", "外键本地字段不存在"));
            }
        }
        for name in &foreign.referenced_columns {
            validate_database_name(name)?;
        }
    }
    Ok(())
}

fn column_definition(
    column: &DatabaseTableColumnDesign,
    allow_preserve: bool,
) -> AppResult<String> {
    let mut sql = format!("{} {}", quote(&column.name)?, type_sql(column)?);
    if column.auto_increment {
        sql.push_str(" GENERATED BY DEFAULT AS IDENTITY");
    }
    sql.push_str(if column.nullable {
        " NULL"
    } else {
        " NOT NULL"
    });
    if let Some(default) = default_sql(column, allow_preserve)? {
        sql.push_str(" DEFAULT ");
        sql.push_str(&default);
    }
    Ok(sql)
}

fn key_columns(design: &DatabaseTableDesign) -> AppResult<Vec<String>> {
    let mut columns: Vec<_> = design
        .columns
        .iter()
        .filter_map(|column| column.primary_key_order.map(|order| (order, &column.name)))
        .collect();
    columns.sort_by_key(|item| item.0);
    columns.into_iter().map(|item| quote(item.1)).collect()
}

fn action(value: DatabaseForeignKeyAction) -> &'static str {
    match value {
        DatabaseForeignKeyAction::Restrict => "RESTRICT",
        DatabaseForeignKeyAction::Cascade => "CASCADE",
        DatabaseForeignKeyAction::SetNull => "SET NULL",
        DatabaseForeignKeyAction::NoAction => "NO ACTION",
    }
}

fn foreign_sql(foreign: &DatabaseTableForeignKeyDesign) -> AppResult<String> {
    let local = foreign
        .columns
        .iter()
        .map(|name| quote(name))
        .collect::<AppResult<Vec<_>>>()?
        .join(",");
    let referenced = foreign
        .referenced_columns
        .iter()
        .map(|name| quote(name))
        .collect::<AppResult<Vec<_>>>()?
        .join(",");
    let schema = foreign
        .referenced_schema
        .as_deref()
        .ok_or_else(|| domain::invalid("referencedSchema", "PostgreSQL 外键需要引用 Schema"))?;
    Ok(format!(
        "CONSTRAINT {} FOREIGN KEY ({local}) REFERENCES {} ({referenced}) ON DELETE {} ON UPDATE {}",
        quote(&foreign.name)?,
        qualified(schema, &foreign.referenced_table)?,
        action(foreign.on_delete),
        action(foreign.on_update)
    ))
}

fn index_statements(
    schema: &str,
    table: &str,
    index: &DatabaseTableIndexDesign,
) -> AppResult<Vec<String>> {
    let unique = if index.kind == DatabaseTableIndexKind::Unique {
        "UNIQUE "
    } else {
        ""
    };
    let columns = index
        .columns
        .iter()
        .map(|part| quote(&part.column))
        .collect::<AppResult<Vec<_>>>()?
        .join(",");
    let mut statements = vec![format!(
        "CREATE {unique}INDEX {} ON {} USING {} ({columns})",
        quote(&index.name)?,
        qualified(schema, table)?,
        index.method.to_ascii_lowercase()
    )];
    if !index.comment.is_empty() {
        statements.push(format!(
            "COMMENT ON INDEX {}.{} IS {}",
            quote(schema)?,
            quote(&index.name)?,
            literal(&index.comment)?
        ));
    }
    Ok(statements)
}

async fn table_exists(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    table: &str,
) -> AppResult<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_catalog=$1 AND table_schema=$2 AND table_name=$3 AND table_type='BASE TABLE')",
    )
    .bind(database)
    .bind(schema)
    .bind(table)
    .fetch_one(&mut *connection)
    .await
    .map_err(db_error)
}

pub(super) async fn load(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    table: &str,
) -> AppResult<DatabaseTableSchema> {
    validate_database_name(database)?;
    validate_database_name(schema)?;
    validate_database_name(table)?;
    let definition = super::postgres_table::read(connection, database, schema, table).await?;
    let relation_oid: i64 = sqlx::query_scalar(
        "SELECT c.oid::bigint FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND c.relname=$2",
    )
    .bind(schema)
    .bind(table)
    .fetch_one(&mut *connection)
    .await
    .map_err(db_error)?;
    let comment: Option<String> =
        sqlx::query_scalar("SELECT pg_catalog.obj_description($1::oid,'pg_class')")
            .bind(relation_oid)
            .fetch_one(&mut *connection)
            .await
            .map_err(db_error)?;
    let mut primary = BTreeMap::new();
    for (index, name) in definition.key_columns.iter().enumerate() {
        primary.insert(name.as_str(), index as u32 + 1);
    }
    let mut columns = Vec::with_capacity(definition.columns.len());
    let mut rows = sqlx::query(
        "SELECT c.column_name,c.data_type,c.character_maximum_length::bigint AS length,c.numeric_precision::bigint AS precision,c.numeric_scale::bigint AS scale,c.is_nullable,c.is_identity,c.is_generated,c.column_default,c.ordinal_position::smallint AS ordinal,pg_catalog.col_description($4::oid,c.ordinal_position::smallint) AS comment FROM information_schema.columns c WHERE c.table_catalog=$1 AND c.table_schema=$2 AND c.table_name=$3 ORDER BY c.ordinal_position LIMIT 257",
    )
    .bind(database)
    .bind(schema)
    .bind(table)
    .bind(relation_oid)
    .fetch(&mut *connection);
    while let Some(row) = rows.try_next().await.map_err(db_error)? {
        if columns.len() == MAX_TABLE_SCHEMA_COLUMNS {
            return Err(unsupported("PostgreSQL 表字段超过 256 列设计预算"));
        }
        let name: String = row.try_get("column_name").map_err(db_error)?;
        let native: String = row.try_get("data_type").map_err(db_error)?;
        let data_type = match native.as_str() {
            "character varying" => "varchar",
            "character" => "char",
            "timestamp without time zone" => "timestamp",
            "timestamp with time zone" => "timestamptz",
            "time without time zone" => "time",
            "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision"
            | "boolean" | "text" | "bytea" | "date" | "uuid" | "json" | "jsonb" => native.as_str(),
            _ => {
                return Err(unsupported(
                    "表含 PostgreSQL 自定义、数组或未支持类型，暂不能在设计器中安全往返",
                ));
            }
        }
        .to_owned();
        let generated: String = row.try_get("is_generated").map_err(db_error)?;
        if generated != "NEVER" {
            return Err(unsupported(
                "表含生成列，浏览和复制可用，设计器当前不支持修改",
            ));
        }
        let nullable: String = row.try_get("is_nullable").map_err(db_error)?;
        let identity: String = row.try_get("is_identity").map_err(db_error)?;
        let default: Option<String> = row.try_get("column_default").map_err(db_error)?;
        let length: Option<i64> = row.try_get("length").map_err(db_error)?;
        let precision: Option<i64> = row.try_get("precision").map_err(db_error)?;
        let scale: Option<i64> = row.try_get("scale").map_err(db_error)?;
        let ordinal: i16 = row.try_get("ordinal").map_err(db_error)?;
        let comment: Option<String> = row.try_get("comment").map_err(db_error)?;
        let auto_increment = identity == "YES"
            || default
                .as_deref()
                .is_some_and(|value| value.starts_with("nextval("));
        columns.push(DatabaseTableColumnDesign {
            source_name: Some(name.clone()),
            name: name.clone(),
            data_type,
            enum_values: Vec::new(),
            length: if matches!(native.as_str(), "character varying" | "character") {
                length.and_then(|value| u32::try_from(value).ok())
            } else if native == "numeric" {
                precision.and_then(|value| u32::try_from(value).ok())
            } else {
                None
            },
            scale: if native == "numeric" {
                scale.and_then(|value| u32::try_from(value).ok())
            } else {
                None
            },
            unsigned: false,
            nullable: nullable == "YES",
            auto_increment,
            primary_key_order: primary.get(name.as_str()).copied(),
            default: DatabaseTableDefault::Preserve,
            comment: comment.unwrap_or_default(),
            generated_expression: None,
            generated_stored: false,
        });
        let _ = ordinal;
    }
    drop(rows);
    if columns.is_empty() {
        return Err(AppErrorDto::new(
            "database.not_found",
            "目标 PostgreSQL 表不存在",
        ));
    }
    type IndexPart = (u64, bool, String, String, String);
    let mut index_parts: BTreeMap<String, Vec<IndexPart>> = BTreeMap::new();
    let mut index_rows = sqlx::query(
        "SELECT ci.relname AS index_name,i.indisunique AS is_unique,am.amname AS method,a.attname AS column_name,k.ordinality,COALESCE(pg_catalog.obj_description(ci.oid,'pg_class'),'') AS comment,i.indpred IS NOT NULL AS partial,i.indexprs IS NOT NULL AS expressions,i.indnatts::integer AS all_attributes,i.indnkeyatts::integer AS key_attributes FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class t ON t.oid=i.indrelid JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace JOIN pg_catalog.pg_class ci ON ci.oid=i.indexrelid JOIN pg_catalog.pg_am am ON am.oid=ci.relam CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum,ordinality) JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.attnum WHERE n.nspname=$1 AND t.relname=$2 AND NOT i.indisprimary AND k.ordinality<=i.indnkeyatts ORDER BY ci.relname,k.ordinality LIMIT 1025",
    )
    .bind(schema)
    .bind(table)
    .fetch(&mut *connection);
    while let Some(row) = index_rows.try_next().await.map_err(db_error)? {
        let name: String = row.try_get("index_name").map_err(db_error)?;
        let partial: bool = row.try_get("partial").map_err(db_error)?;
        let expressions: bool = row.try_get("expressions").map_err(db_error)?;
        let all_attributes: i32 = row.try_get("all_attributes").map_err(db_error)?;
        let key_attributes: i32 = row.try_get("key_attributes").map_err(db_error)?;
        if partial || expressions || all_attributes != key_attributes {
            return Err(unsupported(
                "表含部分、表达式或 INCLUDE 索引，设计器当前不能安全往返",
            ));
        }
        index_parts.entry(name).or_default().push((
            row.try_get::<i64, _>("ordinality").map_err(db_error)? as u64,
            row.try_get("is_unique").map_err(db_error)?,
            row.try_get("method").map_err(db_error)?,
            row.try_get("column_name").map_err(db_error)?,
            row.try_get("comment").map_err(db_error)?,
        ));
    }
    drop(index_rows);
    if index_parts.len() > 64 {
        return Err(unsupported("PostgreSQL 索引超过 64 项设计预算"));
    }
    let mut indexes = Vec::with_capacity(index_parts.len());
    for (name, mut parts) in index_parts {
        parts.sort_by_key(|part| part.0);
        let (_, unique, method, _, comment) = parts
            .first()
            .cloned()
            .ok_or_else(|| unsupported("PostgreSQL 索引定义为空"))?;
        if parts
            .iter()
            .any(|part| part.1 != unique || part.2 != method || part.4 != comment)
            || !matches!(method.as_str(), "btree" | "hash")
        {
            return Err(unsupported("PostgreSQL 索引方法或元数据无法安全编辑"));
        }
        indexes.push(DatabaseTableIndexDesign {
            name,
            kind: if unique {
                DatabaseTableIndexKind::Unique
            } else {
                DatabaseTableIndexKind::Normal
            },
            method,
            columns: parts
                .into_iter()
                .map(|part| DatabaseTableIndexColumn {
                    column: part.3,
                    prefix_length: None,
                })
                .collect(),
            comment,
        });
    }
    type ForeignKeyPart = (u64, String, String, String, String, String, String);
    let mut foreign_parts: BTreeMap<String, Vec<ForeignKeyPart>> = BTreeMap::new();
    let mut foreign_rows = sqlx::query(
        "SELECT c.conname,local_column.attname AS local_column,referenced_schema.nspname AS referenced_schema,referenced_table.relname AS referenced_table,referenced_column.attname AS referenced_column,local_key.ordinality,c.confdeltype::text AS on_delete,c.confupdtype::text AS on_update FROM pg_catalog.pg_constraint c JOIN pg_catalog.pg_class local_table ON local_table.oid=c.conrelid JOIN pg_catalog.pg_namespace local_schema ON local_schema.oid=local_table.relnamespace JOIN pg_catalog.pg_class referenced_table ON referenced_table.oid=c.confrelid JOIN pg_catalog.pg_namespace referenced_schema ON referenced_schema.oid=referenced_table.relnamespace CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS local_key(attnum,ordinality) JOIN LATERAL unnest(c.confkey) WITH ORDINALITY AS referenced_key(attnum,ordinality) ON referenced_key.ordinality=local_key.ordinality JOIN pg_catalog.pg_attribute local_column ON local_column.attrelid=local_table.oid AND local_column.attnum=local_key.attnum JOIN pg_catalog.pg_attribute referenced_column ON referenced_column.attrelid=referenced_table.oid AND referenced_column.attnum=referenced_key.attnum WHERE c.contype='f' AND local_schema.nspname=$1 AND local_table.relname=$2 ORDER BY c.conname,local_key.ordinality LIMIT 1025",
    )
    .bind(schema)
    .bind(table)
    .fetch(&mut *connection);
    while let Some(row) = foreign_rows.try_next().await.map_err(db_error)? {
        let name: String = row.try_get("conname").map_err(db_error)?;
        foreign_parts.entry(name).or_default().push((
            row.try_get::<i64, _>("ordinality").map_err(db_error)? as u64,
            row.try_get("local_column").map_err(db_error)?,
            row.try_get("referenced_schema").map_err(db_error)?,
            row.try_get("referenced_table").map_err(db_error)?,
            row.try_get("referenced_column").map_err(db_error)?,
            row.try_get("on_delete").map_err(db_error)?,
            row.try_get("on_update").map_err(db_error)?,
        ));
    }
    drop(foreign_rows);
    if foreign_parts.len() > 64 {
        return Err(unsupported("PostgreSQL 外键超过 64 项设计预算"));
    }
    let mut foreign_keys = Vec::with_capacity(foreign_parts.len());
    for (name, mut parts) in foreign_parts {
        parts.sort_by_key(|part| part.0);
        let first = parts
            .first()
            .ok_or_else(|| unsupported("PostgreSQL 外键定义为空"))?;
        if parts.iter().any(|part| {
            part.2 != first.2 || part.3 != first.3 || part.5 != first.5 || part.6 != first.6
        }) {
            return Err(unsupported("PostgreSQL 复合外键定义不一致"));
        }
        let referenced_schema = first.2.clone();
        let referenced_table = first.3.clone();
        let on_delete = parse_action(&first.5)?;
        let on_update = parse_action(&first.6)?;
        let columns = parts.iter().map(|part| part.1.clone()).collect();
        let referenced_columns = parts.into_iter().map(|part| part.4).collect();
        foreign_keys.push(DatabaseTableForeignKeyDesign {
            name,
            columns,
            referenced_database: database.into(),
            referenced_schema: Some(referenced_schema),
            referenced_table,
            referenced_columns,
            on_delete,
            on_update,
        });
    }
    let design = DatabaseTableDesign {
        engine: "PostgreSQL".into(),
        character_set: String::new(),
        collation: String::new(),
        comment: comment.unwrap_or_default(),
        columns,
        indexes,
        foreign_keys,
    };
    let source = serde_json::to_vec(&(database, schema, table, &design))
        .map_err(|_| unsupported("PostgreSQL 表结构无法编码"))?;
    if source.len() > 512 * 1024 {
        return Err(unsupported("PostgreSQL 表结构超过 512 KiB 预算"));
    }
    Ok(DatabaseTableSchema {
        database: database.into(),
        schema: Some(schema.into()),
        table: table.into(),
        schema_hash: format!("{:x}", Sha256::digest(source)),
        design,
    })
}

pub(super) async fn export_sql(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    table: &str,
) -> AppResult<Vec<String>> {
    let mut design = load(connection, database, schema, table).await?.design;
    for column in &mut design.columns {
        column.default = DatabaseTableDefault::None;
    }
    let mut statements = create_sql(database, schema, table, &design)?;
    let mut defaults = sqlx::query(
        "SELECT c.column_name,c.is_identity,pg_catalog.pg_get_expr(d.adbin,d.adrelid) AS default_expression FROM information_schema.columns c JOIN pg_catalog.pg_class t ON t.relname=c.table_name JOIN pg_catalog.pg_namespace n ON n.nspname=c.table_schema AND n.oid=t.relnamespace LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attname=c.column_name LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid=t.oid AND d.adnum=a.attnum WHERE c.table_catalog=$1 AND c.table_schema=$2 AND c.table_name=$3 ORDER BY c.ordinal_position LIMIT 257",
    )
    .bind(database)
    .bind(schema)
    .bind(table)
    .fetch(&mut *connection);
    let target = qualified(schema, table)?;
    while let Some(row) = defaults.try_next().await.map_err(db_error)? {
        let name: String = row.try_get("column_name").map_err(db_error)?;
        let identity: String = row.try_get("is_identity").map_err(db_error)?;
        let expression: Option<String> = row.try_get("default_expression").map_err(db_error)?;
        if identity != "YES"
            && let Some(expression) = expression
        {
            if expression.len() > 4096
                || expression.contains(';')
                || expression.chars().any(char::is_control)
            {
                return Err(unsupported(
                    "PostgreSQL 默认表达式超过导出范围，已停止生成 SQL",
                ));
            }
            statements.push(format!(
                "ALTER TABLE {target} ALTER COLUMN {} SET DEFAULT {expression}",
                quote(&name)?
            ));
        }
    }
    drop(defaults);
    Ok(statements)
}

pub(super) fn export_sequence_sql(
    schema: &str,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<Vec<String>> {
    sequence_reset_statements(schema, table, design)
}

fn sequence_reset_statements(
    schema: &str,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<Vec<String>> {
    let target = qualified(schema, table)?;
    let sequence_table = literal(&target)?;
    design
        .columns
        .iter()
        .filter(|column| column.auto_increment)
        .map(|column| {
            let name = quote(&column.name)?;
            let sequence_column = literal(&column.name)?;
            Ok(format!(
                "SELECT pg_catalog.setval(pg_catalog.pg_get_serial_sequence({sequence_table},{sequence_column}), COALESCE((SELECT MAX({name}) FROM {target}),1), EXISTS(SELECT 1 FROM {target}))"
            ))
        })
        .collect()
}

fn parse_action(value: &str) -> AppResult<DatabaseForeignKeyAction> {
    match value {
        "a" => Ok(DatabaseForeignKeyAction::NoAction),
        "r" => Ok(DatabaseForeignKeyAction::Restrict),
        "c" => Ok(DatabaseForeignKeyAction::Cascade),
        "n" => Ok(DatabaseForeignKeyAction::SetNull),
        _ => Err(unsupported("PostgreSQL 外键动作不受设计器支持")),
    }
}

pub(super) fn create_sql(
    database: &str,
    schema: &str,
    table: &str,
    design: &DatabaseTableDesign,
) -> AppResult<Vec<String>> {
    validate_design(database, schema, design)?;
    let mut parts = design
        .columns
        .iter()
        .map(|column| column_definition(column, false))
        .collect::<AppResult<Vec<_>>>()?;
    let primary = key_columns(design)?;
    if !primary.is_empty() {
        parts.push(format!("PRIMARY KEY ({})", primary.join(",")));
    }
    for foreign in &design.foreign_keys {
        parts.push(foreign_sql(foreign)?);
    }
    let target = qualified(schema, table)?;
    let mut statements = vec![format!("CREATE TABLE {target} ({})", parts.join(","))];
    for index in &design.indexes {
        statements.extend(index_statements(schema, table, index)?);
    }
    if !design.comment.is_empty() {
        statements.push(format!(
            "COMMENT ON TABLE {target} IS {}",
            literal(&design.comment)?
        ));
    }
    for column in &design.columns {
        if !column.comment.is_empty() {
            statements.push(format!(
                "COMMENT ON COLUMN {target}.{} IS {}",
                quote(&column.name)?,
                literal(&column.comment)?
            ));
        }
    }
    Ok(statements)
}

#[derive(Serialize)]
struct Snapshot<'a> {
    database: &'a str,
    schema: &'a str,
    source_hash: Option<&'a str>,
    target_exists: bool,
}

async fn prepare(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    operation: &DatabaseTableOperation,
) -> AppResult<(DatabaseTableOperationPreview, Vec<String>)> {
    validate_database_name(database)?;
    validate_database_name(schema)?;
    let current_database: String = sqlx::query_scalar("SELECT pg_catalog.current_database()")
        .fetch_one(&mut *connection)
        .await
        .map_err(db_error)?;
    if current_database != database {
        return Err(domain::invalid(
            "database",
            "PostgreSQL 表操作数据库与连接会话不匹配",
        ));
    }
    let (source_table, target_table) = match operation {
        DatabaseTableOperation::Create {
            database: db,
            table,
            ..
        } => {
            if db != database {
                return Err(domain::invalid("database", "数据库不匹配"));
            }
            (None, Some(table.as_str()))
        }
        DatabaseTableOperation::Alter {
            database: db,
            table,
            ..
        }
        | DatabaseTableOperation::Drop {
            database: db,
            table,
            ..
        }
        | DatabaseTableOperation::Rename {
            database: db,
            table,
            ..
        } => {
            if db != database {
                return Err(domain::invalid("database", "数据库不匹配"));
            }
            (Some(table.as_str()), None)
        }
        DatabaseTableOperation::Copy {
            database: db,
            source_table,
            target_table,
            ..
        } => {
            if db != database {
                return Err(domain::invalid("database", "数据库不匹配"));
            }
            (Some(source_table.as_str()), Some(target_table.as_str()))
        }
    };
    if let Some(table) = source_table {
        validate_database_name(table)?;
    }
    if let Some(table) = target_table {
        validate_database_name(table)?;
    }
    let source = if let Some(table) = source_table {
        Some(load(connection, database, schema, table).await?)
    } else {
        None
    };
    let target_exists = if let Some(table) = target_table {
        table_exists(connection, database, schema, table).await?
    } else {
        false
    };
    let (result_table, impact, statements, copied_data) = match operation {
        DatabaseTableOperation::Create { table, design, .. } => {
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.already_exists",
                    "目标 PostgreSQL 表已存在",
                ));
            }
            (
                table.clone(),
                format!("在 Schema {schema} 中新建表 {table}。"),
                create_sql(database, schema, table, design)?,
                false,
            )
        }
        DatabaseTableOperation::Alter {
            table,
            expected_schema_hash,
            design,
            ..
        } => {
            let current = source
                .as_ref()
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在"))?;
            if current.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并预览",
                ));
            }
            (
                table.clone(),
                format!("更新 Schema {schema} 中表 {table} 的结构。"),
                alter_sql(connection, database, schema, table, &current.design, design).await?,
                false,
            )
        }
        DatabaseTableOperation::Drop {
            table,
            expected_schema_hash,
            ..
        } => {
            let current = source
                .as_ref()
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在"))?;
            if current.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并预览",
                ));
            }
            (
                table.clone(),
                format!("永久删除 Schema {schema} 中的表 {table} 及其数据。"),
                vec![format!("DROP TABLE {}", qualified(schema, table)?)],
                false,
            )
        }
        DatabaseTableOperation::Rename {
            table,
            new_table,
            expected_schema_hash,
            ..
        } => {
            let current = source
                .as_ref()
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在"))?;
            if current.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并预览",
                ));
            }
            if table_exists(connection, database, schema, new_table).await? {
                return Err(AppErrorDto::new(
                    "database.already_exists",
                    "PostgreSQL 目标表已存在",
                ));
            }
            (
                new_table.clone(),
                format!("将 Schema {schema} 中表 {table} 重命名为 {new_table}。"),
                vec![format!(
                    "ALTER TABLE {} RENAME TO {}",
                    qualified(schema, table)?,
                    quote(new_table)?
                )],
                false,
            )
        }
        DatabaseTableOperation::Copy {
            source_table,
            target_table,
            expected_schema_hash,
            copy_data,
            ..
        } => {
            let current = source
                .as_ref()
                .ok_or_else(|| AppErrorDto::new("database.not_found", "源表不存在"))?;
            if current.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "源表结构已变化，请重新读取并预览",
                ));
            }
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.already_exists",
                    "PostgreSQL 目标表已存在",
                ));
            }
            let mut statements = vec![format!(
                "CREATE TABLE {} (LIKE {} INCLUDING ALL)",
                qualified(schema, target_table)?,
                qualified(schema, source_table)?
            )];
            if *copy_data {
                statements.push(format!(
                    "INSERT INTO {} OVERRIDING SYSTEM VALUE SELECT * FROM {}",
                    qualified(schema, target_table)?,
                    qualified(schema, source_table)?
                ));
                statements.extend(sequence_reset_statements(
                    schema,
                    target_table,
                    &current.design,
                )?);
            }
            (
                target_table.clone(),
                if *copy_data {
                    format!("复制表 {source_table} 的结构与数据。")
                } else {
                    format!("仅复制表 {source_table} 的结构。")
                },
                statements,
                *copy_data,
            )
        }
    };
    let snapshot = Snapshot {
        database,
        schema,
        source_hash: source.as_ref().map(|schema| schema.schema_hash.as_str()),
        target_exists,
    };
    let payload = serde_json::to_vec(&(operation, snapshot))
        .map_err(|_| unsupported("PostgreSQL 表操作无法编码"))?;
    let confirmation_token = format!("{:x}", Sha256::digest(payload));
    Ok((
        DatabaseTableOperationPreview {
            confirmation_token,
            database: database.into(),
            table: result_table,
            sql: statements.clone(),
            impact,
            copy_data: copied_data,
        },
        statements,
    ))
}

async fn alter_sql(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    table: &str,
    current: &DatabaseTableDesign,
    desired: &DatabaseTableDesign,
) -> AppResult<Vec<String>> {
    validate_design(database, schema, desired)?;
    let target = qualified(schema, table)?;
    let mut statements = Vec::new();
    let mut used = HashSet::new();
    for column in &desired.columns {
        match column.source_name.as_deref() {
            None => statements.push(format!(
                "ALTER TABLE {target} ADD COLUMN {}",
                column_definition(column, false)?
            )),
            Some(source_name) => {
                let old = current
                    .columns
                    .iter()
                    .find(|old| old.name == source_name)
                    .ok_or_else(|| {
                        AppErrorDto::new(
                            "database.schema_changed",
                            "编辑器来源字段已不存在，请重新读取",
                        )
                    })?;
                used.insert(source_name);
                if old.name != column.name {
                    statements.push(format!(
                        "ALTER TABLE {target} RENAME COLUMN {} TO {}",
                        quote(&old.name)?,
                        quote(&column.name)?
                    ));
                }
                if old.data_type != column.data_type
                    || old.length != column.length
                    || old.scale != column.scale
                {
                    statements.push(format!(
                        "ALTER TABLE {target} ALTER COLUMN {} TYPE {}",
                        quote(&column.name)?,
                        type_sql(column)?
                    ));
                }
                if old.nullable != column.nullable {
                    statements.push(format!(
                        "ALTER TABLE {target} ALTER COLUMN {} {}",
                        quote(&column.name)?,
                        if column.nullable {
                            "DROP NOT NULL"
                        } else {
                            "SET NOT NULL"
                        }
                    ));
                }
                if !matches!(column.default, DatabaseTableDefault::Preserve) {
                    match default_sql(column, false)? {
                        Some(value) => statements.push(format!(
                            "ALTER TABLE {target} ALTER COLUMN {} SET DEFAULT {value}",
                            quote(&column.name)?
                        )),
                        None => statements.push(format!(
                            "ALTER TABLE {target} ALTER COLUMN {} DROP DEFAULT",
                            quote(&column.name)?
                        )),
                    }
                }
                if old.comment != column.comment {
                    let comment = if column.comment.is_empty() {
                        "NULL".to_owned()
                    } else {
                        literal(&column.comment)?
                    };
                    statements.push(format!(
                        "COMMENT ON COLUMN {target}.{} IS {comment}",
                        quote(&column.name)?
                    ));
                }
            }
        }
    }
    for old in &current.columns {
        if !used.contains(old.name.as_str()) {
            statements.push(format!(
                "ALTER TABLE {target} DROP COLUMN {}",
                quote(&old.name)?
            ));
        }
    }
    if current.comment != desired.comment {
        let comment = if desired.comment.is_empty() {
            "NULL".to_owned()
        } else {
            literal(&desired.comment)?
        };
        statements.push(format!("COMMENT ON TABLE {target} IS {comment}"));
    }
    let existing_indexes: HashSet<_> = current
        .indexes
        .iter()
        .map(|index| index.name.as_str())
        .collect();
    for old in &current.indexes {
        if !desired.indexes.iter().any(|index| index == old) {
            statements.push(format!(
                "DROP INDEX {}.{}",
                quote(schema)?,
                quote(&old.name)?
            ));
        }
    }
    for index in &desired.indexes {
        if !existing_indexes.contains(index.name.as_str()) || !current.indexes.contains(index) {
            statements.extend(index_statements(schema, table, index)?);
        }
    }
    let existing_foreign: HashSet<_> = current
        .foreign_keys
        .iter()
        .map(|key| key.name.as_str())
        .collect();
    for old in &current.foreign_keys {
        if !desired.foreign_keys.contains(old) {
            statements.push(format!(
                "ALTER TABLE {target} DROP CONSTRAINT {}",
                quote(&old.name)?
            ));
        }
    }
    for foreign in &desired.foreign_keys {
        if !existing_foreign.contains(foreign.name.as_str())
            || !current.foreign_keys.contains(foreign)
        {
            statements.push(format!(
                "ALTER TABLE {target} ADD {}",
                foreign_sql(foreign)?
            ));
        }
    }
    if current
        .columns
        .iter()
        .filter(|column| column.primary_key_order.is_some())
        .map(|column| (&column.name, column.primary_key_order))
        .collect::<Vec<_>>()
        != desired
            .columns
            .iter()
            .filter(|column| column.primary_key_order.is_some())
            .map(|column| (&column.name, column.primary_key_order))
            .collect::<Vec<_>>()
    {
        let old_name: Option<String> = sqlx::query_scalar(
            "SELECT c.conname FROM pg_catalog.pg_constraint c JOIN pg_catalog.pg_class t ON t.oid=c.conrelid JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace WHERE n.nspname=$1 AND t.relname=$2 AND c.contype='p'",
        )
        .bind(schema)
        .bind(table)
        .fetch_optional(&mut *connection)
        .await
        .map_err(db_error)?;
        if let Some(name) = old_name {
            statements.push(format!(
                "ALTER TABLE {target} DROP CONSTRAINT {}",
                quote(&name)?
            ));
        }
        let primary = key_columns(desired)?;
        if !primary.is_empty() {
            statements.push(format!(
                "ALTER TABLE {target} ADD PRIMARY KEY ({})",
                primary.join(",")
            ));
        }
    }
    if statements.is_empty() {
        return Err(unsupported("表结构没有可执行的差异"));
    }
    Ok(statements)
}

pub(super) async fn preview(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    operation: &DatabaseTableOperation,
) -> AppResult<DatabaseTableOperationPreview> {
    prepare(connection, database, schema, operation)
        .await
        .map(|(preview, _)| preview)
}

pub(super) async fn execute(
    connection: &mut PgConnection,
    database: &str,
    schema: &str,
    operation: &DatabaseTableOperation,
    confirmation_token: &str,
) -> AppResult<DatabaseTableOperationResult> {
    sqlx::query("BEGIN")
        .execute(&mut *connection)
        .await
        .map_err(db_error)?;
    let result: AppResult<DatabaseTableOperationResult> = async {
        sqlx::query("SET LOCAL lock_timeout = '5s'")
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        sqlx::query("SET LOCAL statement_timeout = '25s'")
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        if let Some(table) = match operation {
            DatabaseTableOperation::Alter { table, .. }
            | DatabaseTableOperation::Drop { table, .. }
            | DatabaseTableOperation::Rename { table, .. } => Some(table.as_str()),
            DatabaseTableOperation::Copy { source_table, .. } => Some(source_table.as_str()),
            DatabaseTableOperation::Create { .. } => None,
        } {
            let target = qualified(schema, table)?;
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "LOCK TABLE {target} IN ACCESS EXCLUSIVE MODE"
            )))
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        }
        let (preview, statements) = prepare(connection, database, schema, operation).await?;
        if preview.confirmation_token != confirmation_token {
            return Err(AppErrorDto::new(
                "database.schema_changed",
                "表结构或操作影响已变化，请重新读取并确认",
            ));
        }
        let mut copied_rows = None;
        for (index, statement) in statements.iter().enumerate() {
            let result = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.as_str()))
                .execute(&mut *connection)
                .await
                .map_err(db_error)?;
            if matches!(
                operation,
                DatabaseTableOperation::Copy {
                    copy_data: true,
                    ..
                }
            ) && index == 1
            {
                copied_rows = Some(result.rows_affected().to_string());
            }
        }
        sqlx::query("COMMIT")
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
        let action = match operation {
            DatabaseTableOperation::Create { .. } => "created",
            DatabaseTableOperation::Alter { .. } => "altered",
            DatabaseTableOperation::Drop { .. } => "dropped",
            DatabaseTableOperation::Rename { .. } => "renamed",
            DatabaseTableOperation::Copy { .. } => "copied",
        };
        Ok(DatabaseTableOperationResult {
            database: database.into(),
            table: preview.table,
            action: action.into(),
            complete: true,
            copied_rows,
            warning: None,
        })
    }
    .await;
    if result.is_err()
        && sqlx::query("ROLLBACK")
            .execute(&mut *connection)
            .await
            .is_err()
    {
        return Err(AppErrorDto::new(
            "database.execution_unknown",
            "PostgreSQL 表操作失败且回滚状态无法确认，请重新读取实际结构",
        ));
    };
    result
}

pub(super) async fn connect(
    connection: &PostgresConnection,
    database: &str,
    schema: &str,
    table: &str,
    timeout: Duration,
) -> AppResult<DatabaseTableSchema> {
    let mut postgres = super::postgres::connect_database(connection, database, timeout).await?;
    let result = load(&mut postgres, database, schema, table).await;
    let close = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
    match result {
        Err(error) => Err(error),
        Ok(schema) => {
            close
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL 元数据连接释放超时")
                        .retryable()
                })?
                .map_err(db_error)?;
            Ok(schema)
        }
    }
}

pub(super) async fn preview_database(
    connection: &PostgresConnection,
    database: &str,
    schema: &str,
    operation: &DatabaseTableOperation,
    timeout: Duration,
) -> AppResult<DatabaseTableOperationPreview> {
    let mut postgres = super::postgres::connect_database(connection, database, timeout).await?;
    let result = preview(&mut postgres, database, schema, operation).await;
    let close = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
    match result {
        Err(error) => Err(error),
        Ok(preview) => {
            close
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL 元数据连接释放超时")
                        .retryable()
                })?
                .map_err(db_error)?;
            Ok(preview)
        }
    }
}

pub(super) async fn execute_operation(
    connection: &PostgresConnection,
    service: &ManagedDatabaseService,
    context: PostgresTableOperationContext<'_>,
) -> AppResult<DatabaseTableOperationResult> {
    let PostgresTableOperationContext {
        owner,
        connection_id,
        database,
        schema,
        operation,
        token,
    } = context;
    if connection.owner != owner || connection.cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.stale_connection",
            "连接已关闭，请重新连接",
        ));
    }
    let _slot = service
        .0
        .operation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let _schema_change = service.reserve_database_schema_change(connection_id, database)?;
    let _physical = service
        .0
        .physical_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
        })?;
    let config = service.0.repository.get(connection_id).await?.config;
    let mut postgres = super::postgres::connect_database(
        connection,
        database,
        Duration::from_secs(u64::from(config.connect_timeout_seconds)),
    )
    .await?;
    let result = execute(
        &mut postgres,
        database,
        schema,
        operation,
        token.ok_or_else(|| domain::invalid("confirmationToken", "表操作预览已失效"))?,
    )
    .await;
    let close = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
    match result {
        Err(error) => Err(error),
        Ok(result) => {
            close
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL DDL 连接释放超时").retryable()
                })?
                .map_err(db_error)?;
            Ok(result)
        }
    }
}

pub(super) struct PostgresTableOperationContext<'a> {
    pub(super) owner: &'a str,
    pub(super) connection_id: &'a str,
    pub(super) database: &'a str,
    pub(super) schema: &'a str,
    pub(super) operation: &'a DatabaseTableOperation,
    pub(super) token: Option<&'a str>,
}
