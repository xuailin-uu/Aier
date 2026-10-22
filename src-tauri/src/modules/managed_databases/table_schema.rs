use super::{
    domain::*,
    service::{ManagedDatabaseService, busy, driver_error},
};
use crate::error::{AppErrorDto, AppResult};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{MySqlPool, Row};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

type TableIndexMetadata = (u64, DatabaseTableIndexColumn, bool, String, String);
type ForeignKeyMetadata = (u64, String, String, String, String, String);

fn quote(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

fn string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn qualified(database: &str, table: &str) -> String {
    format!("{}.{}", quote(database), quote(table))
}

fn schema_error(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.schema_invalid", message)
}

fn unsupported(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

fn hash_valid(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn data_type_supported(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "decimal"
            | "numeric"
            | "float"
            | "double"
            | "char"
            | "varchar"
            | "binary"
            | "varbinary"
            | "tinytext"
            | "text"
            | "mediumtext"
            | "longtext"
            | "tinyblob"
            | "blob"
            | "mediumblob"
            | "longblob"
            | "bit"
            | "enum"
            | "set"
            | "date"
            | "datetime"
            | "timestamp"
            | "time"
            | "year"
            | "json"
            | "geometry"
            | "point"
            | "linestring"
            | "polygon"
    )
}

fn parse_enum_values(column_type: &str, data_type: &str) -> AppResult<Vec<String>> {
    let prefix = format!("{data_type}(");
    if column_type.len() <= prefix.len()
        || !column_type[..prefix.len()].eq_ignore_ascii_case(&prefix)
        || !column_type.ends_with(')')
    {
        return Err(unsupported("ENUM/SET 类型定义无法解析"));
    }
    let body = &column_type[prefix.len()..column_type.len() - 1];
    let mut chars = body.chars().peekable();
    let mut values = Vec::new();
    loop {
        while chars.peek().is_some_and(|value| value.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        if chars.next() != Some('\'') {
            return Err(unsupported("ENUM/SET 类型定义无法解析"));
        }
        let mut value = String::new();
        let mut closed = false;
        while let Some(character) = chars.next() {
            match character {
                '\\' => value.push(
                    chars
                        .next()
                        .ok_or_else(|| unsupported("ENUM/SET 类型转义不完整"))?,
                ),
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    value.push('\'');
                }
                '\'' => {
                    closed = true;
                    break;
                }
                _ => value.push(character),
            }
        }
        if !closed
            || value.len() > 255
            || value.contains('\\')
            || value.chars().any(char::is_control)
        {
            return Err(unsupported("ENUM/SET 值包含暂不支持的转义或超出长度上限"));
        }
        values.push(value);
        if values.len() > 256 {
            return Err(unsupported("ENUM/SET 值超过 256 项设计上限"));
        }
        while chars.peek().is_some_and(|value| value.is_whitespace()) {
            chars.next();
        }
        match chars.next() {
            Some(',') => {}
            None => break,
            _ => return Err(unsupported("ENUM/SET 类型定义无法解析")),
        }
    }
    if values.is_empty() {
        return Err(unsupported("ENUM/SET 类型至少需要一个值"));
    }
    Ok(values)
}

fn current_timestamp_precision(value: &str) -> Option<Option<u8>> {
    let normalized = value.trim().to_ascii_uppercase();
    if normalized == "CURRENT_TIMESTAMP" || normalized == "CURRENT_TIMESTAMP()" {
        return Some(None);
    }
    let digits = normalized
        .strip_prefix("CURRENT_TIMESTAMP(")?
        .strip_suffix(')')?;
    let precision = digits.parse::<u8>().ok()?;
    (precision <= 6).then_some(Some(precision))
}

fn referential_action(value: &str) -> AppResult<DatabaseForeignKeyAction> {
    match value.to_ascii_uppercase().as_str() {
        "RESTRICT" => Ok(DatabaseForeignKeyAction::Restrict),
        "CASCADE" => Ok(DatabaseForeignKeyAction::Cascade),
        "SET NULL" => Ok(DatabaseForeignKeyAction::SetNull),
        "NO ACTION" => Ok(DatabaseForeignKeyAction::NoAction),
        _ => Err(unsupported("当前外键引用动作无法在设计器中安全保留")),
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

fn column_type(column: &DatabaseTableColumnDesign) -> AppResult<String> {
    let data_type = column.data_type.to_ascii_lowercase();
    if !data_type_supported(&data_type) {
        return Err(invalid("dataType", "此 MySQL 字段类型暂不支持结构设计"));
    }
    let character_types = ["char", "varchar", "binary", "varbinary", "bit"];
    let decimal_types = ["decimal", "numeric"];
    let enum_types = ["enum", "set"];
    let temporal_types = ["datetime", "timestamp", "time"];
    let dimensions = if character_types.contains(&data_type.as_str()) {
        let length = column
            .length
            .ok_or_else(|| invalid("length", "此字段类型需要长度"))?;
        let maximum = match data_type.as_str() {
            "char" | "binary" => 255,
            "varchar" => 16_383,
            "varbinary" => 65_535,
            "bit" => 64,
            _ => 0,
        };
        if length == 0 || length > maximum {
            return Err(invalid("length", "字段长度超出 MySQL 支持范围"));
        }
        if column.scale.is_some() {
            return Err(invalid("scale", "此字段类型不支持小数位数"));
        }
        format!("({length})")
    } else if decimal_types.contains(&data_type.as_str()) {
        let precision = column
            .length
            .ok_or_else(|| invalid("length", "DECIMAL 需要精度"))?;
        let scale = column.scale.unwrap_or(0);
        if precision == 0 || precision > 65 || scale > 30 || scale > precision {
            return Err(invalid("length", "DECIMAL 精度或小数位超出 MySQL 支持范围"));
        }
        format!("({precision},{scale})")
    } else if enum_types.contains(&data_type.as_str()) {
        if column.length.is_some() || column.scale.is_some() {
            return Err(invalid("length", "ENUM/SET 类型不接受长度或小数精度"));
        }
        let maximum = if data_type == "set" { 64 } else { 256 };
        if column.enum_values.is_empty() || column.enum_values.len() > maximum {
            return Err(invalid("enumValues", "ENUM/SET 值数量超出 MySQL 支持范围"));
        }
        let mut unique = HashSet::new();
        for value in &column.enum_values {
            if value.len() > 255
                || value.contains('\\')
                || value.chars().any(char::is_control)
                || !unique.insert(value)
            {
                return Err(invalid(
                    "enumValues",
                    "ENUM/SET 值不能重复、含反斜线或控制字符，且最多 255 字节",
                ));
            }
        }
        format!(
            "({})",
            column
                .enum_values
                .iter()
                .map(|value| string_literal(value))
                .collect::<Vec<_>>()
                .join(",")
        )
    } else if temporal_types.contains(&data_type.as_str()) {
        if column.length.is_some() {
            return Err(invalid("length", "日期时间类型不支持长度"));
        }
        let scale = column.scale.unwrap_or(0);
        if scale > 6 {
            return Err(invalid("scale", "日期时间小数精度最多为 6"));
        }
        if column.scale.is_some() {
            format!("({scale})")
        } else {
            String::new()
        }
    } else {
        if column.length.is_some() || column.scale.is_some() {
            return Err(invalid("length", "此字段类型不接受长度或精度"));
        }
        if !column.enum_values.is_empty() {
            return Err(invalid("enumValues", "此字段类型不能带 ENUM/SET 值"));
        }
        String::new()
    };
    if !enum_types.contains(&data_type.as_str()) && !column.enum_values.is_empty() {
        return Err(invalid("enumValues", "此字段类型不能带 ENUM/SET 值"));
    }
    let integer_types = [
        "tinyint",
        "smallint",
        "mediumint",
        "int",
        "integer",
        "bigint",
    ];
    let unsigned_types = [
        "tinyint",
        "smallint",
        "mediumint",
        "int",
        "integer",
        "bigint",
        "decimal",
        "numeric",
        "float",
        "double",
    ];
    if column.unsigned && !unsigned_types.contains(&data_type.as_str()) {
        return Err(invalid("unsigned", "此字段类型不支持 UNSIGNED"));
    }
    if column.auto_increment && !integer_types.contains(&data_type.as_str()) {
        return Err(invalid("autoIncrement", "AUTO_INCREMENT 仅支持整数类型"));
    }
    Ok(format!(
        "{data_type}{dimensions}{}",
        if column.unsigned { " UNSIGNED" } else { "" }
    ))
}

fn default_sql(
    column: &DatabaseTableColumnDesign,
    existing: Option<&DatabaseTableColumnDesign>,
) -> AppResult<String> {
    match &column.default {
        DatabaseTableDefault::Preserve => {
            let old = existing.ok_or_else(|| invalid("default", "新字段不能保留旧默认值"))?;
            default_sql(old, None)
        }
        DatabaseTableDefault::None => Ok(String::new()),
        DatabaseTableDefault::Null => {
            if !column.nullable {
                return Err(invalid("default", "非空字段不能使用 NULL 默认值"));
            }
            Ok(" DEFAULT NULL".into())
        }
        DatabaseTableDefault::Literal { value } => {
            if value.len() > 1024 || value.chars().any(char::is_control) || value.contains('\\') {
                return Err(invalid(
                    "default",
                    "默认值最多 1024 字节，且不能含控制字符或反斜线",
                ));
            }
            if matches!(
                column.data_type.as_str(),
                "json"
                    | "tinytext"
                    | "text"
                    | "mediumtext"
                    | "longtext"
                    | "tinyblob"
                    | "blob"
                    | "mediumblob"
                    | "longblob"
            ) {
                return Err(unsupported("MySQL 当前版本不支持此字段类型的文字默认值"));
            }
            Ok(format!(" DEFAULT {}", string_literal(value)))
        }
        DatabaseTableDefault::CurrentTimestamp { precision } => {
            if !matches!(column.data_type.as_str(), "timestamp" | "datetime")
                || precision.is_some_and(|value| value > 6)
            {
                return Err(invalid(
                    "default",
                    "CURRENT_TIMESTAMP 仅支持 DATETIME/TIMESTAMP，精度最多为 6",
                ));
            }
            let precision = precision.map_or_else(String::new, |value| format!("({value})"));
            Ok(format!(" DEFAULT CURRENT_TIMESTAMP{precision}"))
        }
    }
}

fn column_sql(
    column: &DatabaseTableColumnDesign,
    existing: Option<&DatabaseTableColumnDesign>,
) -> AppResult<String> {
    validate_database_name(&column.name)?;
    if column.comment.len() > 1024
        || column.comment.chars().any(char::is_control)
        || column.comment.contains('\\')
    {
        return Err(invalid(
            "comment",
            "字段注释最多 1024 字节，且不能含控制字符或反斜线",
        ));
    }
    if column.auto_increment && column.nullable {
        return Err(invalid("autoIncrement", "AUTO_INCREMENT 字段必须为非空"));
    }
    let ty = column_type(column)?;
    let generated = if let Some(expression) = &column.generated_expression {
        let old = existing.ok_or_else(|| unsupported("新建生成字段暂不支持"))?;
        if !same_column(column, old)
            || old.generated_expression.as_deref() != Some(expression.as_str())
            || old.generated_stored != column.generated_stored
            || expression.len() > 4096
            || expression.chars().any(char::is_control)
        {
            return Err(unsupported("生成字段仅支持保留和复制，暂不支持编辑或重排"));
        }
        format!(
            " GENERATED ALWAYS AS ({expression}) {}",
            if column.generated_stored {
                "STORED"
            } else {
                "VIRTUAL"
            }
        )
    } else {
        String::new()
    };
    let default = if column.generated_expression.is_some() {
        String::new()
    } else {
        default_sql(column, existing)?
    };
    Ok(format!(
        "{} {ty}{generated} {}{default}{}{}",
        quote(&column.name),
        if column.nullable { "NULL" } else { "NOT NULL" },
        if column.auto_increment {
            " AUTO_INCREMENT"
        } else {
            ""
        },
        if column.comment.is_empty() {
            String::new()
        } else {
            format!(" COMMENT {}", string_literal(&column.comment))
        }
    ))
}

fn index_sql(index: &DatabaseTableIndexDesign) -> AppResult<String> {
    validate_database_name(&index.name)?;
    if index.name.eq_ignore_ascii_case("PRIMARY")
        || index.comment.len() > 1024
        || index.comment.chars().any(char::is_control)
        || index.comment.contains('\\')
    {
        return Err(invalid("index", "索引名称或注释无效"));
    }
    if index.columns.is_empty() || index.columns.len() > 16 {
        return Err(invalid("index.columns", "索引必须包含 1—16 个字段"));
    }
    let columns = index
        .columns
        .iter()
        .map(|column| {
            validate_database_name(&column.column)?;
            let prefix = match column.prefix_length {
                Some(length) if length > 0 && length <= 3072 => format!("({length})"),
                Some(_) => return Err(invalid("prefixLength", "索引前缀长度应为 1—3072")),
                None => String::new(),
            };
            Ok(format!("{}{prefix}", quote(&column.column)))
        })
        .collect::<AppResult<Vec<_>>>()?
        .join(", ");
    let (kind, method) = match index.kind {
        DatabaseTableIndexKind::Normal => ("INDEX", normalize_method(&index.method)?),
        DatabaseTableIndexKind::Unique => ("UNIQUE INDEX", normalize_method(&index.method)?),
        DatabaseTableIndexKind::FullText => {
            if !index.method.eq_ignore_ascii_case("BTREE") {
                return Err(invalid("method", "FULLTEXT 索引不接受访问方法"));
            }
            ("FULLTEXT INDEX", "".into())
        }
        DatabaseTableIndexKind::Spatial => {
            if !index.method.eq_ignore_ascii_case("RTREE") {
                return Err(invalid("method", "SPATIAL 索引使用 RTREE"));
            }
            ("SPATIAL INDEX", "".into())
        }
    };
    let method = if method.is_empty() {
        String::new()
    } else {
        format!(" USING {method}")
    };
    let comment = if index.comment.is_empty() {
        String::new()
    } else {
        format!(" COMMENT {}", string_literal(&index.comment))
    };
    Ok(format!(
        "{kind} {} ({columns}){method}{comment}",
        quote(&index.name)
    ))
}

fn normalize_method(method: &str) -> AppResult<String> {
    match method.to_ascii_uppercase().as_str() {
        "BTREE" => Ok("BTREE".into()),
        "HASH" => Ok("HASH".into()),
        _ => Err(invalid("method", "索引访问方法仅支持 BTREE 或 HASH")),
    }
}

fn foreign_key_sql(key: &DatabaseTableForeignKeyDesign) -> AppResult<String> {
    validate_database_name(&key.name)?;
    validate_database_name(&key.referenced_database)?;
    validate_database_name(&key.referenced_table)?;
    if key.columns.is_empty()
        || key.columns.len() > 16
        || key.columns.len() != key.referenced_columns.len()
    {
        return Err(invalid(
            "foreignKey.columns",
            "外键字段映射数量必须一致且为 1—16",
        ));
    }
    let local = key
        .columns
        .iter()
        .map(|column| {
            validate_database_name(column)?;
            Ok(quote(column))
        })
        .collect::<AppResult<Vec<_>>>()?
        .join(", ");
    let referenced = key
        .referenced_columns
        .iter()
        .map(|column| {
            validate_database_name(column)?;
            Ok(quote(column))
        })
        .collect::<AppResult<Vec<_>>>()?
        .join(", ");
    Ok(format!(
        "CONSTRAINT {} FOREIGN KEY ({local}) REFERENCES {} ({referenced}) ON DELETE {} ON UPDATE {}",
        quote(&key.name),
        qualified(&key.referenced_database, &key.referenced_table),
        action_sql(key.on_delete),
        action_sql(key.on_update)
    ))
}

fn validate_design(database: &str, design: &DatabaseTableDesign) -> AppResult<()> {
    validate_database_name(database)?;
    if design.engine.len() > 32
        || !design
            .engine
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(invalid("engine", "存储引擎名称无效"));
    }
    if design.character_set.is_empty()
        || design.character_set.len() > 64
        || !design
            .character_set
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || design.collation.is_empty()
        || design.collation.len() > 64
        || !design
            .collation
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(invalid("collation", "字符集或排序规则名称无效"));
    }
    if design.comment.len() > 2048
        || design.comment.chars().any(char::is_control)
        || design.comment.contains('\\')
    {
        return Err(invalid(
            "comment",
            "表注释最多 2048 字节，且不能含控制字符或反斜线",
        ));
    }
    if design.columns.is_empty() || design.columns.len() > MAX_TABLE_SCHEMA_COLUMNS {
        return Err(invalid("columns", "表必须包含 1—256 个字段"));
    }
    if design.indexes.len() > MAX_TABLE_SCHEMA_INDEXES
        || design.foreign_keys.len() > MAX_TABLE_SCHEMA_FOREIGN_KEYS
    {
        return Err(invalid("indexes", "索引或外键数量超过 64 项上限"));
    }
    let mut names = HashSet::new();
    let mut sources = HashSet::new();
    let mut primary = Vec::new();
    let mut auto_increment = 0;
    for column in &design.columns {
        validate_database_name(&column.name)?;
        if !names.insert(column.name.to_ascii_lowercase()) {
            return Err(invalid("columns", "字段名称不能重复"));
        }
        if let Some(source_name) = &column.source_name {
            validate_database_name(source_name)?;
            if !sources.insert(source_name.to_ascii_lowercase()) {
                return Err(invalid("columns", "来源字段不能重复"));
            }
        }
        let _ = column_type(column)?;
        if column.auto_increment {
            auto_increment += 1;
        }
        if let Some(order) = column.primary_key_order {
            primary.push((order, &column.name));
        }
    }
    if auto_increment > 1 {
        return Err(invalid(
            "autoIncrement",
            "一张表只能有一个 AUTO_INCREMENT 字段",
        ));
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
            "主键顺序必须从 1 开始连续且最多 16 个字段",
        ));
    }
    if auto_increment == 1 {
        let auto_column = design
            .columns
            .iter()
            .find(|column| column.auto_increment)
            .ok_or_else(|| invalid("autoIncrement", "自增字段定义无效"))?;
        let unique_first = design.indexes.iter().any(|index| {
            index.kind == DatabaseTableIndexKind::Unique
                && index.columns.first().is_some_and(|part| {
                    part.column.eq_ignore_ascii_case(&auto_column.name)
                        && part.prefix_length.is_none()
                })
        });
        if auto_column.primary_key_order.is_none() && !unique_first {
            return Err(invalid(
                "autoIncrement",
                "AUTO_INCREMENT 字段必须是主键或唯一索引的首列",
            ));
        }
    }
    let column_names: HashSet<_> = design
        .columns
        .iter()
        .map(|column| column.name.to_ascii_lowercase())
        .collect();
    let mut index_names = HashSet::new();
    for index in &design.indexes {
        if !index_names.insert(index.name.to_ascii_lowercase()) {
            return Err(invalid("indexes", "索引名称不能重复"));
        }
        let _ = index_sql(index)?;
        let mut seen = HashSet::new();
        for column in &index.columns {
            if !column_names.contains(&column.column.to_ascii_lowercase())
                || !seen.insert(column.column.to_ascii_lowercase())
            {
                return Err(invalid("indexes", "索引字段不存在或重复"));
            }
        }
    }
    let mut foreign_names = HashSet::new();
    for key in &design.foreign_keys {
        if !foreign_names.insert(key.name.to_ascii_lowercase())
            || key.referenced_database.eq_ignore_ascii_case("mysql")
            || key.referenced_database.eq_ignore_ascii_case("sys")
            || key
                .referenced_database
                .eq_ignore_ascii_case("information_schema")
            || key
                .referenced_database
                .eq_ignore_ascii_case("performance_schema")
        {
            return Err(invalid("foreignKeys", "外键名称重复或引用了系统数据库"));
        }
        let _ = foreign_key_sql(key)?;
        let mut seen = HashSet::new();
        for column in &key.columns {
            if !column_names.contains(&column.to_ascii_lowercase())
                || !seen.insert(column.to_ascii_lowercase())
            {
                return Err(invalid("foreignKeys", "外键字段不存在或重复"));
            }
        }
        if key.on_delete == DatabaseForeignKeyAction::SetNull
            && key.columns.iter().any(|name| {
                design
                    .columns
                    .iter()
                    .find(|column| column.name.eq_ignore_ascii_case(name))
                    .is_some_and(|column| !column.nullable)
            })
        {
            return Err(invalid(
                "foreignKeys",
                "ON DELETE SET NULL 要求引用字段可空",
            ));
        }
    }
    if !design.foreign_keys.is_empty() && !design.engine.eq_ignore_ascii_case("InnoDB") {
        return Err(invalid("foreignKeys", "MySQL 仅 InnoDB 支持外键"));
    }
    let encoded = serde_json::to_vec(design).map_err(|_| schema_error("表定义无法编码"))?;
    if encoded.len() > 512 * 1024 {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "表定义超过 512 KiB 上限",
        ));
    }
    Ok(())
}

