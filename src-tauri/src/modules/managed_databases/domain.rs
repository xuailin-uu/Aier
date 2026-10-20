pub use super::table_domain::*;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_CONNECTIONS: usize = 64;
pub const MAX_ACTIVE_CONNECTIONS: usize = 8;
pub const MAX_PHYSICAL_CONNECTIONS: usize = 16;
pub const MAX_CONNECTION_OPERATIONS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseEngine {
    MySql,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseConnectionConfig {
    pub schema_version: u32,
    pub name: String,
    pub engine: DatabaseEngine,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub note: String,
    pub connect_timeout_seconds: u32,
    pub auto_connect: bool,
    pub visible_databases: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum DatabasePasswordChange {
    Keep,
    Replace(String),
    Clear,
}

impl Drop for DatabasePasswordChange {
    fn drop(&mut self) {
        if let Self::Replace(value) = self {
            use zeroize::Zeroize;
            value.zeroize();
        }
    }
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveDatabaseConnectionRequest {
    pub id: Option<String>,
    pub config: DatabaseConnectionConfig,
    pub password: DatabasePasswordChange,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestDatabaseConnectionRequest {
    pub operation_id: String,
    pub saved_connection_id: Option<String>,
    pub config: DatabaseConnectionConfig,
    pub password: DatabasePasswordChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Closing,
    Failed,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionView {
    pub id: String,
    pub config: DatabaseConnectionConfig,
    pub has_password: bool,
    pub state: DatabaseConnectionState,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionTestResult {
    pub latency_ms: u32,
    pub databases: Vec<String>,
}

pub fn validate_id(id: &str) -> AppResult<()> {
    uuid::Uuid::parse_str(id)
        .map(|_| ())
        .map_err(|_| invalid("id", "连接或操作标识无效"))
}

pub fn invalid(field: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new("database.invalid_input", message).with_field(field)
}

impl DatabaseConnectionConfig {
    pub fn validate(&self) -> AppResult<()> {
        if self.schema_version != 1 {
            return Err(invalid("schemaVersion", "不支持的连接配置版本"));
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid("name", "连接名称应为 1—80 个有效字符"));
        }
        let host = &self.host;
        let is_ip = host.parse::<std::net::IpAddr>().is_ok();
        let is_dns = !host.is_empty()
            && host.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            });
        if host.len() > 253 || !(is_ip || is_dns) {
            return Err(invalid("host", "请输入 DNS 主机名、IPv4 或 IPv6 地址"));
        }
        if self.port == 0 {
            return Err(invalid("port", "端口应为 1—65535"));
        }
        if self.username.is_empty()
            || self.username.chars().count() > 128
            || self.username.chars().any(char::is_control)
        {
            return Err(invalid("username", "用户名应为 1—128 个有效字符"));
        }
        if self.note.chars().count() > 2000 || self.note.contains('\0') {
            return Err(invalid("note", "备注不能超过 2000 字符或包含空字符"));
        }
        if !(1..=60).contains(&self.connect_timeout_seconds) {
            return Err(invalid("connectTimeoutSeconds", "连接超时应为 1—60 秒"));
        }
        if self.visible_databases.len() > 128 {
            return Err(invalid("visibleDatabases", "最多选择 128 个数据库"));
        }
        let mut names = std::collections::HashSet::new();
        for name in &self.visible_databases {
            if name.is_empty()
                || name.chars().count() > 64
                || name.chars().any(char::is_control)
                || !names.insert(name)
            {
                return Err(invalid("visibleDatabases", "数据库名称无效或重复"));
            }
        }
        Ok(())
    }
}

impl DatabasePasswordChange {
    pub fn validate(&self, has_existing: bool) -> AppResult<()> {
        match self {
            Self::Keep if !has_existing => Err(invalid("password", "新连接不能保留旧密码")),
            Self::Replace(value) if value.len() > 4096 || value.contains('\0') => {
                Err(invalid("password", "密码过长或包含空字符"))
            }
            _ => Ok(()),
        }
    }
}

pub const MAX_QUERY_SESSIONS: usize = 8;
pub const MAX_SESSIONS_PER_CONNECTION: usize = 3;
pub const MAX_QUERIES: usize = 4;
pub const MAX_QUERY_ROWS: usize = 10_000;
pub const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const MAX_CELL_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenDatabaseSessionRequest {
    pub connection_id: String,
    pub tab_id: String,
    pub database: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSessionView {
    pub id: String,
    pub connection_id: String,
    pub tab_id: String,
    pub database: Option<String>,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartDatabaseQueryRequest {
    pub session_id: String,
    pub operation_id: String,
    pub sql: String,
    pub timeout_seconds: u32,
    #[serde(default)]
    pub allow_implicit_commit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseTransactionMode {
    AutoCommit,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseTransactionState {
    Connecting,
    Idle,
    Active,
    Closed,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTransactionStatus {
    pub mode: DatabaseTransactionMode,
    pub state: DatabaseTransactionState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseTransactionAction {
    Begin,
    Commit,
    Rollback,
    SetAutoCommit,
    SetManual,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlDatabaseTransactionRequest {
    pub session_id: String,
    pub operation_id: String,
    pub action: DatabaseTransactionAction,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseResultColumn {
    pub name: String,
    pub native_type: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DatabaseValue {
    Null,
    Integer {
        value: String,
    },
    Decimal {
        value: String,
    },
    Float {
        value: String,
    },
    Text {
        value: String,
        truncated: bool,
    },
    Temporal {
        value: String,
        native_type: String,
        zone: Option<String>,
    },
    Binary {
        base64: String,
        bytes: u32,
        truncated: bool,
    },
    Json {
        value: String,
        truncated: bool,
    },
    Unsupported {
        native_type: String,
        base64: String,
        truncated: bool,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DatabaseQueryPayload {
    Started,
    TableInfo {
        definition: DatabaseTableDefinition,
    },
    CellPreview {
        column: String,
        original_hash: String,
        total_bytes: String,
        truncated: bool,
        is_null: bool,
    },
    CellPreviewChunk {
        text: String,
    },
    Columns {
        columns: Vec<DatabaseResultColumn>,
    },
    Rows {
        rows: Vec<Vec<DatabaseValue>>,
    },
    ResultEnd {
        rows: u32,
        affected_rows: String,
    },
    Terminal {
        outcome: DatabaseQueryOutcome,
        rows: u32,
        elapsed_ms: u32,
        truncated: bool,
        error: Option<AppErrorDto>,
        session_closed: bool,
        transaction: DatabaseTransactionStatus,
        statements_completed: u32,
        implicit_commit: bool,
        table_save: Option<DatabaseTableSaveResult>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseQueryOutcome {
    Completed,
    Cancelled,
    Failed,
    Truncated,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseQueryFrame {
    pub task_id: String,
    pub sequence: u32,
    pub result_set_index: u32,
    pub payload: DatabaseQueryPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseObjectKind {
    Tables,
    Columns,
    Indexes,
    ForeignKeys,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadDatabaseObjectsRequest {
    pub connection_id: String,
    pub database: String,
    pub table: Option<String>,
    pub kind: DatabaseObjectKind,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseObject {
    pub name: String,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseObjectPage {
    pub objects: Vec<DatabaseObject>,
    pub has_more: bool,
}

pub fn validate_database_name(name: &str) -> AppResult<()> {
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        Err(invalid("database", "数据库或对象名称应为 1—64 个有效字符"))
    } else {
        Ok(())
    }
}

pub fn quote_mysql_identifier(name: &str) -> AppResult<String> {
    validate_database_name(name)?;
    Ok(format!("`{}`", name.replace('`', "``")))
}

#[cfg(test)]
pub fn config() -> DatabaseConnectionConfig {
    DatabaseConnectionConfig {
        schema_version: 1,
        name: "测试 MySQL".into(),
        engine: DatabaseEngine::MySql,
        host: "127.0.0.1".into(),
        port: 3306,
        username: "reader".into(),
        note: String::new(),
        connect_timeout_seconds: 1,
        auto_connect: false,
        visible_databases: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_boundaries_and_connection_strings() {
        let mut value = config();
        for host in [
            "",
            "mysql://host",
            "host/path",
            "user@host",
            "-host",
            "host\n",
            "a..b",
        ] {
            value.host = host.into();
            assert!(value.validate().is_err(), "{host}");
        }
        for host in ["localhost", "db.example.com", "::1", "127.0.0.1"] {
            value.host = host.into();
            assert!(value.validate().is_ok(), "{host}");
        }
        value.visible_databases = vec!["a".into(), "a".into()];
        assert!(value.validate().is_err());
        value.visible_databases.clear();
        value.port = 0;
        assert!(value.validate().is_err());
        value.port = 3306;
        value.connect_timeout_seconds = 61;
        assert!(value.validate().is_err());
        assert!(DatabasePasswordChange::Keep.validate(false).is_err());
        assert!(
            DatabasePasswordChange::Replace("".into())
                .validate(false)
                .is_ok()
        );
        assert!(
            DatabasePasswordChange::Replace("a".repeat(4097))
                .validate(true)
                .is_err()
        );
    }

    #[test]
    fn rejects_unknown_fields_versions_and_engines() {
        let mut value = serde_json::to_value(config()).expect("config");
        value["password"] = "must not enter config".into();
        assert!(serde_json::from_value::<DatabaseConnectionConfig>(value).is_err());
        let mut value = config();
        value.schema_version = 2;
        assert!(value.validate().is_err());
        assert!(serde_json::from_str::<DatabaseEngine>("\"postgresql\"").is_err());
    }
}
