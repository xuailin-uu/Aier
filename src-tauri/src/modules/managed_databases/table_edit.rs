use super::{domain::*, table_metadata, table_values};
use crate::error::{AppErrorDto, AppResult};
use sqlx::mysql::MySqlArguments;
use std::collections::HashSet;

pub(super) enum PreparedChange {
    Insert {
        sql: String,
        arguments: MySqlArguments,
    },
    Update {
        sql: String,
        arguments: MySqlArguments,
        key_arguments: MySqlArguments,
        original_hash: String,
    },
    Delete {
        sql: String,
        arguments: MySqlArguments,
        key_arguments: MySqlArguments,
        original_hash: String,
    },
}
pub(super) fn metadata_barrier(definition: &DatabaseTableDefinition) -> String {
    format!(
        "SELECT 1 FROM {} LIMIT 0 FOR UPDATE",
        table_metadata::qualified(definition)
    )
}
pub(super) fn validate_source(database: &str, table: &str) -> AppResult<()> {
    validate_database_name(database)?;
    validate_database_name(table)
}
pub(super) fn schema(definition: &DatabaseTableDefinition, expected: &str) -> AppResult<()> {
    if !table_metadata::hash_valid(expected) {
        return Err(invalid("schemaHash", "表定义版本无效"));
    }
    if definition.schema_hash != expected {
        return Err(AppErrorDto::new(
            "database.schema_changed",
            "表结构已变化，请刷新并重新编辑",
        ));
    }
    Ok(())
}
pub(super) fn key(
    definition: &DatabaseTableDefinition,
    values: &[DatabaseColumnEdit],
) -> AppResult<(String, MySqlArguments)> {
    if definition.key_columns.is_empty() || values.len() != definition.key_columns.len() {
        return Err(invalid("originalKey", "缺少可靠定位键"));
    }
    let mut seen = HashSet::new();
    let mut arguments = MySqlArguments::default();
    let mut predicates = Vec::new();
    for name in &definition.key_columns {
        let input = values
            .iter()
            .find(|edit| &edit.column == name)
            .ok_or_else(|| invalid("originalKey", "定位键字段不完整"))?;
        if !seen.insert(&input.column) {
            return Err(invalid("originalKey", "定位键字段重复"));
        }
        let column = definition
            .columns
            .iter()
            .find(|column| &column.name == name)
            .ok_or_else(|| invalid("originalKey", "定位键定义无效"))?;
        table_values::bind(&mut arguments, column, &input.value, true)?;
        predicates.push(format!("{} <=> ?", table_metadata::quote(name)));
    }
    Ok((predicates.join(" AND "), arguments))
}
fn edits<'a>(
    definition: &'a DatabaseTableDefinition,
    values: &'a [DatabaseColumnEdit],
) -> AppResult<Vec<(&'a DatabaseTableColumn, &'a DatabaseEditValue)>> {
    if values.len() > definition.columns.len() {
        return Err(invalid("values", "修改字段超过表定义"));
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for input in values {
        if !seen.insert(&input.column) {
            return Err(invalid("values", "修改字段重复"));
        }
        let column = definition
            .columns
            .iter()
            .find(|column| column.name == input.column)
            .ok_or_else(|| invalid("values", "修改字段不存在"))?;
        if !column.editable {
            return Err(invalid("values", "生成列或不支持的类型不能修改"));
        }
        if matches!(input.value, DatabaseEditValue::Default) && !column.has_default {
            return Err(invalid("values", "字段没有可用默认值"));
        }
        result.push((column, &input.value));
    }
    Ok(result)
}
pub(super) fn prepare(
    definition: &DatabaseTableDefinition,
    request: &SaveDatabaseTableRequest,
) -> AppResult<Vec<PreparedChange>> {
    schema(definition, &request.schema_hash)?;
    if !definition.editable {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            definition.read_only_reason.as_deref().unwrap_or("此表只读"),
        ));
    }
    if request.changes.is_empty() || request.changes.len() > MAX_TABLE_CHANGES {
        return Err(invalid("changes", "每次保存应为 1—100 行变更"));
    }
    let table = table_metadata::qualified(definition);
    let mut output = Vec::with_capacity(request.changes.len());
    for change in &request.changes {
        match change {
            DatabaseRowChange::Insert { values } => {
                let values = edits(definition, values)?;
                if definition.columns.iter().any(|column| {
                    !column.generated
                        && !column.nullable
                        && !column.has_default
                        && !values.iter().any(|(input, _)| input.name == column.name)
                }) {
                    return Err(invalid("values", "存在非空且没有默认值的必填字段"));
                }
                let mut arguments = MySqlArguments::default();
                let mut names = Vec::new();
                let mut placeholders = Vec::new();
                for (column, value) in values {
                    names.push(table_metadata::quote(&column.name));
                    if matches!(value, DatabaseEditValue::Default) {
                        placeholders.push("DEFAULT");
                    } else {
                        placeholders.push("?");
                        table_values::bind(&mut arguments, column, value, false)?;
                    }
                }
                output.push(PreparedChange::Insert {
                    sql: format!(
                        "INSERT INTO {table} ({}) VALUES ({})",
                        names.join(","),
                        placeholders.join(",")
                    ),
                    arguments,
                });
            }
            DatabaseRowChange::Update {
                original_key,
                original_hash,
                ..
            }
            | DatabaseRowChange::Delete {
                original_key,
                original_hash,
            } => {
                if !table_metadata::hash_valid(original_hash) {
                    return Err(invalid("originalHash", "原始行摘要无效"));
                }
                let (predicate, key_arguments) = key(definition, original_key)?;
                let original_hash = original_hash.to_ascii_lowercase();
                match change {
                    DatabaseRowChange::Update { values, .. } => {
                        let values = edits(definition, values)?;
                        if values.is_empty() {
                            return Err(invalid("values", "更新至少需要一个字段"));
                        }
                        let mut arguments = MySqlArguments::default();
                        let mut assignments = Vec::new();
                        for (column, value) in values {
                            let name = table_metadata::quote(&column.name);
                            if matches!(value, DatabaseEditValue::Default) {
                                assignments.push(format!("{name}=DEFAULT"));
                            } else {
                                assignments.push(format!("{name}=?"));
                                table_values::bind(&mut arguments, column, value, false)?;
                            }
                        }
                        // Row identity and its full preimage hash are checked under
                        // FOR UPDATE by this same transaction before this statement.
                        for name in &definition.key_columns {
                            let input = original_key
                                .iter()
                                .find(|input| &input.column == name)
                                .ok_or_else(|| invalid("originalKey", "定位键不完整"))?;
                            let column = definition
                                .columns
                                .iter()
                                .find(|column| &column.name == name)
                                .ok_or_else(|| invalid("originalKey", "定位键定义无效"))?;
                            table_values::bind(&mut arguments, column, &input.value, true)?;
                        }
                        output.push(PreparedChange::Update {
                            sql: format!(
                                "UPDATE {table} SET {} WHERE {predicate} LIMIT 1",
                                assignments.join(",")
                            ),
                            arguments,
                            key_arguments,
                            original_hash,
                        });
                    }
                    _ => {
                        let (_, arguments) = key(definition, original_key)?;
                        output.push(PreparedChange::Delete {
                            sql: format!("DELETE FROM {table} WHERE {predicate} LIMIT 1"),
                            arguments,
                            key_arguments,
                            original_hash,
                        });
                    }
                }
            }
        }
    }
    Ok(output)
}