fn create_sql(database: &str, table: &str, design: &DatabaseTableDesign) -> AppResult<String> {
    create_sql_with_source(database, table, design, None)
}

fn create_sql_with_source(
    database: &str,
    table: &str,
    design: &DatabaseTableDesign,
    source: Option<&DatabaseTableDesign>,
) -> AppResult<String> {
    validate_database_name(table)?;
    validate_design(database, design)?;
    let mut parts = Vec::with_capacity(
        design.columns.len() + design.indexes.len() + design.foreign_keys.len() + 1,
    );
    for column in &design.columns {
        let existing = source.and_then(|source| {
            column.source_name.as_deref().and_then(|name| {
                source
                    .columns
                    .iter()
                    .find(|source_column| source_column.name.eq_ignore_ascii_case(name))
            })
        });
        parts.push(column_sql(column, existing)?);
    }
    let mut primary: Vec<_> = design
        .columns
        .iter()
        .filter_map(|column| column.primary_key_order.map(|order| (order, &column.name)))
        .collect();
    primary.sort_by_key(|(order, _)| *order);
    if !primary.is_empty() {
        parts.push(format!(
            "PRIMARY KEY ({})",
            primary
                .into_iter()
                .map(|(_, name)| quote(name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for index in &design.indexes {
        parts.push(index_sql(index)?);
    }
    for key in &design.foreign_keys {
        parts.push(foreign_key_sql(key)?);
    }
    let comment = if design.comment.is_empty() {
        String::new()
    } else {
        format!(" COMMENT={}", string_literal(&design.comment))
    };
    Ok(format!(
        "CREATE TABLE {} (\n  {}\n) ENGINE={} DEFAULT CHARACTER SET={} COLLATE={}{}",
        qualified(database, table),
        parts.join(",\n  "),
        design.engine,
        design.character_set,
        design.collation,
        comment
    ))
}

fn primary_columns(design: &DatabaseTableDesign) -> Vec<String> {
    let mut primary: Vec<_> = design
        .columns
        .iter()
        .filter_map(|column| {
            column
                .primary_key_order
                .map(|order| (order, column.name.clone()))
        })
        .collect();
    primary.sort_by_key(|(order, _)| *order);
    primary.into_iter().map(|(_, name)| name).collect()
}

fn renamed_column(name: &str, desired: &DatabaseTableDesign) -> String {
    desired
        .columns
        .iter()
        .find(|column| {
            column
                .source_name
                .as_deref()
                .is_some_and(|source| source.eq_ignore_ascii_case(name))
        })
        .map_or_else(|| name.to_owned(), |column| column.name.clone())
}

fn renamed_index(
    index: &DatabaseTableIndexDesign,
    desired: &DatabaseTableDesign,
) -> DatabaseTableIndexDesign {
    let mut index = index.clone();
    for column in &mut index.columns {
        column.column = renamed_column(&column.column, desired);
    }
    index
}

fn renamed_foreign_key(
    key: &DatabaseTableForeignKeyDesign,
    database: &str,
    table: &str,
    desired: &DatabaseTableDesign,
) -> DatabaseTableForeignKeyDesign {
    let mut key = key.clone();
    for column in &mut key.columns {
        *column = renamed_column(column, desired);
    }
    if key.referenced_database.eq_ignore_ascii_case(database)
        && key.referenced_table.eq_ignore_ascii_case(table)
    {
        for column in &mut key.referenced_columns {
            *column = renamed_column(column, desired);
        }
    }
    key
}

fn create_copy_sql(
    database: &str,
    table: &str,
    design: &DatabaseTableDesign,
    source: &DatabaseTableDesign,
) -> AppResult<String> {
    create_sql_with_source(database, table, design, Some(source))
}

#[derive(Clone)]
struct LoadedSchema {
    value: DatabaseTableSchema,
}

async fn read_schema(
    pool: &MySqlPool,
    database: &str,
    table: &str,
) -> AppResult<Option<LoadedSchema>> {
    validate_database_name(database)?;
    validate_database_name(table)?;
    let row = sqlx::query("SELECT ENGINE,TABLE_COLLATION,LEFT(TABLE_COMMENT,2048) TABLE_COMMENT,CAST(CHAR_LENGTH(TABLE_COMMENT) AS UNSIGNED) TABLE_COMMENT_LENGTH FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? AND TABLE_TYPE='BASE TABLE' LIMIT 1")
        .bind(database).bind(table).fetch_optional(pool).await.map_err(driver_error)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let engine: Option<String> = row.try_get("ENGINE").map_err(driver_error)?;
    let collation: Option<String> = row.try_get("TABLE_COLLATION").map_err(driver_error)?;
    let comment: String = row.try_get("TABLE_COMMENT").map_err(driver_error)?;
    let comment_length: u64 = row.try_get("TABLE_COMMENT_LENGTH").map_err(driver_error)?;
    if comment_length > 2048 {
        return Err(unsupported("表注释超过 2048 字节设计预算"));
    }
    let engine = engine.ok_or_else(|| unsupported("未指定存储引擎的表只支持只读浏览"))?;
    let collation = collation.ok_or_else(|| unsupported("无法读取表排序规则"))?;
    let character_set: String = sqlx::query_scalar("SELECT CHARACTER_SET_NAME FROM information_schema.COLLATIONS WHERE BINARY COLLATION_NAME=BINARY ? LIMIT 1")
        .bind(&collation).fetch_optional(pool).await.map_err(driver_error)?
        .ok_or_else(|| unsupported("无法读取表字符集"))?;
    let column_rows = sqlx::query("SELECT COLUMN_NAME,LOWER(DATA_TYPE) DATA_TYPE,COLUMN_TYPE,CAST(CHARACTER_MAXIMUM_LENGTH AS UNSIGNED) CHAR_LENGTH,CAST(NUMERIC_PRECISION AS UNSIGNED) NUMERIC_PRECISION,CAST(NUMERIC_SCALE AS UNSIGNED) NUMERIC_SCALE,IS_NULLABLE,EXTRA,GENERATION_EXPRESSION,COLUMN_DEFAULT,LEFT(COLUMN_COMMENT,1024) COLUMN_COMMENT,CAST(CHAR_LENGTH(COLUMN_COMMENT) AS UNSIGNED) COLUMN_COMMENT_LENGTH FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY ORDINAL_POSITION LIMIT 257")
        .bind(database).bind(table).fetch_all(pool).await.map_err(driver_error)?;
    if column_rows.is_empty() || column_rows.len() > MAX_TABLE_SCHEMA_COLUMNS {
        return Err(unsupported("表必须包含 1—256 个可设计字段"));
    }
    let index_rows = sqlx::query("SELECT INDEX_NAME,COLUMN_NAME,CAST(SUB_PART AS UNSIGNED) SUB_PART,CAST(SEQ_IN_INDEX AS UNSIGNED) SEQ_IN_INDEX,NON_UNIQUE,INDEX_TYPE,INDEX_COMMENT FROM information_schema.STATISTICS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY INDEX_NAME,SEQ_IN_INDEX LIMIT 1025")
        .bind(database).bind(table).fetch_all(pool).await.map_err(driver_error)?;
    if index_rows.len() > 1024 {
        return Err(unsupported("表索引超过 1024 个字段片段"));
    }
    let mut primary_order = HashMap::new();
    let mut grouped_indexes: BTreeMap<String, Vec<TableIndexMetadata>> = BTreeMap::new();
    for row in index_rows {
        let name: String = row.try_get("INDEX_NAME").map_err(driver_error)?;
        let name_lower = name.to_ascii_lowercase();
        let column: Option<String> = row.try_get("COLUMN_NAME").map_err(driver_error)?;
        let column = column.ok_or_else(|| unsupported("表达式索引当前无法通过表设计器修改"))?;
        validate_database_name(&column)?;
        let prefix: Option<u64> = row.try_get("SUB_PART").map_err(driver_error)?;
        let ordinal: u64 = row.try_get("SEQ_IN_INDEX").map_err(driver_error)?;
        let non_unique: i64 = row.try_get("NON_UNIQUE").map_err(driver_error)?;
        let method: String = row.try_get("INDEX_TYPE").map_err(driver_error)?;
        let comment: String = row.try_get("INDEX_COMMENT").map_err(driver_error)?;
        let prefix_length = prefix.map(|value| value.min(u64::from(u32::MAX)) as u32);
        let index_column = DatabaseTableIndexColumn {
            column: column.clone(),
            prefix_length,
        };
        if name_lower == "primary" {
            if prefix_length.is_some() {
                return Err(unsupported("主键前缀索引无法设计"));
            }
            primary_order.insert(column, ordinal.min(u64::from(u32::MAX)) as u32);
        } else {
            grouped_indexes.entry(name).or_default().push((
                ordinal,
                index_column,
                non_unique == 0,
                method,
                comment,
            ));
        }
    }
    let mut columns = Vec::with_capacity(column_rows.len());
    for row in column_rows {
        let name: String = row.try_get("COLUMN_NAME").map_err(driver_error)?;
        let data_type: String = row.try_get("DATA_TYPE").map_err(driver_error)?;
        let column_type: String = row.try_get("COLUMN_TYPE").map_err(driver_error)?;
        let extra: String = row.try_get("EXTRA").map_err(driver_error)?;
        let generated: String = row.try_get("GENERATION_EXPRESSION").map_err(driver_error)?;
        if extra.to_ascii_lowercase().contains("on update") {
            return Err(unsupported("自动更新时间字段当前只支持只读浏览"));
        }
        if generated.len() > 4096 || generated.chars().any(char::is_control) {
            return Err(unsupported("生成字段表达式超过 4 KiB 预算或包含控制字符"));
        }
        if !data_type_supported(&data_type) {
            return Err(unsupported("表含有暂不支持结构设计的字段类型"));
        }
        let nullable: String = row.try_get("IS_NULLABLE").map_err(driver_error)?;
        let column_default: Option<String> = row.try_get("COLUMN_DEFAULT").map_err(driver_error)?;
        if extra.to_ascii_lowercase().contains("default_generated")
            && column_default
                .as_deref()
                .and_then(current_timestamp_precision)
                .is_none()
        {
            return Err(unsupported("函数表达式默认值当前只支持只读浏览"));
        }
        if column_default
            .as_deref()
            .is_some_and(|value| value.contains('\\'))
        {
            return Err(unsupported("含反斜线默认值的字段当前只支持只读浏览"));
        }
        let default = match column_default.as_deref() {
            Some(value) if current_timestamp_precision(value).is_some() => {
                DatabaseTableDefault::CurrentTimestamp {
                    precision: current_timestamp_precision(value).flatten(),
                }
            }
            Some(value) => DatabaseTableDefault::Literal {
                value: value.into(),
            },
            None if nullable == "YES" => DatabaseTableDefault::Null,
            None => DatabaseTableDefault::None,
        };
        let enum_values = if matches!(data_type.as_str(), "enum" | "set") {
            parse_enum_values(&column_type, &data_type)?
        } else {
            Vec::new()
        };
        let length_value = row
            .try_get::<Option<u64>, _>("CHAR_LENGTH")
            .map_err(driver_error)?;
        let precision = row
            .try_get::<Option<u64>, _>("NUMERIC_PRECISION")
            .map_err(driver_error)?;
        let scale = row
            .try_get::<Option<u64>, _>("NUMERIC_SCALE")
            .map_err(driver_error)?;
        let sized = matches!(
            data_type.as_str(),
            "char" | "varchar" | "binary" | "varbinary" | "bit"
        );
        let decimal = matches!(data_type.as_str(), "decimal" | "numeric");
        let temporal = matches!(data_type.as_str(), "datetime" | "timestamp" | "time");
        let length = if sized {
            length_value
        } else if decimal {
            precision
        } else {
            None
        }
        .map(|value| value.min(u64::from(u32::MAX)) as u32);
        let scale = if decimal || temporal { scale } else { None }
            .map(|value| value.min(u64::from(u32::MAX)) as u32);
        let comment: String = row.try_get("COLUMN_COMMENT").map_err(driver_error)?;
        let comment_length: u64 = row.try_get("COLUMN_COMMENT_LENGTH").map_err(driver_error)?;
        if comment_length > 1024 {
            return Err(unsupported("字段注释超过 1024 字节设计预算"));
        }
        columns.push(DatabaseTableColumnDesign {
            source_name: Some(name.clone()),
            name: name.clone(),
            data_type,
            enum_values,
            length,
            scale,
            unsigned: column_type.to_ascii_lowercase().contains("unsigned"),
            nullable: nullable == "YES",
            auto_increment: extra.to_ascii_lowercase().contains("auto_increment"),
            primary_key_order: primary_order.get(&name).copied(),
            default,
            comment,
            generated_expression: (!generated.is_empty()).then_some(generated),
            generated_stored: extra.to_ascii_lowercase().contains("stored generated"),
        });
    }
    let mut indexes = Vec::new();
    for (name, mut parts) in grouped_indexes {
        parts.sort_by_key(|part| part.0);
        let (_, _, unique, method, comment) = parts
            .first()
            .cloned()
            .ok_or_else(|| unsupported("空索引无法读取"))?;
        if parts
            .iter()
            .any(|part| part.2 != unique || part.3 != method || part.4 != comment)
        {
            return Err(unsupported("索引定义不一致，不能安全设计"));
        }
        let kind = match method.to_ascii_uppercase().as_str() {
            "FULLTEXT" => DatabaseTableIndexKind::FullText,
            "SPATIAL" | "RTREE" => DatabaseTableIndexKind::Spatial,
            _ if unique => DatabaseTableIndexKind::Unique,
            _ => DatabaseTableIndexKind::Normal,
        };
        let normalized_method = match method.to_ascii_uppercase().as_str() {
            "HASH" => "HASH",
            "RTREE" | "SPATIAL" => "RTREE",
            _ => "BTREE",
        };
        indexes.push(DatabaseTableIndexDesign {
            name,
            kind,
            method: normalized_method.into(),
            columns: parts.into_iter().map(|part| part.1).collect(),
            comment,
        });
    }
    let foreign_rows = sqlx::query("SELECT k.CONSTRAINT_NAME,k.COLUMN_NAME,CAST(k.ORDINAL_POSITION AS UNSIGNED) ORDINAL_POSITION,k.REFERENCED_TABLE_SCHEMA,k.REFERENCED_TABLE_NAME,k.REFERENCED_COLUMN_NAME,r.DELETE_RULE,r.UPDATE_RULE FROM information_schema.KEY_COLUMN_USAGE k JOIN information_schema.REFERENTIAL_CONSTRAINTS r ON BINARY r.CONSTRAINT_SCHEMA=BINARY k.CONSTRAINT_SCHEMA AND BINARY r.TABLE_NAME=BINARY k.TABLE_NAME AND BINARY r.CONSTRAINT_NAME=BINARY k.CONSTRAINT_NAME WHERE BINARY k.CONSTRAINT_SCHEMA=BINARY ? AND BINARY k.TABLE_NAME=BINARY ? AND k.REFERENCED_TABLE_NAME IS NOT NULL ORDER BY k.CONSTRAINT_NAME,k.ORDINAL_POSITION LIMIT 1025")
        .bind(database).bind(table).fetch_all(pool).await.map_err(driver_error)?;
    if foreign_rows.len() > 1024 {
        return Err(unsupported("外键字段映射超过 1024 项"));
    }
    let mut grouped_foreign: BTreeMap<String, Vec<ForeignKeyMetadata>> = BTreeMap::new();
    for row in foreign_rows {
        let name: String = row.try_get("CONSTRAINT_NAME").map_err(driver_error)?;
        let local: String = row.try_get("COLUMN_NAME").map_err(driver_error)?;
        let ordinal: u64 = row.try_get("ORDINAL_POSITION").map_err(driver_error)?;
        let referenced_database: String = row
            .try_get("REFERENCED_TABLE_SCHEMA")
            .map_err(driver_error)?;
        let referenced_table: String =
            row.try_get("REFERENCED_TABLE_NAME").map_err(driver_error)?;
        let referenced_column: String = row
            .try_get("REFERENCED_COLUMN_NAME")
            .map_err(driver_error)?;
        let delete: String = row.try_get("DELETE_RULE").map_err(driver_error)?;
        let update: String = row.try_get("UPDATE_RULE").map_err(driver_error)?;
        grouped_foreign.entry(name).or_default().push((
            ordinal,
            local,
            referenced_database,
            referenced_table,
            referenced_column,
            format!("{delete}\0{update}"),
        ));
    }
    let mut foreign_keys = Vec::new();
    for (name, mut parts) in grouped_foreign {
        parts.sort_by_key(|part| part.0);
        let first = parts
            .first()
            .cloned()
            .ok_or_else(|| unsupported("空外键无法读取"))?;
        if parts
            .iter()
            .any(|part| part.2 != first.2 || part.3 != first.3 || part.5 != first.5)
        {
            return Err(unsupported("复合外键映射不一致，不能安全设计"));
        }
        let (delete, update) = first
            .5
            .split_once('\0')
            .ok_or_else(|| unsupported("外键动作无法读取"))?;
        foreign_keys.push(DatabaseTableForeignKeyDesign {
            name,
            columns: parts.iter().map(|part| part.1.clone()).collect(),
            referenced_database: first.2,
            referenced_schema: None,
            referenced_table: first.3,
            referenced_columns: parts.into_iter().map(|part| part.4).collect(),
            on_delete: referential_action(delete)?,
            on_update: referential_action(update)?,
        });
    }
    let design = DatabaseTableDesign {
        engine,
        character_set,
        collation,
        comment,
        columns,
        indexes,
        foreign_keys,
    };
    let bytes = serde_json::to_vec(&design).map_err(|_| schema_error("表结构无法编码"))?;
    if bytes.len() > 512 * 1024 {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "表定义超过 512 KiB 上限",
        ));
    }
    let schema_hash = format!("{:x}", Sha256::digest(bytes));
    Ok(Some(LoadedSchema {
        value: DatabaseTableSchema {
            database: database.into(),
            schema: None,
            table: table.into(),
            schema_hash,
            design,
        },
    }))
}

async fn table_exists(pool: &MySqlPool, database: &str, table: &str) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? LIMIT 1",
    )
    .bind(database)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(driver_error)?
    .is_some())
}

