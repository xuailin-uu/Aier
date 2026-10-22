use serde::{Deserialize, Serialize};
use specta::Type;

pub const MAX_TABLE_CHANGES: usize = 100;
pub const MAX_TABLE_CHANGE_BYTES: usize = 1024 * 1024;
pub const MAX_EDIT_VALUE_BYTES: usize = 256 * 1024;
pub const MAX_TABLE_PREVIEW_BYTES: usize = 1024 * 1024;
pub const MAX_TABLE_SCHEMA_COLUMNS: usize = 256;
pub const MAX_TABLE_SCHEMA_INDEXES: usize = 64;
pub const MAX_TABLE_SCHEMA_FOREIGN_KEYS: usize = 64;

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
    pub total_rows: Option<String>,
    pub database: String,
    pub schema: Option<String>,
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
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    pub offset: u32,
    #[serde(default)]
    pub page_size: Option<u32>,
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
    #[serde(default)]
    pub schema: Option<String>,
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
    #[serde(default)]
    pub schema: Option<String>,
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

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseTableDefault {
    Preserve,
    None,
    Null,
    Literal { value: String },
    CurrentTimestamp { precision: Option<u8> },
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableColumnDesign {
    /// Set when editing an existing column. The backend validates it against the current schema.
    pub source_name: Option<String>,
    pub name: String,
    pub data_type: String,
    pub enum_values: Vec<String>,
    pub length: Option<u32>,
    pub scale: Option<u32>,
    pub unsigned: bool,
    pub nullable: bool,
    pub auto_increment: bool,
    pub primary_key_order: Option<u32>,
    pub default: DatabaseTableDefault,
    pub comment: String,
    pub generated_expression: Option<String>,
    pub generated_stored: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableIndexColumn {
    pub column: String,
    pub prefix_length: Option<u32>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseTableIndexKind {
    Normal,
    Unique,
    FullText,
    Spatial,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableIndexDesign {
    pub name: String,
    pub kind: DatabaseTableIndexKind,
    pub method: String,
    pub columns: Vec<DatabaseTableIndexColumn>,
    pub comment: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DatabaseForeignKeyAction {
    Restrict,
    Cascade,
    SetNull,
    NoAction,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableForeignKeyDesign {
    pub name: String,
    pub columns: Vec<String>,
    pub referenced_database: String,
    #[serde(default)]
    pub referenced_schema: Option<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
    pub on_delete: DatabaseForeignKeyAction,
    pub on_update: DatabaseForeignKeyAction,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableDesign {
    pub engine: String,
    pub character_set: String,
    pub collation: String,
    pub comment: String,
    pub columns: Vec<DatabaseTableColumnDesign>,
    pub indexes: Vec<DatabaseTableIndexDesign>,
    pub foreign_keys: Vec<DatabaseTableForeignKeyDesign>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableSchema {
    pub database: String,
    pub schema: Option<String>,
    pub table: String,
    pub schema_hash: String,
    pub design: DatabaseTableDesign,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadDatabaseTableSchemaRequest {
    pub connection_id: String,
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseTableOperation {
    Create {
        database: String,
        table: String,
        design: DatabaseTableDesign,
    },
    Alter {
        database: String,
        table: String,
        expected_schema_hash: String,
        design: DatabaseTableDesign,
    },
    Drop {
        database: String,
        table: String,
        expected_schema_hash: String,
    },
    Rename {
        database: String,
        table: String,
        new_table: String,
        expected_schema_hash: String,
    },
    Copy {
        database: String,
        source_table: String,
        target_table: String,
        expected_schema_hash: String,
        copy_data: bool,
    },
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTableOperationRequest {
    pub connection_id: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub operation: DatabaseTableOperation,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecuteDatabaseTableOperationRequest {
    pub connection_id: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub operation: DatabaseTableOperation,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableOperationPreview {
    pub confirmation_token: String,
    pub database: String,
    pub table: String,
    pub sql: Vec<String>,
    pub impact: String,
    pub copy_data: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTableOperationResult {
    pub database: String,
    pub table: String,
    pub action: String,
    pub complete: bool,
    pub copied_rows: Option<String>,
    pub warning: Option<String>,
}
