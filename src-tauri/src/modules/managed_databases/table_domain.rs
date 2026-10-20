use serde::{Deserialize, Serialize};
use specta::Type;

pub const MAX_TABLE_CHANGES: usize = 100;
pub const MAX_TABLE_CHANGE_BYTES: usize = 1024 * 1024;
pub const MAX_EDIT_VALUE_BYTES: usize = 256 * 1024;
pub const MAX_TABLE_PREVIEW_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableColumn {
    pub name: String,
    pub data_type: String,
    pub native_type: String,
    pub type_hash: String,
    pub expression_hash: String,
    pub nullable: bool,
    pub generated: bool,
    pub auto_increment: bool,
    pub has_default: bool,
    pub default_hash: String,
    pub collation: Option<String>,
    pub numeric_precision: Option<u32>,
    pub numeric_scale: Option<u32>,
    pub max_characters: Option<String>,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableDefinition {
    pub database: String,
    pub table: String,
    pub engine: Option<String>,
    pub schema_hash: String,
    pub columns: Vec<DatabaseTableColumn>,
    pub key_columns: Vec<String>,
    pub editable: bool,
    pub read_only_reason: Option<String>,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowseDatabaseTableRequest {
    pub session_id: String,
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub offset: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseEditValue {
    Null,
    Scalar { value: String },
    Binary { base64: String },
    Default,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseColumnEdit {
    pub column: String,
    pub value: DatabaseEditValue,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseRowChange {
    Insert {
        values: Vec<DatabaseColumnEdit>,
    },
    Update {
        original_key: Vec<DatabaseColumnEdit>,
        original_hash: String,
        values: Vec<DatabaseColumnEdit>,
    },
    Delete {
        original_key: Vec<DatabaseColumnEdit>,
        original_hash: String,
    },
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveDatabaseTableRequest {
    pub session_id: String,
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub schema_hash: String,
    pub changes: Vec<DatabaseRowChange>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewDatabaseCellRequest {
    pub session_id: String,
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub schema_hash: String,
    pub original_key: Vec<DatabaseColumnEdit>,
    pub original_hash: String,
    pub column: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableSaveResult {
    pub inserted: u32,
    pub updated: u32,
    pub deleted: u32,
    pub committed: bool,
}