async fn validate_catalog_options(pool: &MySqlPool, design: &DatabaseTableDesign) -> AppResult<()> {
    let supported: Option<String> = sqlx::query_scalar(
        "SELECT SUPPORT FROM information_schema.ENGINES WHERE BINARY ENGINE=BINARY ? LIMIT 1",
    )
    .bind(&design.engine)
    .fetch_optional(pool)
    .await
    .map_err(driver_error)?;
    if !matches!(supported.as_deref(), Some("YES" | "DEFAULT")) {
        return Err(invalid("engine", "当前 MySQL 实例不支持所选存储引擎"));
    }
    let character_set: Option<String> = sqlx::query_scalar(
        "SELECT CHARACTER_SET_NAME FROM information_schema.COLLATIONS WHERE BINARY COLLATION_NAME=BINARY ? LIMIT 1",
    )
    .bind(&design.collation)
    .fetch_optional(pool)
    .await
    .map_err(driver_error)?;
    if character_set.as_deref() != Some(design.character_set.as_str()) {
        return Err(invalid("collation", "排序规则不存在或不属于所选字符集"));
    }
    Ok(())
}

fn object_target(operation: &DatabaseTableOperation) -> (&str, &str) {
    match operation {
        DatabaseTableOperation::Create {
            database, table, ..
        }
        | DatabaseTableOperation::Alter {
            database, table, ..
        }
        | DatabaseTableOperation::Drop {
            database, table, ..
        }
        | DatabaseTableOperation::Rename {
            database, table, ..
        } => (database, table),
        DatabaseTableOperation::Copy {
            database,
            source_table,
            ..
        } => (database, source_table),
    }
}

