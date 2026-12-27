pub use super::table_domain::*;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseViewHandoff {
    pub connection_id: Option<String>,
    pub database: Option<String>,
    pub tree: Option<DatabaseTreePosition>,
    pub file: Option<DatabaseFilePosition>,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseFilePosition {
    pub task_id: String,
    pub connection_id: String,
    pub database: String,
    pub export: bool,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub structure: bool,
    pub data: bool,
    pub notified: bool,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseTreePosition {
    pub expanded: Vec<String>,
    pub favorites_expanded: bool,
    pub selected: String,
    pub search: String,
}

impl DatabaseViewHandoff {
    pub(crate) fn valid(&self) -> bool {
        self.connection_id.as_ref().is_none_or(|id| uuid::Uuid::try_parse(id).is_ok())
            && self.database.as_ref().is_none_or(|name| self.connection_id.is_some() && !name.contains('\0'))
            && self.tree.as_ref().is_none_or(|tree| tree.expanded.iter().all(|key| !key.is_empty()))
            && self.file.as_ref().is_none_or(|task| {
                validate_id(&task.task_id).is_ok() && validate_id(&task.connection_id).is_ok()
                    && validate_database_name(&task.database).is_ok()
            })
    }
}

pub const MAX_CONNECTIONS: usize = 64;
pub const MAX_ACTIVE_CONNECTIONS: usize = 8;
pub const MAX_PHYSICAL_CONNECTIONS: usize = 16;
pub const MAX_CONNECTION_OPERATIONS: usize = 2;
pub const MAX_REDIS_DATABASES: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseEngine {
    MySql,
    #[serde(rename = "postgresql")]
    PostgreSql,
    #[serde(rename = "sqlite")]
    Sqlite,
    Redis,
    MongoDb,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseTlsMode {
    #[default]
    Disabled,
    Required,
    VerifyCa,
    VerifyIdentity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseSshAuthentication {
    Password,
    PrivateKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseSshConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authentication: DatabaseSshAuthentication,
    pub save_password: bool,
    pub host_key_fingerprint: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseSshCredentials {
    Password {
        password: String,
    },
    PrivateKey {
        private_key: String,
        passphrase: Option<String>,
    },
}
impl std::fmt::Debug for DatabaseSshCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DatabaseSshCredentials([redacted])")
    }
}
impl Drop for DatabaseSshCredentials {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        match self {
            Self::Password { password } => password.zeroize(),
            Self::PrivateKey {
                private_key,
                passphrase,
            } => {
                private_key.zeroize();
                passphrase.zeroize();
            }
        }
    }
}
impl DatabaseSshCredentials {
    pub fn validate(&self, method: DatabaseSshAuthentication) -> AppResult<()> {
        match (self, method) {
            (Self::Password { password }, DatabaseSshAuthentication::Password)
                if password.len() <= 4096 && !password.contains('\0') =>
            {
                Ok(())
            }
            (
                Self::PrivateKey {
                    private_key,
                    passphrase,
                },
                DatabaseSshAuthentication::PrivateKey,
            ) if !private_key.is_empty()
                && private_key.len() <= 65536
                && passphrase
                    .as_ref()
                    .is_none_or(|value| value.len() <= 4096 && !value.contains('\0')) =>
            {
                Ok(())
            }
            _ => Err(invalid("sshCredentials", "SSH 验证信息无效或超过大小限制")),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RedisDeployment {
    #[default]
    Standalone,
    Sentinel,
    Cluster,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RedisAuthentication {
    None,
    Password,
    UsernamePassword,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedisConnectionOptions {
    pub deployment: RedisDeployment,
    pub authentication: RedisAuthentication,
    pub sentinel_master: Option<String>,
    #[serde(default)]
    pub sentinel_use_authentication: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MongoDeployment {
    Standalone,
    ShardCluster,
    ReplicaSet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MongoAuthentication {
    None,
    Password,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoConnectionOptions {
    pub deployment: MongoDeployment,
    pub authentication: MongoAuthentication,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseConnectionConfig {
    pub schema_version: u32,
    pub name: String,
    pub engine: DatabaseEngine,
    #[serde(default)]
    pub postgres_database: Option<String>,
    #[serde(default)]
    pub redis_database: Option<u32>,
    #[serde(default)]
    pub redis: Option<RedisConnectionOptions>,
    #[serde(default)]
    pub mongo_database: Option<String>,
    #[serde(default)]
    pub mongo_auth_database: Option<String>,
    #[serde(default)]
    pub mongo: Option<MongoConnectionOptions>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub note: String,
    pub connect_timeout_seconds: u32,
    pub auto_connect: bool,
    pub visible_databases: Vec<String>,
    #[serde(default)]
    pub database_filter_enabled: Option<bool>,
    #[serde(default)]
    pub ssh: Option<DatabaseSshConfig>,
    #[serde(skip)]
    #[specta(skip)]
    pub(crate) pending_ssh_credentials: Option<DatabaseSshCredentials>,
    #[serde(default)]
    pub ssh_asset_id: Option<String>,
    #[serde(default)]
    pub tls_mode: DatabaseTlsMode,
    #[serde(default)]
    pub tls_ca_certificate: Option<String>,
    #[serde(default)]
    pub sqlite_file_token: Option<String>,
    #[serde(default)]
    pub sqlite_file_name: Option<String>,
    #[serde(default)]
    pub sqlite_read_only: bool,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickSqliteFileRequest {
    pub create_new: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SqliteFileSelection {
    pub token: String,
    pub file_path: String,
    pub file_name: String,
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
    #[serde(default)]
    pub ssh_credentials: Option<DatabaseSshCredentials>,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestDatabaseConnectionRequest {
    pub operation_id: String,
    pub saved_connection_id: Option<String>,
    pub config: DatabaseConnectionConfig,
    pub password: DatabasePasswordChange,
    #[serde(default)]
    pub ssh_credentials: Option<DatabaseSshCredentials>,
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
    pub created_at: Option<String>,
    pub updated_at: String,
    pub latency_ms: Option<u32>,
    pub id: String,
    pub sqlite_file_path: Option<String>,
    pub config: DatabaseConnectionConfig,
    pub has_password: bool,
    pub state: DatabaseConnectionState,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionTestResult {
    pub latency_ms: u32,
    pub ssh_latency_ms: Option<u32>,
    pub database_latency_ms: u32,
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
    pub(super) fn mongo_authentication(&self, has_password: bool) -> MongoAuthentication {
        self.mongo.as_ref().map_or(
            if has_password {
                MongoAuthentication::Password
            } else {
                MongoAuthentication::None
            },
            |options| options.authentication,
        )
    }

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
        if self.engine != DatabaseEngine::Redis && self.redis.is_some() {
            return Err(invalid("redis", "Redis 选项仅适用于 Redis 连接"));
        }
        if self.engine != DatabaseEngine::MongoDb && self.mongo.is_some() {
            return Err(invalid("mongo", "MongoDB 选项仅适用于 MongoDB 连接"));
        }
        if let Some(options) = &self.mongo
            && options.authentication == MongoAuthentication::Password
            && self.username.trim().is_empty()
        {
            return Err(invalid("username", "PASSWORD 验证需要用户名"));
        }
        match self.engine {
            DatabaseEngine::MySql => {
                if self.postgres_database.is_some()
                    || self.redis_database.is_some()
                    || self.mongo_database.is_some()
                    || self.mongo_auth_database.is_some()
                    || self.sqlite_file_token.is_some()
                    || self.sqlite_file_name.is_some()
                    || self.sqlite_read_only
                {
                    return Err(invalid("engine", "MySQL 配置包含其他引擎专属字段"));
                }
                validate_remote_target(self)?;
            }
            DatabaseEngine::PostgreSql => {
                if self.redis_database.is_some()
                    || self.mongo_database.is_some()
                    || self.mongo_auth_database.is_some()
                    || self.sqlite_file_token.is_some()
                    || self.sqlite_file_name.is_some()
                    || self.sqlite_read_only
                {
                    return Err(invalid("engine", "PostgreSQL 配置包含 SQLite 专属字段"));
                }
                let database = self
                    .postgres_database
                    .as_deref()
                    .ok_or_else(|| invalid("postgresDatabase", "请选择 PostgreSQL 数据库"))?;
                validate_database_name(database)
                    .map_err(|_| invalid("postgresDatabase", "PostgreSQL 数据库名称无效"))?;
                validate_remote_target(self)?;
            }
            DatabaseEngine::Sqlite => {
                if self.postgres_database.is_some()
                    || self.redis_database.is_some()
                    || self.mongo_database.is_some()
                    || self.mongo_auth_database.is_some()
                    || !self.host.is_empty()
                    || self.port != 0
                    || !self.username.is_empty()
                    || self.ssh_asset_id.is_some()
                    || self.tls_mode != DatabaseTlsMode::Disabled
                    || self.tls_ca_certificate.is_some()
                {
                    return Err(invalid("engine", "SQLite 配置包含无关的远程连接字段"));
                }
                let token = self
                    .sqlite_file_token
                    .as_deref()
                    .ok_or_else(|| invalid("sqliteFileToken", "请选择 SQLite 数据库文件"))?;
                uuid::Uuid::parse_str(token)
                    .map_err(|_| invalid("sqliteFileToken", "SQLite 文件授权标识无效"))?;
                let file_name = self
                    .sqlite_file_name
                    .as_deref()
                    .ok_or_else(|| invalid("sqliteFileName", "SQLite 文件名缺失"))?;
                if file_name.trim().is_empty()
                    || file_name.len() > 255
                    || file_name.chars().any(char::is_control)
                {
                    return Err(invalid("sqliteFileName", "SQLite 文件名无效"));
                }
            }
            DatabaseEngine::Redis => {
                if self.postgres_database.is_some()
                    || self.mongo_database.is_some()
                    || self.mongo_auth_database.is_some()
                    || self.sqlite_file_token.is_some()
                    || self.sqlite_file_name.is_some()
                    || self.sqlite_read_only
                {
                    return Err(invalid("engine", "Redis 配置包含其他引擎专属字段"));
                }
                let database = self.redis_database.unwrap_or_default();
                if database >= MAX_REDIS_DATABASES {
                    return Err(invalid("redisDatabase", "Redis 逻辑库范围应为 0—15"));
                }
                if let Some(options) = &self.redis {
                    if options.deployment == RedisDeployment::Cluster && database != 0 {
                        return Err(invalid("redisDatabase", "Redis 集群只支持逻辑库 0"));
                    }
                    if options.authentication == RedisAuthentication::UsernamePassword
                        && self.username.is_empty()
                    {
                        return Err(invalid("username", "用户名和密码验证需要填写用户名"));
                    }
                    if options.deployment == RedisDeployment::Sentinel {
                        let master = options.sentinel_master.as_deref().unwrap_or_default();
                        if master.is_empty()
                            || master.len() > 128
                            || master.chars().any(char::is_control)
                        {
                            return Err(invalid(
                                "sentinelMaster",
                                "请填写有效的哨兵主节点名称（最多 128 字符）",
                            ));
                        }
                    }
                    if options.deployment != RedisDeployment::Standalone
                        && (self.ssh.is_some() || self.ssh_asset_id.is_some())
                    {
                        return Err(invalid(
                            "ssh",
                            "哨兵和集群需直接访问发现的 Redis 节点，不能使用单目标 SSH 隧道",
                        ));
                    }
                }
                validate_remote_target_with_empty_username(self)?;
            }
            DatabaseEngine::MongoDb => {
                if self.postgres_database.is_some()
                    || self.redis_database.is_some()
                    || self.sqlite_file_token.is_some()
                    || self.sqlite_file_name.is_some()
                    || self.sqlite_read_only
                {
                    return Err(invalid("engine", "MongoDB 配置包含其他引擎专属字段"));
                }
                if let Some(database) = &self.mongo_database {
                    validate_database_name(database)
                        .map_err(|_| invalid("mongoDatabase", "MongoDB 数据库名称无效"))?;
                }
                if let Some(database) = &self.mongo_auth_database {
                    validate_database_name(database)
                        .map_err(|_| invalid("mongoAuthDatabase", "MongoDB 认证数据库名称无效"))?;
                }
                validate_remote_target_with_empty_username(self)?;
            }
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
        if let Some(ssh) = &self.ssh {
            validate_host(&ssh.host)?;
            if ssh.port == 0
                || ssh.username.is_empty()
                || ssh.username.len() > 128
                || ssh.username.chars().any(char::is_control)
                || self.engine == DatabaseEngine::Sqlite
                || self.ssh_asset_id.is_some()
            {
                return Err(invalid("ssh", "SSH 主机、端口或用户名无效"));
            }
            if ssh.host_key_fingerprint.as_ref().is_some_and(|value| {
                !value.starts_with("SHA256:")
                    || value.len() > 128
                    || value.chars().any(char::is_control)
            }) {
                return Err(invalid("ssh", "SSH 主机指纹无效"));
            }
            if let Some(secret) = &self.pending_ssh_credentials {
                secret.validate(ssh.authentication)?;
            }
        }
        if self
            .ssh_asset_id
            .as_ref()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_err())
        {
            return Err(invalid("sshAssetId", "SSH 资产引用无效"));
        }
        if (self.ssh_asset_id.is_some() || self.ssh.is_some())
            && self.tls_mode == DatabaseTlsMode::VerifyIdentity
        {
            return Err(invalid(
                "tlsMode",
                "SSH 转发连接可验证 TLS 证书链；主机名验证请在直连模式使用",
            ));
        }
        if let Some(certificate) = &self.tls_ca_certificate
            && (certificate.len() > 64 * 1024
                || !matches!(
                    self.tls_mode,
                    DatabaseTlsMode::VerifyCa | DatabaseTlsMode::VerifyIdentity
                )
                || !certificate.contains("-----BEGIN CERTIFICATE-----")
                || !certificate.contains("-----END CERTIFICATE-----")
                || certificate.contains('\0'))
        {
            return Err(invalid(
                "tlsCaCertificate",
                "CA 证书须为有效模式下的 PEM 内容，且不超过 64 KiB",
            ));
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
    Schemas,
    Tables,
    Views,
    Functions,
    Collections,
    Columns,
    Indexes,
    ForeignKeys,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadDatabaseObjectsRequest {
    pub connection_id: String,
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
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
    pub total: Option<u32>,
    pub objects: Vec<DatabaseObject>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DatabaseOperation {
    Create {
        database: String,
        character_set: String,
        collation: String,
    },
    Alter {
        database: String,
        character_set: String,
        collation: String,
    },
    Drop {
        database: String,
    },
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseOperationRequest {
    pub connection_id: String,
    pub operation: DatabaseOperation,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecuteDatabaseOperationRequest {
    pub connection_id: String,
    pub operation: DatabaseOperation,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseOperationImpact {
    pub tables: u32,
    pub views: u32,
    pub routines: u32,
    pub events: u32,
    pub triggers: u32,
    pub data_bytes: String,
    pub index_bytes: String,
    pub active_query_tabs: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseOperationPreview {
    pub confirmation_token: String,
    pub sql: String,
    pub target: String,
    pub impact: DatabaseOperationImpact,
    pub current_character_set: Option<String>,
    pub current_collation: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadDatabaseOperationOptionsRequest {
    pub connection_id: String,
    pub database: Option<String>,
    pub character_set: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseOperationOptions {
    pub character_sets: Vec<String>,
    pub collations: Vec<String>,
    pub current_character_set: Option<String>,
    pub current_collation: Option<String>,
    pub impact: Option<DatabaseOperationImpact>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseOperationResult {
    pub database: String,
    pub action: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartDatabaseScriptRequest {
    pub connection_id: String,
    pub database: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartDatabaseExportRequest {
    pub connection_id: String,
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub table: Option<String>,
    pub include_structure: bool,
    pub include_data: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseFileTaskPhase {
    Validating,
    Executing,
    Exporting,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DatabaseFileTaskOutcome {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseFileTaskFrame {
    pub task_id: String,
    pub sequence: u32,
    pub phase: DatabaseFileTaskPhase,
    pub bytes_processed: u64,
    pub total_bytes: Option<u64>,
    pub statements_completed: u32,
    pub statements_total: Option<u32>,
    pub rows_exported: u64,
    pub failed_line: Option<u64>,
    pub partial: bool,
    pub terminal: bool,
    pub outcome: Option<DatabaseFileTaskOutcome>,
    pub error: Option<AppErrorDto>,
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
        postgres_database: None,
        redis_database: None,
        redis: None,
        mongo_database: None,
        mongo_auth_database: None,
        mongo: None,
        host: "127.0.0.1".into(),
        port: 3306,
        username: "reader".into(),
        note: String::new(),
        connect_timeout_seconds: 1,
        auto_connect: false,
        visible_databases: vec![],
        ssh_asset_id: None,
        ssh: None,
        pending_ssh_credentials: None,
        database_filter_enabled: None,
        tls_mode: DatabaseTlsMode::Disabled,
        tls_ca_certificate: None,
        sqlite_file_token: None,
        sqlite_file_name: None,
        sqlite_read_only: false,
    }
}

fn validate_host(host: &str) -> AppResult<()> {
    let valid = host.parse::<std::net::IpAddr>().is_ok()
        || (!host.is_empty()
            && host.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            }));
    if host.len() > 253 || !valid {
        return Err(invalid("ssh.host", "请输入有效的 SSH 主机地址"));
    }
    Ok(())
}

fn validate_remote_target(config: &DatabaseConnectionConfig) -> AppResult<()> {
    validate_remote_target_inner(config, false)
}

fn validate_remote_target_with_empty_username(config: &DatabaseConnectionConfig) -> AppResult<()> {
    validate_remote_target_inner(config, true)
}

fn validate_remote_target_inner(
    config: &DatabaseConnectionConfig,
    allow_empty_username: bool,
) -> AppResult<()> {
    let host = &config.host;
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
    if config.port == 0 {
        return Err(invalid("port", "端口应为 1—65535"));
    }
    if (!allow_empty_username && config.username.is_empty())
        || config.username.chars().count() > 128
        || config.username.chars().any(char::is_control)
    {
        return Err(invalid("username", "用户名应为 1—128 个有效字符"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mongo_legacy_authentication_depends_on_password_not_default_username() {
        let mut config = config();
        config.engine = DatabaseEngine::MongoDb;
        config.username = "root".into();
        assert_eq!(
            config.mongo_authentication(false),
            MongoAuthentication::None
        );
        assert_eq!(
            config.mongo_authentication(true),
            MongoAuthentication::Password
        );
        config.mongo = Some(MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::None,
        });
        assert_eq!(config.mongo_authentication(true), MongoAuthentication::None);
        config.mongo.as_mut().expect("options").authentication = MongoAuthentication::Password;
        assert_eq!(
            config.mongo_authentication(false),
            MongoAuthentication::Password
        );
    }

    #[test]
    fn mongo_options_validate_authentication_engine_and_legacy_defaults() {
        let mut config = config();
        let mut legacy = serde_json::to_value(&config).expect("serialize");
        legacy.as_object_mut().expect("object").remove("mongo");
        assert!(
            serde_json::from_value::<DatabaseConnectionConfig>(legacy)
                .expect("legacy")
                .mongo
                .is_none()
        );
        config.mongo = Some(MongoConnectionOptions {
            deployment: MongoDeployment::ReplicaSet,
            authentication: MongoAuthentication::None,
        });
        assert!(config.validate().is_err());
        config.engine = DatabaseEngine::MongoDb;
        config.username.clear();
        assert!(config.validate().is_ok());
        config.mongo.as_mut().expect("options").authentication = MongoAuthentication::Password;
        assert!(config.validate().is_err());
        config.username = "fixture".into();
        assert!(config.validate().is_ok());
        let mut invalid = serde_json::to_value(&config).expect("serialize");
        invalid["mongo"]["deployment"] = serde_json::json!("unbounded");
        assert!(serde_json::from_value::<DatabaseConnectionConfig>(invalid).is_err());
    }

    #[test]
    fn redis_options_validate_topology_and_authentication() {
        let mut config = config();
        config.engine = DatabaseEngine::Redis;
        config.username.clear();
        config.redis = Some(RedisConnectionOptions {
            deployment: RedisDeployment::Standalone,
            authentication: RedisAuthentication::None,
            sentinel_master: None,
            sentinel_use_authentication: false,
        });
        assert!(config.validate().is_ok());
        config.redis.as_mut().expect("options").authentication =
            RedisAuthentication::UsernamePassword;
        assert!(config.validate().is_err());
        config.username = "default".into();
        assert!(config.validate().is_ok());
        config.redis.as_mut().expect("options").deployment = RedisDeployment::Sentinel;
        assert!(config.validate().is_err());
        config.redis.as_mut().expect("options").sentinel_master = Some("mymaster".into());
        assert!(config.validate().is_ok());
        config.redis.as_mut().expect("options").deployment = RedisDeployment::Cluster;
        config.redis_database = Some(1);
        assert!(config.validate().is_err());
        config.redis_database = Some(0);
        assert!(config.validate().is_ok());
        config.engine = DatabaseEngine::MySql;
        assert!(config.validate().is_err());
    }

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
        assert_eq!(
            serde_json::from_str::<DatabaseEngine>("\"postgresql\"").expect("postgres engine"),
            DatabaseEngine::PostgreSql
        );
    }

    #[test]
    fn legacy_config_defaults_to_direct_non_tls_and_ssh_tls_boundaries_validate() {
        let mut value = serde_json::to_value(config()).expect("config");
        let object = value.as_object_mut().expect("object");
        object.remove("sshAssetId");
        object.remove("tlsMode");
        object.remove("tlsCaCertificate");
        let legacy: DatabaseConnectionConfig =
            serde_json::from_value(value).expect("legacy config");
        assert_eq!(legacy.ssh_asset_id, None);
        assert_eq!(legacy.tls_mode, DatabaseTlsMode::Disabled);
        assert_eq!(legacy.tls_ca_certificate, None);

        let mut value = config();
        value.ssh_asset_id = Some("not-a-uuid".into());
        assert!(value.validate().is_err());
        value.ssh_asset_id = Some(uuid::Uuid::new_v4().to_string());
        value.tls_mode = DatabaseTlsMode::VerifyIdentity;
        assert!(value.validate().is_err());
        value.tls_mode = DatabaseTlsMode::VerifyCa;
        value.tls_ca_certificate =
            Some("-----BEGIN CERTIFICATE-----bad-----END CERTIFICATE-----".into());
        assert!(value.validate().is_ok());
        value.tls_mode = DatabaseTlsMode::Disabled;
        assert!(value.validate().is_err());
        value.tls_ca_certificate =
            Some("-----BEGIN CERTIFICATE-----".to_owned() + &"x".repeat(65 * 1024));
        assert!(value.validate().is_err());
    }
}
