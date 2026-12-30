use http::{Uri, uri::Authority};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_VECTOR_SECRET_BYTES: usize = 16 * 1024;
const MAX_NAME_CHARS: usize = 80;
const MAX_HOST_CHARS: usize = 253;
const MAX_IDENTIFIER_CHARS: usize = 255;
const MAX_COLLECTION_PREFIX_CHARS: usize = 64;
const MAX_TOPOLOGY_VALUE: u16 = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum VectorDatabaseEngine {
    #[serde(rename = "postgresql")]
    PostgreSql,
    Qdrant,
    Milvus,
    Weaviate,
    Elasticsearch,
}

impl VectorDatabaseEngine {
    pub const ALL: [Self; 5] = [
        Self::PostgreSql,
        Self::Qdrant,
        Self::Milvus,
        Self::Weaviate,
        Self::Elasticsearch,
    ];

    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::PostgreSql => "postgresql",
            Self::Qdrant => "qdrant",
            Self::Milvus => "milvus",
            Self::Weaviate => "weaviate",
            Self::Elasticsearch => "elasticsearch",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "postgresql" => Some(Self::PostgreSql),
            "qdrant" => Some(Self::Qdrant),
            "milvus" => Some(Self::Milvus),
            "weaviate" => Some(Self::Weaviate),
            "elasticsearch" => Some(Self::Elasticsearch),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PostgreSqlSslMode {
    Disable,
    Prefer,
    Require,
    VerifyFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WeaviateSchema {
    Http,
    Https,
}

impl WeaviateSchema {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum VectorDatabaseConnection {
    #[serde(rename = "postgresql")]
    PostgreSql {
        host: String,
        port: u16,
        database: String,
        username: String,
        ssl_mode: PostgreSqlSslMode,
    },
    Qdrant {
        host: String,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        use_tls: bool,
        #[serde(default)]
        collection_prefix: String,
        #[serde(default)]
        shard_number: Option<u16>,
        #[serde(default)]
        replication_factor: Option<u16>,
    },
    Milvus {
        address: String,
        #[serde(default)]
        database: String,
        #[serde(default)]
        username: String,
        #[serde(default)]
        collection_name: String,
        #[serde(default)]
        shards_num: Option<u16>,
        #[serde(default)]
        replica_number: Option<u16>,
    },
    Weaviate {
        host: String,
        #[serde(default)]
        grpc_address: String,
        #[serde(default)]
        schema: Option<WeaviateSchema>,
        #[serde(default)]
        collection_prefix: String,
        #[serde(default)]
        desire_shard_count: Option<u16>,
        #[serde(default)]
        replication_factor: Option<u16>,
    },
    Elasticsearch {
        addr: String,
        #[serde(default)]
        username: String,
        #[serde(default)]
        index_name: String,
        #[serde(default)]
        number_of_shards: Option<u16>,
        #[serde(default)]
        number_of_replicas: Option<u16>,
    },
}

impl VectorDatabaseConnection {
    pub fn engine(&self) -> VectorDatabaseEngine {
        match self {
            Self::PostgreSql { .. } => VectorDatabaseEngine::PostgreSql,
            Self::Qdrant { .. } => VectorDatabaseEngine::Qdrant,
            Self::Milvus { .. } => VectorDatabaseEngine::Milvus,
            Self::Weaviate { .. } => VectorDatabaseEngine::Weaviate,
            Self::Elasticsearch { .. } => VectorDatabaseEngine::Elasticsearch,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum VectorSecretChange {
    Unchanged,
    Replace { value: String },
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum VectorDatabaseTestStatus {
    Untested,
    Healthy,
    Warning,
    Failed,
}

impl VectorDatabaseTestStatus {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Untested => "untested",
            Self::Healthy => "healthy",
            Self::Warning => "warning",
            Self::Failed => "failed",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "untested" => Some(Self::Untested),
            "healthy" => Some(Self::Healthy),
            "warning" => Some(Self::Warning),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorDatabaseTestDetails {
    pub warnings: Vec<String>,
    pub pgvector_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VectorDatabaseConfig {
    pub engine: VectorDatabaseEngine,
    pub name: String,
    pub connection: VectorDatabaseConnection,
    pub has_secret: bool,
    pub test_status: VectorDatabaseTestStatus,
    pub last_tested_at: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub last_result_code: Option<String>,
    pub last_result_message: Option<String>,
    pub test_details: VectorDatabaseTestDetails,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VectorDatabaseSettings {
    pub default_engine: Option<VectorDatabaseEngine>,
    pub configs: Vec<VectorDatabaseConfig>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveVectorDatabaseConfigRequest {
    pub name: String,
    pub connection: VectorDatabaseConnection,
    pub secret_change: VectorSecretChange,
    pub test_receipt: Option<String>,
    #[serde(default)]
    pub make_default: bool,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestVectorDatabaseConnectionRequest {
    pub connection: VectorDatabaseConnection,
    pub secret_change: VectorSecretChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorDatabaseEngineRequest {
    pub engine: VectorDatabaseEngine,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RevealedVectorDatabaseSecret {
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VectorDatabaseTestResult {
    pub engine: VectorDatabaseEngine,
    pub status: VectorDatabaseTestStatus,
    pub latency_ms: u64,
    pub tested_at: String,
    pub code: String,
    pub message: String,
    pub warnings: Vec<String>,
    pub pgvector_version: Option<String>,
    pub receipt_id: String,
}

impl VectorDatabaseTestResult {
    pub fn details(&self) -> VectorDatabaseTestDetails {
        VectorDatabaseTestDetails {
            warnings: self.warnings.clone(),
            pgvector_version: self.pgvector_version.clone(),
        }
    }
}

pub fn normalize_name(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > MAX_NAME_CHARS {
        return Err(field_error(
            "vector_database.invalid_name",
            "配置名称必须为 1 到 80 个字符",
            "name",
        ));
    }
    reject_controls(value, "name")?;
    Ok(value.to_owned())
}

pub fn normalize_connection(
    connection: VectorDatabaseConnection,
) -> AppResult<VectorDatabaseConnection> {
    match connection {
        VectorDatabaseConnection::PostgreSql {
            host,
            port,
            database,
            username,
            ssl_mode,
        } => Ok(VectorDatabaseConnection::PostgreSql {
            host: normalize_host(&host, "connection.host")?,
            port: validate_port(port, "connection.port")?,
            database: normalize_required(&database, MAX_IDENTIFIER_CHARS, "connection.database")?,
            username: normalize_required(&username, MAX_IDENTIFIER_CHARS, "connection.username")?,
            ssl_mode,
        }),
        VectorDatabaseConnection::Qdrant {
            host,
            port,
            use_tls,
            collection_prefix,
            shard_number,
            replication_factor,
        } => Ok(VectorDatabaseConnection::Qdrant {
            host: normalize_host(&host, "connection.host")?,
            port: port
                .map(|value| validate_port(value, "connection.port"))
                .transpose()?,
            use_tls,
            collection_prefix: normalize_collection_prefix(&collection_prefix)?,
            shard_number: shard_number
                .map(|value| validate_topology(value, "connection.shardNumber"))
                .transpose()?,
            replication_factor: replication_factor
                .map(|value| validate_topology(value, "connection.replicationFactor"))
                .transpose()?,
        }),
        VectorDatabaseConnection::Milvus {
            address,
            database,
            username,
            collection_name,
            shards_num,
            replica_number,
        } => Ok(VectorDatabaseConnection::Milvus {
            address: normalize_milvus_address(&address)?,
            database: normalize_optional(&database, MAX_IDENTIFIER_CHARS, "connection.database")?,
            username: normalize_optional(&username, MAX_IDENTIFIER_CHARS, "connection.username")?,
            collection_name: normalize_milvus_collection(&collection_name)?,
            shards_num: shards_num
                .map(|value| validate_topology(value, "connection.shardsNum"))
                .transpose()?,
            replica_number: replica_number
                .map(|value| validate_topology(value, "connection.replicaNumber"))
                .transpose()?,
        }),
        VectorDatabaseConnection::Weaviate {
            host,
            grpc_address,
            schema,
            collection_prefix,
            desire_shard_count,
            replication_factor,
        } => Ok(VectorDatabaseConnection::Weaviate {
            host: normalize_weaviate_host(&host)?,
            grpc_address: normalize_grpc_address(&grpc_address)?,
            schema,
            collection_prefix: normalize_collection_prefix(&collection_prefix)?,
            desire_shard_count: desire_shard_count
                .map(|value| validate_topology(value, "connection.desireShardCount"))
                .transpose()?,
            replication_factor: replication_factor
                .map(|value| validate_topology(value, "connection.replicationFactor"))
                .transpose()?,
        }),
        VectorDatabaseConnection::Elasticsearch {
            addr,
            username,
            index_name,
            number_of_shards,
            number_of_replicas,
        } => Ok(VectorDatabaseConnection::Elasticsearch {
            addr: normalize_elasticsearch_address(&addr)?,
            username: normalize_optional(&username, MAX_IDENTIFIER_CHARS, "connection.username")?,
            index_name: normalize_elasticsearch_index(&index_name)?,
            number_of_shards: number_of_shards
                .map(|value| validate_topology(value, "connection.numberOfShards"))
                .transpose()?,
            number_of_replicas: number_of_replicas
                .map(|value| validate_replica_count(value, "connection.numberOfReplicas"))
                .transpose()?,
        }),
    }
}

pub fn validate_secret(secret: Option<&str>) -> AppResult<()> {
    if secret.is_some_and(|value| value.len() > MAX_VECTOR_SECRET_BYTES) {
        return Err(field_error(
            "vector_database.secret_too_large",
            "密码或 API Key 超过允许长度",
            "secretChange",
        ));
    }
    Ok(())
}

pub fn validate_credentials(
    _connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> AppResult<()> {
    validate_secret(secret)
}

fn normalize_host(value: &str, field: &'static str) -> AppResult<String> {
    let value = value.trim().trim_matches(['[', ']']);
    if value.is_empty()
        || value.chars().count() > MAX_HOST_CHARS
        || value.contains("://")
        || value.contains(['/', '@', '?', '#'])
        || value.chars().any(char::is_whitespace)
    {
        return Err(field_error(
            "vector_database.invalid_host",
            "主机必须是有效的主机名或 IP 地址，且不能包含协议、路径或凭证",
            field,
        ));
    }
    reject_controls(value, field)?;
    Ok(value.to_owned())
}

fn normalize_milvus_address(value: &str) -> AppResult<String> {
    normalize_http_origin(
        value,
        "connection.address",
        "Milvus 地址必须是有效的 HTTP(S) 地址",
        "Milvus 地址只能包含 HTTP(S) 协议、主机和端口",
    )
}

fn normalize_elasticsearch_address(value: &str) -> AppResult<String> {
    normalize_http_origin(
        value,
        "connection.addr",
        "Elasticsearch 地址必须是有效的 HTTP(S) 地址",
        "Elasticsearch 地址只能包含 HTTP(S) 协议、主机和端口",
    )
}

fn normalize_http_origin(
    value: &str,
    field: &'static str,
    parse_message: &'static str,
    shape_message: &'static str,
) -> AppResult<String> {
    let value = value.trim().trim_end_matches('/');
    let uri = value
        .parse::<Uri>()
        .map_err(|_| field_error("vector_database.invalid_address", parse_message, field))?;
    let valid_scheme = matches!(uri.scheme_str(), Some("http" | "https"));
    let valid_authority = uri
        .authority()
        .is_some_and(|authority| !authority.as_str().contains('@'));
    if !valid_scheme
        || !valid_authority
        || uri.path() != "/"
        || uri.query().is_some()
        || value.len() > 2_048
    {
        return Err(field_error(
            "vector_database.invalid_address",
            shape_message,
            field,
        ));
    }
    Ok(value.to_owned())
}

fn normalize_weaviate_host(value: &str) -> AppResult<String> {
    normalize_authority(
        value,
        false,
        "connection.host",
        "Weaviate 主机必须是有效的主机名或 IP 地址，可包含端口",
    )
}

fn normalize_grpc_address(value: &str) -> AppResult<String> {
    if value.trim().is_empty() {
        return Ok(String::new());
    }
    normalize_authority(
        value,
        true,
        "connection.grpcAddress",
        "Weaviate gRPC 地址必须是包含端口的主机名或 IP 地址",
    )
}

fn normalize_authority(
    value: &str,
    require_port: bool,
    field: &'static str,
    message: &'static str,
) -> AppResult<String> {
    let value = value.trim();
    let authority = value
        .parse::<Authority>()
        .map_err(|_| field_error("vector_database.invalid_address", message, field))?;
    let port = authority.port_u16();
    let invalid_port = authority.port().is_some() && port.is_none_or(|value| value == 0);
    if value.is_empty()
        || value.len() > 2_048
        || value.contains('@')
        || authority.host().is_empty()
        || invalid_port
        || (require_port && port.is_none())
    {
        return Err(field_error(
            "vector_database.invalid_address",
            message,
            field,
        ));
    }
    Ok(value.to_owned())
}

fn normalize_collection_prefix(value: &str) -> AppResult<String> {
    if value.trim().is_empty() {
        return Ok(String::new());
    }
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_COLLECTION_PREFIX_CHARS
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
    {
        return Err(field_error(
            "vector_database.invalid_collection_prefix",
            "Collection 前缀只能包含字母、数字、下划线和连字符",
            "connection.collectionPrefix",
        ));
    }
    Ok(value.to_owned())
}

fn normalize_elasticsearch_index(value: &str) -> AppResult<String> {
    if value.trim().is_empty() {
        return Ok(String::new());
    }
    let value = value.trim();
    let invalid_start = value.starts_with(['-', '_', '+']);
    let invalid_character = value.chars().any(|character| {
        character.is_control()
            || character.is_whitespace()
            || character.is_uppercase()
            || matches!(
                character,
                '\\' | '/' | '*' | '?' | '"' | '<' | '>' | '|' | ',' | '#' | ':'
            )
    });
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_CHARS
        || matches!(value, "." | "..")
        || invalid_start
        || invalid_character
    {
        return Err(field_error(
            "vector_database.invalid_index_name",
            "索引名称必须为不超过 255 字节的小写名称，且不能包含 Elasticsearch 保留字符",
            "connection.indexName",
        ));
    }
    Ok(value.to_owned())
}

fn normalize_milvus_collection(value: &str) -> AppResult<String> {
    if value.trim().is_empty() {
        return Ok(String::new());
    }
    let value = value.trim();
    let mut characters = value.chars();
    let starts_valid = characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_');
    if !starts_valid
        || value.chars().count() > MAX_IDENTIFIER_CHARS
        || !characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(field_error(
            "vector_database.invalid_collection_name",
            "Milvus Collection 名称必须以字母或下划线开头，且只能包含字母、数字和下划线",
            "connection.collectionName",
        ));
    }
    Ok(value.to_owned())
}

fn normalize_required(value: &str, max: usize, field: &'static str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(field_error(
            "vector_database.invalid_field",
            "该字段不能为空或超过允许长度",
            field,
        ));
    }
    reject_controls(value, field)?;
    Ok(value.to_owned())
}

fn normalize_optional(value: &str, max: usize, field: &'static str) -> AppResult<String> {
    let value = value.trim();
    if value.chars().count() > max {
        return Err(field_error(
            "vector_database.invalid_field",
            "该字段超过允许长度",
            field,
        ));
    }
    reject_controls(value, field)?;
    Ok(value.to_owned())
}

fn validate_port(value: u16, field: &'static str) -> AppResult<u16> {
    if value == 0 {
        return Err(field_error(
            "vector_database.invalid_port",
            "端口必须在 1 到 65535 之间",
            field,
        ));
    }
    Ok(value)
}

fn validate_topology(value: u16, field: &'static str) -> AppResult<u16> {
    if !(1..=MAX_TOPOLOGY_VALUE).contains(&value) {
        return Err(field_error(
            "vector_database.invalid_topology_value",
            "分片或副本数必须在 1 到 1024 之间",
            field,
        ));
    }
    Ok(value)
}

fn validate_replica_count(value: u16, field: &'static str) -> AppResult<u16> {
    if value > MAX_TOPOLOGY_VALUE {
        return Err(field_error(
            "vector_database.invalid_topology_value",
            "副本数必须在 0 到 1024 之间",
            field,
        ));
    }
    Ok(value)
}

fn reject_controls(value: &str, field: &'static str) -> AppResult<()> {
    if value.chars().any(char::is_control) {
        return Err(field_error(
            "vector_database.invalid_control_character",
            "字段不能包含控制字符",
            field,
        ));
    }
    Ok(())
}

fn field_error(code: &'static str, message: &'static str, field: &'static str) -> AppErrorDto {
    AppErrorDto::new(code, message).with_field(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_only_connections_accept_omitted_optional_fields() {
        for input in [
            r#"{"type":"qdrant","host":"localhost"}"#,
            r#"{"type":"milvus","address":"http://localhost:19530"}"#,
            r#"{"type":"weaviate","host":"localhost:8080"}"#,
            r#"{"type":"elasticsearch","addr":"http://localhost:9200"}"#,
        ] {
            let connection = serde_json::from_str(input).expect("host-only contract");
            let connection = normalize_connection(connection).expect("optional fields allowed");
            assert!(validate_credentials(&connection, None).is_ok());
            assert!(validate_credentials(&connection, Some("optional-secret")).is_ok());
            let stored = serde_json::to_string(&connection).expect("serialize");
            assert_eq!(
                connection,
                serde_json::from_str(&stored).expect("round trip")
            );
        }
    }

    #[test]
    fn existing_connection_values_round_trip_without_changes() {
        for input in [
            r#"{"type":"qdrant","host":"localhost","port":6334,"useTls":true,"collectionPrefix":"existing","shardNumber":3,"replicationFactor":2}"#,
            r#"{"type":"milvus","address":"https://localhost:19530","database":"existing","username":"saved-user","collectionName":"existing","shardsNum":3,"replicaNumber":2}"#,
            r#"{"type":"weaviate","host":"localhost:8080","grpcAddress":"localhost:50051","schema":"https","collectionPrefix":"existing","desireShardCount":3,"replicationFactor":2}"#,
            r#"{"type":"elasticsearch","addr":"https://localhost:9200","username":"saved-user","indexName":"existing","numberOfShards":3,"numberOfReplicas":0}"#,
        ] {
            let connection = serde_json::from_str(input).expect("existing contract");
            let normalized = normalize_connection(connection).expect("existing values");
            assert_eq!(
                serde_json::to_value(normalized).expect("serialize"),
                serde_json::from_str::<serde_json::Value>(input).expect("original values"),
            );
        }
    }

    #[test]
    fn rejects_schemes_in_host_fields() {
        let error = normalize_connection(VectorDatabaseConnection::Qdrant {
            host: "https://example.com".into(),
            port: Some(6333),
            use_tls: true,
            collection_prefix: "knowledge".into(),
            shard_number: Some(1),
            replication_factor: Some(1),
        })
        .expect_err("scheme must be rejected");
        assert_eq!(error.code, "vector_database.invalid_host");
    }

    #[test]
    fn milvus_credentials_are_optional() {
        let connection = VectorDatabaseConnection::Milvus {
            address: "http://127.0.0.1:19530".into(),
            database: "_default".into(),
            username: "root".into(),
            collection_name: "knowledge_base".into(),
            shards_num: Some(1),
            replica_number: Some(1),
        };
        assert!(validate_credentials(&connection, None).is_ok());
        assert!(validate_credentials(&connection, Some("Milvus")).is_ok());
    }

    #[test]
    fn accepts_origin_only_milvus_address() {
        let normalized = normalize_connection(VectorDatabaseConnection::Milvus {
            address: "https://milvus.example.com:19530/".into(),
            database: "_default".into(),
            username: String::new(),
            collection_name: "knowledge_base".into(),
            shards_num: Some(1),
            replica_number: Some(1),
        })
        .expect("valid address");
        match normalized {
            VectorDatabaseConnection::Milvus { address, .. } => {
                assert_eq!(address, "https://milvus.example.com:19530")
            }
            _ => panic!("unexpected engine"),
        }
    }

    #[test]
    fn normalizes_weaviate_authorities_and_rejects_grpc_without_port() {
        let normalized = normalize_connection(VectorDatabaseConnection::Weaviate {
            host: "localhost:8080".into(),
            grpc_address: "localhost:50051".into(),
            schema: Some(WeaviateSchema::Http),
            collection_prefix: "knowledge".into(),
            desire_shard_count: Some(1),
            replication_factor: Some(1),
        })
        .expect("valid Weaviate configuration");
        assert!(matches!(
            normalized,
            VectorDatabaseConnection::Weaviate { .. }
        ));

        let error = normalize_connection(VectorDatabaseConnection::Weaviate {
            host: "localhost:8080".into(),
            grpc_address: "localhost".into(),
            schema: Some(WeaviateSchema::Http),
            collection_prefix: "knowledge".into(),
            desire_shard_count: Some(1),
            replication_factor: Some(1),
        })
        .expect_err("gRPC port is required");
        assert_eq!(error.field.as_deref(), Some("connection.grpcAddress"));
    }

    #[test]
    fn validates_elasticsearch_index_and_optional_credentials() {
        let connection = VectorDatabaseConnection::Elasticsearch {
            addr: "http://127.0.0.1:9200".into(),
            username: "elastic".into(),
            index_name: "developer_toolbox_knowledge".into(),
            number_of_shards: Some(1),
            number_of_replicas: Some(0),
        };
        assert!(normalize_connection(connection.clone()).is_ok());
        assert!(validate_credentials(&connection, None).is_ok());
        assert!(validate_credentials(&connection, Some("password")).is_ok());

        let mut invalid = connection;
        if let VectorDatabaseConnection::Elasticsearch { index_name, .. } = &mut invalid {
            *index_name = "Invalid Index".into();
        }
        assert_eq!(
            normalize_connection(invalid)
                .expect_err("invalid index")
                .code,
            "vector_database.invalid_index_name"
        );
    }
}