#[derive(Serialize)]
struct Snapshot {
    source_schema_hash: Option<String>,
    target_exists: bool,
}

fn token(operation: &DatabaseTableOperation, snapshot: &Snapshot) -> AppResult<String> {
    let payload = serde_json::to_vec(&(operation, snapshot))
        .map_err(|_| schema_error("表操作预览无法编码"))?;
    Ok(format!("{:x}", Sha256::digest(payload)))
}

fn same_column(left: &DatabaseTableColumnDesign, right: &DatabaseTableColumnDesign) -> bool {
    left.name == right.name
        && left.data_type.eq_ignore_ascii_case(&right.data_type)
        && left.enum_values == right.enum_values
        && left.length == right.length
        && left.scale == right.scale
        && left.unsigned == right.unsigned
        && left.nullable == right.nullable
        && left.auto_increment == right.auto_increment
        && left.primary_key_order == right.primary_key_order
        && left.default == right.default
        && left.comment == right.comment
        && left.generated_expression == right.generated_expression
        && left.generated_stored == right.generated_stored
}

fn position_sql(columns: &[String], index: usize) -> String {
    if index == 0 {
        " FIRST".into()
    } else {
        format!(" AFTER {}", quote(&columns[index - 1]))
    }
}

fn alter_sql(
    database: &str,
    table: &str,
    current: &DatabaseTableDesign,
    desired: &DatabaseTableDesign,
) -> AppResult<String> {
    validate_design(database, desired)?;
    let current_columns: HashMap<_, _> = current
        .columns
        .iter()
        .map(|column| (column.name.to_ascii_lowercase(), column))
        .collect();
    let desired_sources: HashSet<_> = desired
        .columns
        .iter()
        .filter_map(|column| column.source_name.as_ref())
        .map(|name| name.to_ascii_lowercase())
        .collect();
    for column in &desired.columns {
        if let Some(source) = &column.source_name
            && !current_columns.contains_key(&source.to_ascii_lowercase())
        {
            return Err(AppErrorDto::new(
                "database.schema_changed",
                "设计中包含已不存在的来源字段，请重新读取表结构",
            ));
        }
    }
    let mut clauses = Vec::new();
    let current_foreign: HashMap<_, _> = current
        .foreign_keys
        .iter()
        .map(|key| {
            (
                key.name.to_ascii_lowercase(),
                renamed_foreign_key(key, database, table, desired),
            )
        })
        .collect();
    let desired_foreign: HashMap<_, _> = desired
        .foreign_keys
        .iter()
        .map(|key| (key.name.to_ascii_lowercase(), key.clone()))
        .collect();
    for (name, old) in &current_foreign {
        if desired_foreign.get(name).is_none_or(|new| new != old) {
            clauses.push(format!("DROP FOREIGN KEY {}", quote(&old.name)));
        }
    }
    let current_indexes: HashMap<_, _> = current
        .indexes
        .iter()
        .map(|index| {
            (
                index.name.to_ascii_lowercase(),
                renamed_index(index, desired),
            )
        })
        .collect();
    let desired_indexes: HashMap<_, _> = desired
        .indexes
        .iter()
        .map(|index| (index.name.to_ascii_lowercase(), index.clone()))
        .collect();
    for (name, old) in &current_indexes {
        if desired_indexes.get(name).is_none_or(|new| new != old) {
            clauses.push(format!("DROP INDEX {}", quote(&old.name)));
        }
    }
    let current_primary: Vec<_> = primary_columns(current)
        .iter()
        .map(|name| renamed_column(name, desired))
        .collect();
    let desired_primary = primary_columns(desired);
    if current_primary != desired_primary && !current_primary.is_empty() {
        clauses.push("DROP PRIMARY KEY".into());
    }

    let mut working: Vec<_> = current
        .columns
        .iter()
        .filter(|column| desired_sources.contains(&column.name.to_ascii_lowercase()))
        .map(|column| column.name.clone())
        .collect();
    for old in &current.columns {
        if !desired_sources.contains(&old.name.to_ascii_lowercase()) {
            clauses.push(format!("DROP COLUMN {}", quote(&old.name)));
        }
    }
    for (index, desired_column) in desired.columns.iter().enumerate() {
        let placement = position_sql(&working, index.min(working.len()));
        if let Some(source_name) = &desired_column.source_name {
            let old = current_columns
                .get(&source_name.to_ascii_lowercase())
                .copied()
                .ok_or_else(|| schema_error("来源字段无法对应到当前结构"))?;
            let old_position = working
                .iter()
                .position(|name| name.eq_ignore_ascii_case(source_name));
            let column_changed = !same_column(desired_column, old);
            let moved = old_position != Some(index);
            if column_changed || moved {
                let rendered = column_sql(desired_column, Some(old))?;
                let action = if desired_column.name.eq_ignore_ascii_case(source_name) {
                    format!("MODIFY COLUMN {rendered}")
                } else {
                    format!("CHANGE COLUMN {} {rendered}", quote(source_name))
                };
                clauses.push(format!("{action}{placement}"));
                if let Some(position) = old_position {
                    working.remove(position);
                }
                let next = index.min(working.len());
                working.insert(next, desired_column.name.clone());
            }
        } else {
            let rendered = column_sql(desired_column, None)?;
            clauses.push(format!("ADD COLUMN {rendered}{placement}"));
            let next = index.min(working.len());
            working.insert(next, desired_column.name.clone());
        }
    }
    if current_primary != desired_primary && !desired_primary.is_empty() {
        clauses.push(format!(
            "ADD PRIMARY KEY ({})",
            desired_primary
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for index in &desired.indexes {
        let key = index.name.to_ascii_lowercase();
        if current_indexes.get(&key).is_none_or(|old| old != index) {
            clauses.push(format!("ADD {}", index_sql(index)?));
        }
    }
    for key in &desired.foreign_keys {
        let name = key.name.to_ascii_lowercase();
        if current_foreign.get(&name).is_none_or(|old| old != key) {
            clauses.push(format!("ADD {}", foreign_key_sql(key)?));
        }
    }
    if !current.engine.eq_ignore_ascii_case(&desired.engine) {
        clauses.push(format!("ENGINE={}", desired.engine));
    }
    if !current
        .character_set
        .eq_ignore_ascii_case(&desired.character_set)
    {
        clauses.push(format!("DEFAULT CHARACTER SET={}", desired.character_set));
    }
    if !current.collation.eq_ignore_ascii_case(&desired.collation) {
        clauses.push(format!("COLLATE={}", desired.collation));
    }
    if current.comment != desired.comment {
        clauses.push(format!("COMMENT={}", string_literal(&desired.comment)));
    }
    if clauses.is_empty() {
        return Err(AppErrorDto::new(
            "database.no_changes",
            "表结构没有需要应用的更改",
        ));
    }
    Ok(format!(
        "ALTER TABLE {} {}",
        qualified(database, table),
        clauses.join(",\n  ")
    ))
}

fn rebase_design(
    mut design: DatabaseTableDesign,
    database: &str,
    table: &str,
) -> DatabaseTableDesign {
    for column in &mut design.columns {
        column.source_name = Some(column.name.clone());
    }
    let digest = Sha256::digest(format!("{database}\0{table}").as_bytes());
    let key_prefix = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    for (index, key) in design.foreign_keys.iter_mut().enumerate() {
        key.name = format!("fk_copy_{key_prefix}_{index}");
    }
    design
}

struct PreparedOperation {
    preview: DatabaseTableOperationPreview,
    statements: Vec<String>,
}

async fn prepare_operation(
    pool: &MySqlPool,
    _service: &ManagedDatabaseService,
    _connection_id: &str,
    operation: &DatabaseTableOperation,
    _require_idle: bool,
) -> AppResult<PreparedOperation> {
    let (database, table) = object_target(operation);
    validate_database_name(database)?;
    validate_database_name(table)?;
    let mut source_hash = None;
    let mut target_exists = false;
    let mut statements = Vec::new();
    let impact: String;
    let mut display_table = table.to_owned();
    let copy_data = match operation {
        DatabaseTableOperation::Create { table, design, .. } => {
            validate_design(database, design)?;
            validate_catalog_options(pool, design).await?;
            if table_exists(pool, database, table).await? {
                return Err(AppErrorDto::new("database.conflict", "同名表或视图已存在"));
            }
            statements.push(create_sql(database, table, design)?);
            impact = format!(
                "新建表，{} 个字段、{} 个索引、{} 个外键。",
                design.columns.len(),
                design.indexes.len(),
                design.foreign_keys.len()
            );
            false
        }
        DatabaseTableOperation::Alter {
            table,
            expected_schema_hash,
            design,
            ..
        } => {
            if !hash_valid(expected_schema_hash) {
                return Err(invalid("expectedSchemaHash", "表结构版本无效"));
            }
            let current = read_schema(pool, database, table)
                .await?
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在或不可见"))?;
            if current.value.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并确认",
                ));
            }
            validate_catalog_options(pool, design).await?;
            statements.push(alter_sql(database, table, &current.value.design, design)?);
            source_hash = Some(current.value.schema_hash);
            impact = format!(
                "修改表结构，当前 {} 个字段，设计后 {} 个字段。",
                current.value.design.columns.len(),
                design.columns.len()
            );
            false
        }
        DatabaseTableOperation::Drop {
            table,
            expected_schema_hash,
            ..
        } => {
            if !hash_valid(expected_schema_hash) {
                return Err(invalid("expectedSchemaHash", "表结构版本无效"));
            }
            let current = read_schema(pool, database, table)
                .await?
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在或不可见"))?;
            if current.value.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并确认",
                ));
            }
            source_hash = Some(current.value.schema_hash);
            statements.push(format!("DROP TABLE {}", qualified(database, table)));
            impact = format!(
                "永久删除表及其数据，共 {} 个字段、{} 个索引和 {} 个外键。",
                current.value.design.columns.len(),
                current.value.design.indexes.len(),
                current.value.design.foreign_keys.len()
            );
            false
        }
        DatabaseTableOperation::Rename {
            table,
            new_table,
            expected_schema_hash,
            ..
        } => {
            validate_database_name(new_table)?;
            if table.eq_ignore_ascii_case(new_table) {
                return Err(invalid("newTable", "新表名必须与原名称不同"));
            }
            if !hash_valid(expected_schema_hash) {
                return Err(invalid("expectedSchemaHash", "表结构版本无效"));
            }
            let current = read_schema(pool, database, table)
                .await?
                .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在或不可见"))?;
            if current.value.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "表结构已变化，请重新读取并确认",
                ));
            }
            target_exists = table_exists(pool, database, new_table).await?;
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "目标名称已被表或视图占用",
                ));
            }
            source_hash = Some(current.value.schema_hash);
            display_table = new_table.clone();
            statements.push(format!(
                "RENAME TABLE {} TO {}",
                qualified(database, table),
                qualified(database, new_table)
            ));
            impact = format!(
                "仅重命名表，不修改行数据。源表含 {} 个字段。",
                current.value.design.columns.len()
            );
            false
        }
        DatabaseTableOperation::Copy {
            source_table,
            target_table,
            expected_schema_hash,
            copy_data,
            ..
        } => {
            validate_database_name(target_table)?;
            if source_table.eq_ignore_ascii_case(target_table) {
                return Err(invalid("targetTable", "目标表名必须与源表不同"));
            }
            if !hash_valid(expected_schema_hash) {
                return Err(invalid("expectedSchemaHash", "表结构版本无效"));
            }
            let current = read_schema(pool, database, source_table)
                .await?
                .ok_or_else(|| AppErrorDto::new("database.not_found", "源表不存在或不可见"))?;
            if current.value.schema_hash != *expected_schema_hash {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "源表结构已变化，请重新读取并确认",
                ));
            }
            target_exists = table_exists(pool, database, target_table).await?;
            if target_exists {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "目标名称已被表或视图占用",
                ));
            }
            source_hash = Some(current.value.schema_hash);
            display_table = target_table.clone();
            let design = rebase_design(current.value.design.clone(), database, target_table);
            statements.push(create_copy_sql(
                database,
                target_table,
                &design,
                &current.value.design,
            )?);
            if *copy_data {
                let columns: Vec<_> = design
                    .columns
                    .iter()
                    .filter(|column| column.generated_expression.is_none())
                    .map(|column| quote(&column.name))
                    .collect();
                if columns.is_empty() {
                    return Err(unsupported("没有可复制的非生成字段"));
                }
                statements.push(format!(
                    "INSERT INTO {} ({}) SELECT {} FROM {}",
                    qualified(database, target_table),
                    columns.join(", "),
                    columns.join(", "),
                    qualified(database, source_table)
                ));
            }
            impact = if *copy_data {
                format!(
                    "复制表结构及数据；结构含 {} 个字段，行数以复制结果为准。",
                    design.columns.len()
                )
            } else {
                format!("仅复制表结构，含 {} 个字段。", design.columns.len())
            };
            *copy_data
        }
    };

    if let DatabaseTableOperation::Alter { design, .. }
    | DatabaseTableOperation::Create { design, .. } = operation
    {
        let encoded = serde_json::to_vec(design).map_err(|_| schema_error("表操作无法编码"))?;
        if encoded.len() > 512 * 1024 {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "表定义超过 512 KiB 上限",
            ));
        }
    }
    let snapshot = Snapshot {
        source_schema_hash: source_hash,
        target_exists,
    };
    let confirmation_token = token(operation, &snapshot)?;
    Ok(PreparedOperation {
        preview: DatabaseTableOperationPreview {
            confirmation_token,
            database: database.into(),
            table: display_table,
            sql: statements.clone(),
            impact,
            copy_data,
        },
        statements,
    })
}