pub(super) fn encoded_within<T: serde::Serialize>(input: &T, limit: usize) -> bool {
    struct Counter {
        count: usize,
        limit: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.count = self.count.saturating_add(bytes.len());
            if self.count > self.limit {
                return Err(std::io::Error::other("change budget"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Counter { count: 0, limit }, input).is_ok()
}
pub(super) fn budget(request: &SaveDatabaseTableRequest) -> AppResult<()> {
    if request.changes.is_empty() || request.changes.len() > MAX_TABLE_CHANGES {
        return Err(invalid("changes", "每次保存应为 1—100 行变更"));
    }
    for change in &request.changes {
        let (key, values) = match change {
            DatabaseRowChange::Insert { values } => (&[][..], values.as_slice()),
            DatabaseRowChange::Update {
                original_key,
                values,
                ..
            } => (original_key.as_slice(), values.as_slice()),
            DatabaseRowChange::Delete { original_key, .. } => (original_key.as_slice(), &[][..]),
        };
        if key.len() > 16 || values.len() > 255 {
            return Err(invalid("changes", "变更字段或定位键超过预算"));
        }
        for edit in key.iter().chain(values) {
            validate_database_name(&edit.column)?;
            match &edit.value {
                DatabaseEditValue::Scalar { value } if value.len() > MAX_EDIT_VALUE_BYTES => {
                    return Err(invalid("value", "单个编辑值最多 256 KiB"));
                }
                DatabaseEditValue::Binary { base64 }
                    if base64.len() > MAX_EDIT_VALUE_BYTES * 4 / 3 + 4 =>
                {
                    return Err(invalid("value", "二进制定位值超过预算"));
                }
                _ => {}
            }
        }
    }
    if encoded_within(request, MAX_TABLE_CHANGE_BYTES) {
        Ok(())
    } else {
        Err(invalid("changes", "变更集超过 1 MiB 预算"))
    }
}