impl ManagedDatabaseService {
    pub async fn load_table_schema(
        &self,
        owner: &str,
        request: LoadDatabaseTableSchemaRequest,
    ) -> AppResult<DatabaseTableSchema> {
        self.accepting()?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine == DatabaseEngine::Sqlite {
            return self.load_table_schema_sqlite(owner, request).await;
        }
        if config.engine == DatabaseEngine::PostgreSql {
            let schema = request
                .schema
                .as_deref()
                .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
            let connection = self.connected_postgres(owner, &request.connection_id)?;
            let _slot = self.0.read_slots.try_acquire().map_err(|_| busy())?;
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
            return tokio::time::timeout(
                Duration::from_secs(10),
                super::postgres_schema::connect(
                    &connection,
                    &request.database,
                    schema,
                    &request.table,
                    Duration::from_secs(u64::from(config.connect_timeout_seconds)),
                ),
            )
            .await
            .unwrap_or_else(|_| {
                Err(AppErrorDto::new("database.timeout", "读取 PostgreSQL 表结构超时").retryable())
            });
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 表请求不能包含 Schema"));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        read_schema(&connection.pool, &request.database, &request.table)
            .await?
            .map(|schema| schema.value)
            .ok_or_else(|| AppErrorDto::new("database.not_found", "目标表不存在或不可见"))
    }

    pub async fn preview_table_operation(
        &self,
        owner: &str,
        request: DatabaseTableOperationRequest,
    ) -> AppResult<DatabaseTableOperationPreview> {
        self.accepting()?;
        let (database, _) = object_target(&request.operation);
        validate_database_name(database)?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine == DatabaseEngine::Sqlite {
            return self.preview_table_operation_sqlite(owner, request).await;
        }
        if config.engine == DatabaseEngine::PostgreSql {
            let schema = request
                .schema
                .as_deref()
                .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
            let connection = self.connected_postgres(owner, &request.connection_id)?;
            let _slot = self.0.read_slots.try_acquire().map_err(|_| busy())?;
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
            return tokio::time::timeout(
                Duration::from_secs(10),
                super::postgres_schema::preview_database(
                    &connection,
                    database,
                    schema,
                    &request.operation,
                    Duration::from_secs(u64::from(config.connect_timeout_seconds)),
                ),
            )
            .await
            .unwrap_or_else(|_| {
                Err(AppErrorDto::new("database.timeout", "预览 PostgreSQL 表操作超时").retryable())
            });
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 表请求不能包含 Schema"));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        prepare_operation(
            &connection.pool,
            self,
            &request.connection_id,
            &request.operation,
            false,
        )
        .await
        .map(|prepared| prepared.preview)
    }

    pub async fn execute_table_operation(
        &self,
        owner: &str,
        request: ExecuteDatabaseTableOperationRequest,
    ) -> AppResult<DatabaseTableOperationResult> {
        self.accepting()?;
        if !hash_valid(&request.confirmation_token) {
            return Err(invalid("confirmationToken", "表操作预览已失效，请重新预览"));
        }
        let (database, _) = object_target(&request.operation);
        validate_database_name(database)?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine == DatabaseEngine::Sqlite {
            return self.execute_table_operation_sqlite(owner, request).await;
        }
        if config.engine == DatabaseEngine::PostgreSql {
            let schema = request
                .schema
                .as_deref()
                .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
            let connection = self.connected_postgres(owner, &request.connection_id)?;
            return tokio::time::timeout(
                Duration::from_secs(30),
                super::postgres_schema::execute_operation(
                    &connection,
                    self,
                    super::postgres_schema::PostgresTableOperationContext {
                        owner,
                        connection_id: &request.connection_id,
                        database,
                        schema,
                        operation: &request.operation,
                        token: Some(&request.confirmation_token),
                    },
                ),
            )
            .await
            .unwrap_or_else(|_| {
                Err(AppErrorDto::new(
                    "database.execution_unknown",
                    "PostgreSQL 表操作超时；请重新读取服务器上的实际结构",
                ))
            });
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 表请求不能包含 Schema"));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let _schema_change =
            self.reserve_database_schema_change(&request.connection_id, database)?;
        let prepared = prepare_operation(
            &connection.pool,
            self,
            &request.connection_id,
            &request.operation,
            true,
        )
        .await?;
        if prepared.preview.confirmation_token != request.confirmation_token {
            return Err(AppErrorDto::new(
                "database.schema_changed",
                "表结构或操作影响已变化，请重新读取并确认",
            ));
        }
        let mut copied_rows = None;
        for (index, statement) in prepared.statements.iter().enumerate() {
            let execution = tokio::select! {
                biased;
                _ = connection.cancellation.cancelled() => Err(AppErrorDto::new("database.execution_unknown", "连接关闭时表操作可能已送达服务器；请重新连接并核对表状态")),
                result = tokio::time::timeout(Duration::from_secs(30), sqlx::raw_sql(sqlx::AssertSqlSafe(statement.as_str())).execute(&connection.pool)) => match result {
                    Ok(Ok(result)) => Ok(result),
                    Ok(Err(error)) => {
                        if index > 0 && matches!(request.operation, DatabaseTableOperation::Copy { copy_data: true, .. }) {
                            let target = &prepared.preview.table;
                            let cleanup = format!("DROP TABLE {}", qualified(database, target));
                            let removed = tokio::time::timeout(Duration::from_secs(5), sqlx::raw_sql(sqlx::AssertSqlSafe(cleanup.as_str())).execute(&connection.pool)).await.is_ok_and(|result| result.is_ok());
                            let warning = if removed { "数据复制失败；已自动删除新建的目标表。" } else { "数据复制失败；目标表结构已创建且仍保留，请核对并手动清理。" };
                            return Ok(DatabaseTableOperationResult { database: database.into(), table: target.clone(), action: "copied".into(), complete: false, copied_rows: None, warning: Some(warning.into()) });
                        }
                        Err(table_operation_error(error))
                    },
                    Err(_) => Err(AppErrorDto::new("database.execution_unknown", "表操作超过 30 秒；请重新读取服务器上的实际结构")),
                }
            };
            match execution {
                Ok(result)
                    if matches!(
                        request.operation,
                        DatabaseTableOperation::Copy {
                            copy_data: true,
                            ..
                        }
                    ) && index == 1 =>
                {
                    copied_rows = Some(result.rows_affected().to_string())
                }
                Ok(_) => {}
                Err(error) => {
                    if error.code == "database.execution_unknown" {
                        connection.cancellation.cancel();
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            connection.finished.cancelled(),
                        )
                        .await;
                    }
                    return Err(error);
                }
            }
        }
        let action = match request.operation {
            DatabaseTableOperation::Create { .. } => "created",
            DatabaseTableOperation::Alter { .. } => "altered",
            DatabaseTableOperation::Drop { .. } => "dropped",
            DatabaseTableOperation::Rename { .. } => "renamed",
            DatabaseTableOperation::Copy { .. } => "copied",
        };
        Ok(DatabaseTableOperationResult {
            database: prepared.preview.database,
            table: prepared.preview.table,
            action: action.into(),
            complete: true,
            copied_rows,
            warning: None,
        })
    }
}

fn table_operation_error(error: sqlx::Error) -> AppErrorDto {
    let number = error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
        .map(|error| error.number());
    match number {
        Some(1050 | 1061 | 1068) => AppErrorDto::new(
            "database.conflict",
            "表、索引或约束名称已存在，请重新读取结构",
        ),
        Some(1044 | 1142 | 1227 | 1045 | 1698) => AppErrorDto::new(
            "database.permission_denied",
            "数据库账号没有执行此结构操作的权限",
        ),
        Some(1049 | 1051 | 1146) => AppErrorDto::new("database.not_found", "数据库或表不存在"),
        Some(1022 | 1215 | 1216 | 1217 | 1451 | 1452) => AppErrorDto::new(
            "database.constraint_failed",
            "外键、索引或数据约束不允许此结构变更",
        ),
        Some(1205 | 1213 | 1010) => {
            AppErrorDto::new("database.busy", "表正被其他操作占用，请稍后重试").retryable()
        }
        Some(number) => AppErrorDto::new(
            "database.operation_failed",
            format!("MySQL 拒绝了表结构操作（错误码 {number}）；请检查生成的 DDL 与服务器约束"),
        ),
        None => {
            let mapped = driver_error(error);
            if mapped.code == "database.connection_failed" {
                AppErrorDto::new(
                    "database.execution_unknown",
                    "连接中断，无法确认表操作是否完成；请重新连接并读取实际结构",
                )
            } else {
                mapped
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::{
        database::Persistence, managed_database_repository::ManagedDatabaseRepository,
        protection::TestDataProtector,
    };
    use crate::tasks::TaskRegistry;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    fn column(name: &str) -> DatabaseTableColumnDesign {
        DatabaseTableColumnDesign {
            source_name: None,
            name: name.into(),
            data_type: "int".into(),
            enum_values: Vec::new(),
            length: None,
            scale: None,
            unsigned: false,
            nullable: false,
            auto_increment: false,
            primary_key_order: None,
            default: DatabaseTableDefault::None,
            comment: String::new(),
            generated_expression: None,
            generated_stored: false,
        }
    }

    fn design() -> DatabaseTableDesign {
        DatabaseTableDesign {
            engine: "InnoDB".into(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
            comment: String::new(),
            columns: vec![column("id")],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
        }
    }

    #[test]
    fn table_ddl_quotes_names_and_literals_and_preserves_composite_mapping() {
        let mut value = design();
        value.columns[0].name = "a`b".into();
        value.columns[0].data_type = "varchar".into();
        value.columns[0].length = Some(80);
        value.columns[0].nullable = true;
        value.columns[0].default = DatabaseTableDefault::Literal {
            value: "O'Reilly".into(),
        };
        value.columns[0].primary_key_order = Some(1);
        value.columns.push(column("tenant"));
        value.columns[1].primary_key_order = Some(2);
        value.indexes.push(DatabaseTableIndexDesign {
            name: "idx_value".into(),
            kind: DatabaseTableIndexKind::Normal,
            method: "BTREE".into(),
            columns: vec![DatabaseTableIndexColumn {
                column: "tenant".into(),
                prefix_length: None,
            }],
            comment: "lookup".into(),
        });
        value.foreign_keys.push(DatabaseTableForeignKeyDesign {
            name: "fk_value".into(),
            columns: vec!["tenant".into(), "a`b".into()],
            referenced_database: "parents".into(),
            referenced_schema: None,
            referenced_table: "values".into(),
            referenced_columns: vec!["tenant".into(), "code".into()],
            on_delete: DatabaseForeignKeyAction::Cascade,
            on_update: DatabaseForeignKeyAction::Restrict,
        });
        let sql = create_sql("records", "values", &value).expect("DDL");
        assert!(sql.contains("`a``b` varchar(80) NULL DEFAULT 'O''Reilly'"));
        assert!(sql.contains("PRIMARY KEY (`a``b`, `tenant`)"));
        assert!(sql.contains(
            "FOREIGN KEY (`tenant`, `a``b`) REFERENCES `parents`.`values` (`tenant`, `code`)"
        ));
    }

    #[test]
    fn enum_and_set_values_keep_case_and_quote_apostrophes() {
        assert_eq!(
            parse_enum_values("enum('New','O\\'Reilly','A''B')", "enum").expect("enum values"),
            vec!["New", "O'Reilly", "A'B"]
        );
        let mut value = design();
        value.columns[0].data_type = "enum".into();
        value.columns[0].enum_values = vec!["New".into(), "O'Reilly".into()];
        value.columns[0].default = DatabaseTableDefault::Literal {
            value: "New".into(),
        };
        let sql = create_sql("records", "values", &value).expect("enum DDL");
        assert!(sql.contains("enum('New','O''Reilly') NOT NULL DEFAULT 'New'"));
    }

    #[test]
    fn generated_columns_are_only_emitted_from_trusted_existing_metadata() {
        let mut source = design();
        source.columns[0].primary_key_order = Some(1);
        let mut generated = column("next_id");
        generated.generated_expression = Some("id + 1".into());
        generated.generated_stored = true;
        source.columns.push(generated);
        assert!(create_sql("records", "untrusted", &source).is_err());
        let mut copied = source.clone();
        for column in &mut copied.columns {
            column.source_name = Some(column.name.clone());
        }
        let sql = create_sql_with_source("records", "trusted_copy", &copied, Some(&source))
            .expect("trusted generated DDL");
        assert!(sql.contains("`next_id` int GENERATED ALWAYS AS (id + 1) STORED NOT NULL"));
    }

    #[test]
    fn table_design_rejects_duplicate_identifiers_and_unsafe_type_text() {
        let mut value = design();
        value.columns.push(column("ID"));
        assert!(validate_design("records", &value).is_err());
        let mut value = design();
        value.columns[0].data_type = "int); DROP TABLE records; --".into();
        assert!(create_sql("records", "values", &value).is_err());
    }

    #[test]
    fn alter_ddl_is_a_diff_and_emits_column_index_and_option_changes() {
        let mut before = design();
        before.columns[0].source_name = Some("id".into());
        before.columns[0].primary_key_order = Some(1);
        let mut after = before.clone();
        after.columns[0].name = "record_id".into();
        after.columns[0].source_name = Some("id".into());
        after.columns.push(column("label"));
        after.columns[1].data_type = "varchar".into();
        after.columns[1].length = Some(32);
        after.columns[1].nullable = true;
        after.columns[1].default = DatabaseTableDefault::Null;
        after.indexes.push(DatabaseTableIndexDesign {
            name: "idx_label".into(),
            kind: DatabaseTableIndexKind::Unique,
            method: "BTREE".into(),
            columns: vec![DatabaseTableIndexColumn {
                column: "label".into(),
                prefix_length: None,
            }],
            comment: String::new(),
        });
        after.comment = "records".into();
        let sql = alter_sql("records", "values", &before, &after).expect("diff");
        assert!(sql.contains("CHANGE COLUMN `id` `record_id` int NOT NULL FIRST"));
        assert!(sql.contains("ADD COLUMN `label` varchar(32) NULL DEFAULT NULL AFTER `record_id`"));
        assert!(sql.contains("ADD UNIQUE INDEX `idx_label` (`label`) USING BTREE"));
        assert!(sql.contains("COMMENT='records'"));
    }

    async fn setup(
        username: &str,
    ) -> (
        tempfile::TempDir,
        Persistence,
        ManagedDatabaseService,
        String,
    ) {
        let port: u16 = std::env::var("MYSQL_TEST_PORT")
            .expect("isolated port")
            .parse()
            .expect("port");
        let directory = tempfile::tempdir().expect("temporary persistence");
        let persistence =
            Persistence::for_test(&directory.path().join("p6.db"), Arc::new(TestDataProtector))
                .await;
        let service = ManagedDatabaseService::new(
            ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
            TaskRegistry::default(),
        );
        let mut config = super::super::domain::config();
        config.port = port;
        config.username = username.into();
        config.connect_timeout_seconds = 5;
        let view = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config,
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("save isolated connection");
        service
            .connect("main", &view.id)
            .await
            .expect("connect isolated MySQL");
        (directory, persistence, service, view.id)
    }

    async fn finish(persistence: Persistence, service: &ManagedDatabaseService) {
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    fn integration_design() -> DatabaseTableDesign {
        let mut tenant = column("tenant");
        tenant.data_type = "int".into();
        tenant.primary_key_order = Some(1);
        let mut code = column("code");
        code.data_type = "varchar".into();
        code.length = Some(80);
        code.primary_key_order = Some(2);
        let mut note = column("note");
        note.data_type = "varchar".into();
        note.length = Some(80);
        note.nullable = true;
        note.default = DatabaseTableDefault::Null;
        DatabaseTableDesign {
            engine: "InnoDB".into(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
            comment: "p6 structure".into(),
            columns: vec![tenant, code, note],
            indexes: vec![DatabaseTableIndexDesign {
                name: "idx_note".into(),
                kind: DatabaseTableIndexKind::Unique,
                method: "BTREE".into(),
                columns: vec![DatabaseTableIndexColumn {
                    column: "note".into(),
                    prefix_length: None,
                }],
                comment: "unique note".into(),
            }],
            foreign_keys: vec![DatabaseTableForeignKeyDesign {
                name: "fk_parent_values".into(),
                columns: vec!["tenant".into(), "code".into()],
                referenced_database: "toolbox_p6".into(),
                referenced_schema: None,
                referenced_table: "parent_values".into(),
                referenced_columns: vec!["tenant".into(), "code".into()],
                on_delete: DatabaseForeignKeyAction::Cascade,
                on_update: DatabaseForeignKeyAction::Restrict,
            }],
        }
    }

    async fn preview(
        service: &ManagedDatabaseService,
        connection_id: &str,
        operation: DatabaseTableOperation,
    ) -> DatabaseTableOperationPreview {
        service
            .preview_table_operation(
                "main",
                DatabaseTableOperationRequest {
                    connection_id: connection_id.into(),
                    schema: None,
                    operation,
                },
            )
            .await
            .expect("table operation preview")
    }

    async fn execute(
        service: &ManagedDatabaseService,
        connection_id: &str,
        operation: DatabaseTableOperation,
        preview: DatabaseTableOperationPreview,
    ) -> DatabaseTableOperationResult {
        service
            .execute_table_operation(
                "main",
                ExecuteDatabaseTableOperationRequest {
                    connection_id: connection_id.into(),
                    schema: None,
                    operation,
                    confirmation_token: preview.confirmation_token,
                },
            )
            .await
            .expect("table operation execution")
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT and toolbox_schema_writer table DDL privileges"]
    async fn managed_database_table_schema_create_diff_rename_copy_drop_and_stale_preview() {
        let (_directory, persistence, service, connection_id) =
            setup("toolbox_schema_writer").await;
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let source = format!("p6_source_{}", &suffix[..12]);
        let copied = format!("p6_copy_{}", &suffix[..12]);
        let renamed = format!("p6_renamed_{}", &suffix[..12]);
        let create = DatabaseTableOperation::Create {
            database: "toolbox_p6".into(),
            table: source.clone(),
            design: integration_design(),
        };
        let create_preview = preview(&service, &connection_id, create.clone()).await;
        assert!(create_preview.sql[0].contains("FOREIGN KEY (`tenant`, `code`)"));
        execute(&service, &connection_id, create, create_preview).await;
        let loaded = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: source.clone(),
                },
            )
            .await
            .expect("created schema readback");
        assert_eq!(
            loaded
                .design
                .columns
                .iter()
                .filter(|column| column.primary_key_order.is_some())
                .count(),
            2
        );
        assert_eq!(loaded.design.indexes[0].name, "idx_note");
        assert_eq!(
            loaded.design.foreign_keys[0].columns,
            vec!["tenant", "code"]
        );

        let connection = service
            .connected("main", &connection_id)
            .expect("connected instance");
        let insert = format!(
            "INSERT INTO {} (tenant,code,note) VALUES (?,?,?)",
            qualified("toolbox_p6", &source)
        );
        sqlx::query(sqlx::AssertSqlSafe(insert.as_str()))
            .bind(1_i32)
            .bind("parent")
            .bind("first note")
            .execute(&connection.pool)
            .await
            .expect("source row");
        let copy = DatabaseTableOperation::Copy {
            database: "toolbox_p6".into(),
            source_table: source.clone(),
            target_table: copied.clone(),
            expected_schema_hash: loaded.schema_hash.clone(),
            copy_data: true,
        };
        let copy_preview = preview(&service, &connection_id, copy.clone()).await;
        assert_eq!(copy_preview.sql.len(), 2);
        let copied_result = execute(&service, &connection_id, copy, copy_preview).await;
        assert_eq!(copied_result.copied_rows.as_deref(), Some("1"));

        let mut desired = loaded.design.clone();
        desired.columns[1].name = "code_value".into();
        desired.columns[1].source_name = Some("code".into());
        desired.foreign_keys[0].columns[1] = "code_value".into();
        let mut memo = column("memo");
        memo.data_type = "varchar".into();
        memo.length = Some(40);
        memo.nullable = true;
        memo.default = DatabaseTableDefault::Null;
        desired.columns.push(memo);
        desired.comment = "p6 evolved".into();
        let alter = DatabaseTableOperation::Alter {
            database: "toolbox_p6".into(),
            table: source.clone(),
            expected_schema_hash: loaded.schema_hash.clone(),
            design: desired.clone(),
        };
        let alter_preview = preview(&service, &connection_id, alter.clone()).await;
        assert!(alter_preview.sql[0].contains("CHANGE COLUMN `code` `code_value`"));
        assert!(alter_preview.sql[0].contains("ADD COLUMN `memo`"));
        execute(&service, &connection_id, alter, alter_preview).await;
        let updated = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: source.clone(),
                },
            )
            .await
            .expect("alter readback");
        assert_eq!(updated.design.columns[1].name, "code_value");
        assert_eq!(updated.design.comment, "p6 evolved");

        let mut stale_design = updated.design.clone();
        stale_design.comment = "stale preview".into();
        let stale = DatabaseTableOperation::Alter {
            database: "toolbox_p6".into(),
            table: source.clone(),
            expected_schema_hash: updated.schema_hash.clone(),
            design: stale_design,
        };
        let stale_preview = preview(&service, &connection_id, stale.clone()).await;
        let outside_ddl = format!(
            "ALTER TABLE {} ADD COLUMN outside_value INT NULL",
            qualified("toolbox_p6", &source)
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(outside_ddl.as_str()))
            .execute(&connection.pool)
            .await
            .expect("concurrent schema change");
        let stale_error = service
            .execute_table_operation(
                "main",
                ExecuteDatabaseTableOperationRequest {
                    connection_id: connection_id.clone(),
                    schema: None,
                    operation: stale,
                    confirmation_token: stale_preview.confirmation_token,
                },
            )
            .await
            .expect_err("stale preview is rejected before DDL");
        assert_eq!(stale_error.code, "database.schema_changed");

        let actual = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: source.clone(),
                },
            )
            .await
            .expect("actual altered schema");
        let rename = DatabaseTableOperation::Rename {
            database: "toolbox_p6".into(),
            table: source.clone(),
            new_table: renamed.clone(),
            expected_schema_hash: actual.schema_hash.clone(),
        };
        let rename_preview = preview(&service, &connection_id, rename.clone()).await;
        execute(&service, &connection_id, rename, rename_preview).await;
        let renamed_schema = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: renamed.clone(),
                },
            )
            .await
            .expect("renamed schema");
        let session = service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: connection_id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: Some("toolbox_p6".into()),
                },
            )
            .await
            .expect("active query session");
        let available = service
            .preview_table_operation(
                "main",
                DatabaseTableOperationRequest {
                    connection_id: connection_id.clone(),
                    schema: None,
                    operation: DatabaseTableOperation::Drop {
                        database: "toolbox_p6".into(),
                        table: renamed.clone(),
                        expected_schema_hash: renamed_schema.schema_hash.clone(),
                    },
                },
            )
            .await
            .expect("idle query tabs allow previewing table DDL");
        assert!(!available.confirmation_token.is_empty());
        service
            .close_session("main", &session.id)
            .await
            .expect("close query session");
        let drop_source = DatabaseTableOperation::Drop {
            database: "toolbox_p6".into(),
            table: renamed.clone(),
            expected_schema_hash: renamed_schema.schema_hash.clone(),
        };
        let drop_preview = preview(&service, &connection_id, drop_source.clone()).await;
        execute(&service, &connection_id, drop_source, drop_preview).await;
        let copied_schema = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: copied.clone(),
                },
            )
            .await
            .expect("copied table schema");
        let drop_copy = DatabaseTableOperation::Drop {
            database: "toolbox_p6".into(),
            table: copied.clone(),
            expected_schema_hash: copied_schema.schema_hash,
        };
        let drop_preview = preview(&service, &connection_id, drop_copy.clone()).await;
        execute(&service, &connection_id, drop_copy, drop_preview).await;
        finish(persistence, &service).await;
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT and toolbox_schema_writer table DDL privileges"]
    async fn managed_database_table_schema_copies_generated_and_enum_columns_without_loss() {
        let (_directory, persistence, service, connection_id) =
            setup("toolbox_schema_writer").await;
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let source = format!("p6_generated_{}", &suffix[..12]);
        let target = format!("p6_generated_copy_{}", &suffix[..12]);
        let connection = service
            .connected("main", &connection_id)
            .expect("connected instance");
        let ddl = format!(
            "CREATE TABLE {} (id INT NOT NULL PRIMARY KEY, next_id INT GENERATED ALWAYS AS (id + 1) STORED, state ENUM('New','done') NOT NULL DEFAULT 'New') ENGINE=InnoDB DEFAULT CHARACTER SET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci",
            qualified("toolbox_p6", &source)
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(ddl.as_str()))
            .execute(&connection.pool)
            .await
            .expect("source table with generated and enum columns");
        let insert = format!(
            "INSERT INTO {} (id,state) VALUES (?,?)",
            qualified("toolbox_p6", &source)
        );
        sqlx::query(sqlx::AssertSqlSafe(insert.as_str()))
            .bind(1_i32)
            .bind("New")
            .execute(&connection.pool)
            .await
            .expect("source row");

        let source_schema = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: source.clone(),
                },
            )
            .await
            .expect("load generated table");
        let generated_expression = source_schema.design.columns[1]
            .generated_expression
            .clone()
            .expect("source generated expression");
        assert_eq!(
            source_schema.design.columns[2].enum_values,
            vec!["New", "done"]
        );
        let copy = DatabaseTableOperation::Copy {
            database: "toolbox_p6".into(),
            source_table: source.clone(),
            target_table: target.clone(),
            expected_schema_hash: source_schema.schema_hash,
            copy_data: true,
        };
        let copy_preview = preview(&service, &connection_id, copy.clone()).await;
        assert!(copy_preview.sql[0].contains("GENERATED ALWAYS AS"));
        assert!(copy_preview.sql[1].contains("(`id`, `state`) SELECT `id`, `state`"));
        let result = execute(&service, &connection_id, copy, copy_preview).await;
        assert_eq!(result.copied_rows.as_deref(), Some("1"));
        let copied_schema = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: target.clone(),
                },
            )
            .await
            .expect("load copied generated table");
        assert_eq!(
            copied_schema.design.columns[1]
                .generated_expression
                .as_deref(),
            Some(generated_expression.as_str())
        );
        assert_eq!(
            copied_schema.design.columns[2].enum_values,
            vec!["New", "done"]
        );
        let read = format!(
            "SELECT id,next_id,state FROM {} WHERE id=1",
            qualified("toolbox_p6", &target)
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(read.as_str()))
            .fetch_one(&connection.pool)
            .await
            .expect("copied generated row");
        assert_eq!(
            row.try_get::<i32, _>("next_id").expect("generated value"),
            2
        );
        assert_eq!(
            row.try_get::<String, _>("state").expect("enum value"),
            "New"
        );
        let drop_target = DatabaseTableOperation::Drop {
            database: "toolbox_p6".into(),
            table: target,
            expected_schema_hash: copied_schema.schema_hash,
        };
        let drop_preview = preview(&service, &connection_id, drop_target.clone()).await;
        execute(&service, &connection_id, drop_target, drop_preview).await;
        let source_schema = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: connection_id.clone(),
                    database: "toolbox_p6".into(),
                    schema: None,
                    table: source.clone(),
                },
            )
            .await
            .expect("source remains");
        let drop_source = DatabaseTableOperation::Drop {
            database: "toolbox_p6".into(),
            table: source,
            expected_schema_hash: source_schema.schema_hash,
        };
        let drop_preview = preview(&service, &connection_id, drop_source.clone()).await;
        execute(&service, &connection_id, drop_source, drop_preview).await;
        finish(persistence, &service).await;
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT and read-only toolbox_reader privileges"]
    async fn managed_database_table_schema_execute_rechecks_write_privileges() {
        let (_directory, persistence, service, connection_id) = setup("toolbox_reader").await;
        let table = format!("p6_denied_{}", uuid::Uuid::new_v4().simple());
        let operation = DatabaseTableOperation::Create {
            database: "toolbox_p6".into(),
            table,
            design: design(),
        };
        let preview = preview(&service, &connection_id, operation.clone()).await;
        let error = service
            .execute_table_operation(
                "main",
                ExecuteDatabaseTableOperationRequest {
                    connection_id: connection_id.clone(),
                    schema: None,
                    operation,
                    confirmation_token: preview.confirmation_token,
                },
            )
            .await
            .expect_err("read-only account cannot create a table");
        assert_eq!(error.code, "database.permission_denied");
        finish(persistence, &service).await;
    }
}
