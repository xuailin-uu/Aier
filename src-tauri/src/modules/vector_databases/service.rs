use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures::StreamExt;
use parking_lot::Mutex;
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgConnectOptions, PgConnection, PgSslMode};
use sqlx::{Connection, Row};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::vector_database_repository::VectorDatabaseRepository;
use crate::modules::vector_databases::domain::{
    PostgreSqlSslMode, RevealedVectorDatabaseSecret, SaveVectorDatabaseConfigRequest,
    TestVectorDatabaseConnectionRequest, VectorDatabaseConfig, VectorDatabaseConnection,
    VectorDatabaseEngine, VectorDatabaseSettings, VectorDatabaseTestResult,
    VectorDatabaseTestStatus, VectorSecretChange, normalize_connection, normalize_name,
    validate_credentials,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(8);
const RECEIPT_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_TEST_RECEIPTS: usize = 6;
const MAX_TEST_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone)]
struct TestReceipt {
    id: String,
    engine: VectorDatabaseEngine,
    fingerprint: [u8; 32],
    result: VectorDatabaseTestResult,
    expires_at: Instant,
}

struct TestOutcome {
    status: VectorDatabaseTestStatus,
    code: &'static str,
    message: &'static str,
    warnings: Vec<String>,
    pgvector_version: Option<String>,
}

enum PgVectorProbe {
    Present(String),
    Missing,
    Unknown,
}

impl TestOutcome {
    fn healthy() -> Self {
        Self {
            status: VectorDatabaseTestStatus::Healthy,
            code: "vector_database.connection_healthy",
            message: "连接成功",
            warnings: Vec::new(),
            pgvector_version: None,
        }
    }

    fn failed(code: &'static str, message: &'static str) -> Self {
        Self {
            status: VectorDatabaseTestStatus::Failed,
            code,
            message,
            warnings: Vec::new(),
            pgvector_version: None,
        }
    }

    fn finalize_warning_status(&mut self) {
        if self.status == VectorDatabaseTestStatus::Healthy && !self.warnings.is_empty() {
            self.status = VectorDatabaseTestStatus::Warning;
            self.code = "vector_database.connection_warning";
            self.message = "连接成功，但存在需要注意的配置";
        }
    }
}

pub struct VectorDatabaseService {
    repository: VectorDatabaseRepository,
    client: Client,
    test_slots: Arc<Semaphore>,
    config_mutations: AsyncMutex<()>,
    receipts: Mutex<VecDeque<TestReceipt>>,
}

impl VectorDatabaseService {
    pub fn new(repository: VectorDatabaseRepository) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .user_agent("tools-desktop/0.1")
            .build()
            .map_err(|_| {
                AppErrorDto::new(
                    "vector_database.client_initialization_failed",
                    "无法初始化向量数据库连接客户端",
                )
            })?;
        Ok(Self {
            repository,
            client,
            test_slots: Arc::new(Semaphore::new(2)),
            config_mutations: AsyncMutex::new(()),
            receipts: Mutex::new(VecDeque::with_capacity(MAX_TEST_RECEIPTS)),
        })
    }

    pub async fn get_settings(&self) -> AppResult<VectorDatabaseSettings> {
        self.repository.get_settings().await
    }

    pub async fn save_config(
        &self,
        request: SaveVectorDatabaseConfigRequest,
    ) -> AppResult<VectorDatabaseConfig> {
        let _mutation = self.config_mutations.lock().await;
        let name = normalize_name(&request.name)?;
        let connection = normalize_connection(request.connection)?;
        let engine = connection.engine();
        let secret = self.resolve_secret(engine, request.secret_change).await?;
        let secret_value = secret.as_ref().map(|value| value.as_str());
        validate_credentials(&connection, secret_value)?;
        let fingerprint = connection_fingerprint(&connection, secret_value)?;
        let test_result = request
            .test_receipt
            .as_deref()
            .and_then(|receipt| self.consume_receipt(receipt, engine, fingerprint));
        self.repository
            .save_config_with_default(
                &name,
                &connection,
                secret_value,
                test_result.as_ref(),
                request.make_default,
            )
            .await
    }

    pub async fn test_connection(
        &self,
        request: TestVectorDatabaseConnectionRequest,
    ) -> AppResult<VectorDatabaseTestResult> {
        let connection = normalize_connection(request.connection)?;
        let engine = connection.engine();
        let secret = self.resolve_secret(engine, request.secret_change).await?;
        let secret_value = secret.as_ref().map(|value| value.as_str());
        validate_credentials(&connection, secret_value)?;
        let started = Instant::now();
        let operation = async {
            let _permit = self.test_slots.acquire().await.map_err(|_| {
                AppErrorDto::new(
                    "vector_database.test_unavailable",
                    "向量数据库连接测试暂不可用",
                )
            })?;
            Ok::<TestOutcome, AppErrorDto>(match &connection {
                VectorDatabaseConnection::PostgreSql { .. } => {
                    test_postgresql(&connection, secret_value).await
                }
                VectorDatabaseConnection::Qdrant { .. } => {
                    test_qdrant(&self.client, &connection, secret_value).await
                }
                VectorDatabaseConnection::Milvus { .. } => {
                    test_milvus(&self.client, &connection, secret_value).await
                }
                VectorDatabaseConnection::Weaviate { .. } => {
                    test_weaviate(&self.client, &connection, secret_value).await
                }
                VectorDatabaseConnection::Elasticsearch { .. } => {
                    test_elasticsearch(&self.client, &connection, secret_value).await
                }
            })
        };
        let outcome = match tokio::time::timeout(TEST_TIMEOUT, operation).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => return Err(error),
            Err(_) => TestOutcome::failed(
                "vector_database.connection_timeout",
                "连接测试超时，请检查地址和网络状态",
            ),
        };
        let fingerprint = connection_fingerprint(&connection, secret_value)?;
        let receipt_id = uuid::Uuid::new_v4().to_string();
        let result = VectorDatabaseTestResult {
            engine,
            status: outcome.status,
            latency_ms: elapsed_millis(started),
            tested_at: Utc::now().to_rfc3339(),
            code: outcome.code.into(),
            message: outcome.message.into(),
            warnings: outcome.warnings,
            pgvector_version: outcome.pgvector_version,
            receipt_id: receipt_id.clone(),
        };
        {
            let _mutation = self.config_mutations.lock().await;
            self.repository
                .record_test_if_matching(&connection, secret_value, &result)
                .await?;
        }
        self.insert_receipt(TestReceipt {
            id: receipt_id,
            engine,
            fingerprint,
            result: result.clone(),
            expires_at: Instant::now() + RECEIPT_TTL,
        });
        Ok(result)
    }

    pub async fn reveal_secret(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<RevealedVectorDatabaseSecret> {
        let secret = self.repository.secret(engine).await?.ok_or_else(|| {
            AppErrorDto::new(
                "vector_database.secret_not_configured",
                "该向量数据库尚未保存密码或 API Key",
            )
        })?;
        Ok(RevealedVectorDatabaseSecret {
            secret: secret.to_string(),
        })
    }

    pub async fn set_default(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<VectorDatabaseSettings> {
        let _mutation = self.config_mutations.lock().await;
        self.repository.set_default(engine).await
    }

    pub async fn delete_config(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<VectorDatabaseSettings> {
        let _mutation = self.config_mutations.lock().await;
        self.receipts
            .lock()
            .retain(|receipt| receipt.engine != engine);
        self.repository.delete_config(engine).await
    }

    async fn resolve_secret(
        &self,
        engine: VectorDatabaseEngine,
        change: VectorSecretChange,
    ) -> AppResult<Option<Zeroizing<String>>> {
        match change {
            VectorSecretChange::Unchanged => self.repository.secret(engine).await,
            VectorSecretChange::Replace { value } if value.is_empty() => Ok(None),
            VectorSecretChange::Replace { value } => Ok(Some(Zeroizing::new(value))),
            VectorSecretChange::Clear => Ok(None),
        }
    }

    fn insert_receipt(&self, receipt: TestReceipt) {
        let now = Instant::now();
        let mut receipts = self.receipts.lock();
        receipts.retain(|entry| entry.expires_at > now);
        if receipts.len() == MAX_TEST_RECEIPTS {
            receipts.pop_front();
        }
        receipts.push_back(receipt);
    }

    fn consume_receipt(
        &self,
        id: &str,
        engine: VectorDatabaseEngine,
        fingerprint: [u8; 32],
    ) -> Option<VectorDatabaseTestResult> {
        let now = Instant::now();
        let mut receipts = self.receipts.lock();
        receipts.retain(|entry| entry.expires_at > now);
        let index = receipts.iter().position(|entry| entry.id == id)?;
        let receipt = receipts.remove(index)?;
        (receipt.engine == engine && receipt.fingerprint == fingerprint).then_some(receipt.result)
    }
}

async fn test_postgresql(
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> TestOutcome {
    let VectorDatabaseConnection::PostgreSql {
        host,
        port,
        database,
        username,
        ssl_mode,
    } = connection
    else {
        return TestOutcome::failed(
            "vector_database.invalid_connection",
            "PostgreSQL 连接配置无效",
        );
    };
    let mut options = PgConnectOptions::new()
        .host(host)
        .port(*port)
        .database(database)
        .username(username)
        .ssl_mode(postgresql_ssl_mode(*ssl_mode));
    if let Some(password) = secret {
        options = options.password(password);
    }
    let mut connection = match PgConnection::connect_with(&options).await {
        Ok(connection) => connection,
        Err(_) => {
            return TestOutcome::failed(
                "vector_database.postgresql_connection_failed",
                "无法连接 PostgreSQL，请检查网络、SSL 和凭证",
            );
        }
    };
    if sqlx::query("SELECT 1")
        .execute(&mut connection)
        .await
        .is_err()
    {
        let _ = connection.close().await;
        return TestOutcome::failed(
            "vector_database.postgresql_query_failed",
            "PostgreSQL 已连接，但无法执行只读测试查询",
        );
    }
    let extension =
        match sqlx::query("SELECT extversion FROM pg_extension WHERE extname = 'vector'")
            .fetch_optional(&mut connection)
            .await
        {
            Ok(Some(row)) => row
                .try_get::<String, _>("extversion")
                .map(PgVectorProbe::Present)
                .unwrap_or(PgVectorProbe::Unknown),
            Ok(None) => PgVectorProbe::Missing,
            Err(_) => PgVectorProbe::Unknown,
        };
    let _ = connection.close().await;
    postgresql_outcome(extension, secret.is_some(), *ssl_mode)
}

fn postgresql_ssl_mode(mode: PostgreSqlSslMode) -> PgSslMode {
    match mode {
        PostgreSqlSslMode::Disable => PgSslMode::Disable,
        PostgreSqlSslMode::Prefer => PgSslMode::Prefer,
        PostgreSqlSslMode::Require => PgSslMode::Require,
        PostgreSqlSslMode::VerifyFull => PgSslMode::VerifyFull,
    }
}

fn postgresql_outcome(
    extension: PgVectorProbe,
    has_secret: bool,
    ssl_mode: PostgreSqlSslMode,
) -> TestOutcome {
    let mut outcome = TestOutcome::healthy();
    match extension {
        PgVectorProbe::Present(version) => outcome.pgvector_version = Some(version),
        PgVectorProbe::Missing => outcome
            .warnings
            .push("当前数据库未安装 pgvector 扩展；保存不受影响。".into()),
        PgVectorProbe::Unknown => outcome
            .warnings
            .push("已连接，但当前账号无法确认 pgvector 扩展状态。".into()),
    }
    if has_secret && matches!(ssl_mode, PostgreSqlSslMode::Disable) {
        outcome
            .warnings
            .push("当前连接禁用了 SSL，密码可能通过未加密网络传输。".into());
    }
    outcome.finalize_warning_status();
    outcome
}

async fn test_qdrant(
    client: &Client,
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> TestOutcome {
    let VectorDatabaseConnection::Qdrant {
        host,
        port,
        use_tls,
        ..
    } = connection
    else {
        return TestOutcome::failed("vector_database.invalid_connection", "Qdrant 连接配置无效");
    };
    let scheme = if *use_tls { "https" } else { "http" };
    let host = url_host(host);
    let port = port.unwrap_or(6333);
    let url = format!("{scheme}://{host}:{port}/collections");
    let mut request = client.get(url);
    if let Some(api_key) = secret {
        request = request.header("api-key", api_key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return TestOutcome::failed(
                "vector_database.qdrant_connection_failed",
                "无法连接 Qdrant，请检查地址、TLS 和网络状态",
            );
        }
    };
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return TestOutcome::failed(
            "vector_database.qdrant_authentication_failed",
            "Qdrant 拒绝了当前 API Key",
        );
    }
    if !response.status().is_success() {
        return TestOutcome::failed(
            "vector_database.qdrant_request_failed",
            "Qdrant 返回了非成功状态",
        );
    }
    let body = match limited_body(response).await {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let valid = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .is_some_and(|status| status == "ok");
    if !valid {
        return TestOutcome::failed(
            "vector_database.qdrant_invalid_response",
            "Qdrant 返回了无法识别的响应",
        );
    }
    let mut outcome = TestOutcome::healthy();
    if secret.is_some() && !use_tls {
        outcome
            .warnings
            .push("当前连接未启用 TLS，API Key 可能通过未加密网络传输。".into());
    }
    outcome.finalize_warning_status();
    outcome
}

async fn test_milvus(
    client: &Client,
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> TestOutcome {
    let VectorDatabaseConnection::Milvus {
        address,
        database,
        username,
        ..
    } = connection
    else {
        return TestOutcome::failed("vector_database.invalid_connection", "Milvus 连接配置无效");
    };
    let url = format!("{address}/v2/vectordb/collections/list");
    let mut request =
        client
            .post(url)
            .header("Request-Timeout", "5")
            .json(&if database.is_empty() {
                serde_json::json!({})
            } else {
                serde_json::json!({ "dbName": database })
            });
    if let Some(password) = secret {
        request = request.bearer_auth(format!("{username}:{password}"));
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return TestOutcome::failed(
                "vector_database.milvus_connection_failed",
                "无法连接 Milvus，请检查地址和网络状态",
            );
        }
    };
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return TestOutcome::failed(
            "vector_database.milvus_authentication_failed",
            "Milvus 拒绝了当前用户名或密码",
        );
    }
    if !response.status().is_success() {
        return TestOutcome::failed(
            "vector_database.milvus_request_failed",
            "Milvus 返回了非成功状态",
        );
    }
    let body = match limited_body(response).await {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let Some(value) = serde_json::from_slice::<Value>(&body).ok() else {
        return TestOutcome::failed(
            "vector_database.milvus_invalid_response",
            "Milvus 返回了无法识别的响应",
        );
    };
    if value.get("code").and_then(Value::as_i64) != Some(0) {
        return TestOutcome::failed(
            "vector_database.milvus_operation_failed",
            "Milvus 无法访问指定数据库，请检查数据库和凭证",
        );
    }
    let mut outcome = TestOutcome::healthy();
    if secret.is_some() && address.starts_with("http://") {
        outcome
            .warnings
            .push("当前连接使用 HTTP，Milvus 密码可能通过未加密网络传输。".into());
    }
    outcome.finalize_warning_status();
    outcome
}

async fn test_weaviate(
    client: &Client,
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> TestOutcome {
    let VectorDatabaseConnection::Weaviate {
        host,
        grpc_address,
        schema,
        ..
    } = connection
    else {
        return TestOutcome::failed(
            "vector_database.invalid_connection",
            "Weaviate 连接配置无效",
        );
    };
    let schema = schema.unwrap_or(crate::modules::vector_databases::domain::WeaviateSchema::Http);
    let url = format!("{}://{host}/v1/meta", schema.as_str());
    let mut request = client.get(url);
    if let Some(api_key) = secret {
        request = request.bearer_auth(api_key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return TestOutcome::failed(
                "vector_database.weaviate_connection_failed",
                "无法连接 Weaviate，请检查主机、Schema 和网络状态",
            );
        }
    };
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return TestOutcome::failed(
            "vector_database.weaviate_authentication_failed",
            "Weaviate 拒绝了当前 API Key",
        );
    }
    if !response.status().is_success() {
        return TestOutcome::failed(
            "vector_database.weaviate_request_failed",
            "Weaviate 返回了非成功状态",
        );
    }
    let body = match limited_body(response).await {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let valid = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .is_some();
    if !valid {
        return TestOutcome::failed(
            "vector_database.weaviate_invalid_response",
            "Weaviate 返回了无法识别的响应",
        );
    }
    if !grpc_address.is_empty() && tokio::net::TcpStream::connect(grpc_address).await.is_err() {
        return TestOutcome::failed(
            "vector_database.weaviate_grpc_connection_failed",
            "Weaviate HTTP API 可用，但无法连接配置的 gRPC 地址",
        );
    }
    let mut outcome = TestOutcome::healthy();
    if secret.is_some() && schema.as_str() == "http" {
        outcome
            .warnings
            .push("当前连接使用 HTTP，Weaviate API Key 可能通过未加密网络传输。".into());
    }
    outcome.finalize_warning_status();
    outcome
}

async fn test_elasticsearch(
    client: &Client,
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> TestOutcome {
    let VectorDatabaseConnection::Elasticsearch { addr, username, .. } = connection else {
        return TestOutcome::failed(
            "vector_database.invalid_connection",
            "Elasticsearch 连接配置无效",
        );
    };
    let mut request = client.get(addr.as_str());
    if let Some(password) = secret {
        request = request.basic_auth(username, Some(password));
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return TestOutcome::failed(
                "vector_database.elasticsearch_connection_failed",
                "无法连接 Elasticsearch，请检查地址和网络状态",
            );
        }
    };
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return TestOutcome::failed(
            "vector_database.elasticsearch_authentication_failed",
            "Elasticsearch 拒绝了当前用户名或密码",
        );
    }
    if !response.status().is_success() {
        return TestOutcome::failed(
            "vector_database.elasticsearch_request_failed",
            "Elasticsearch 返回了非成功状态",
        );
    }
    let body = match limited_body(response).await {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let valid = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .get("version")
                .and_then(|version| version.get("number"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .is_some();
    if !valid {
        return TestOutcome::failed(
            "vector_database.elasticsearch_invalid_response",
            "Elasticsearch 返回了无法识别的响应",
        );
    }
    let mut outcome = TestOutcome::healthy();
    if secret.is_some() && addr.starts_with("http://") {
        outcome
            .warnings
            .push("当前连接使用 HTTP，Elasticsearch 密码可能通过未加密网络传输。".into());
    }
    outcome.finalize_warning_status();
    outcome
}

async fn limited_body(response: Response) -> Result<Vec<u8>, TestOutcome> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_TEST_RESPONSE_BYTES as u64)
    {
        return Err(TestOutcome::failed(
            "vector_database.response_too_large",
            "数据库返回的测试响应超过允许大小",
        ));
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            TestOutcome::failed(
                "vector_database.response_read_failed",
                "无法读取数据库测试响应",
            )
        })?;
        if body.len().saturating_add(chunk.len()) > MAX_TEST_RESPONSE_BYTES {
            return Err(TestOutcome::failed(
                "vector_database.response_too_large",
                "数据库返回的测试响应超过允许大小",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn connection_fingerprint(
    connection: &VectorDatabaseConnection,
    secret: Option<&str>,
) -> AppResult<[u8; 32]> {
    let serialized = serde_json::to_vec(connection).map_err(|_| {
        AppErrorDto::new(
            "vector_database.serialize_failed",
            "无法校验向量数据库测试结果",
        )
    })?;
    let mut digest = Sha256::new();
    digest.update(serialized);
    digest.update([0]);
    if let Some(secret) = secret {
        digest.update(secret.as_bytes());
    }
    Ok(digest.finalize().into())
}

fn url_host(host: &str) -> String {
    if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::vector_databases::domain::WeaviateSchema;

    fn http_client() -> Client {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("test client")
    }

    async fn serve_once(
        status: &str,
        headers: &str,
        body: String,
    ) -> (SocketAddr, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let address = listener.local_addr().expect("test server address");
        let status = status.to_owned();
        let headers = headers.to_owned();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept request");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1_024];
            loop {
                let read = stream.read(&mut buffer).await.expect("read request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                let Some(header_end) = request.windows(4).position(|part| part == b"\r\n\r\n")
                else {
                    continue;
                };
                let header_text = String::from_utf8_lossy(&request[..header_end]);
                let content_length = header_text.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                });
                if content_length.is_none_or(|length| request.len() >= header_end + 4 + length) {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write response");
            String::from_utf8_lossy(&request).into_owned()
        });
        (address, handle)
    }

    async fn accept_tcp_once() -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let address = listener.local_addr().expect("test server address");
        let handle = tokio::spawn(async move {
            listener.accept().await.expect("accept TCP connection");
        });
        (address, handle)
    }

    fn qdrant_connection(address: SocketAddr) -> VectorDatabaseConnection {
        VectorDatabaseConnection::Qdrant {
            host: address.ip().to_string(),
            port: Some(address.port()),
            use_tls: false,
            collection_prefix: "knowledge".into(),
            shard_number: Some(1),
            replication_factor: Some(1),
        }
    }

    fn milvus_connection(address: SocketAddr, username: &str) -> VectorDatabaseConnection {
        VectorDatabaseConnection::Milvus {
            address: format!("http://{address}"),
            database: "_default".into(),
            username: username.into(),
            collection_name: "knowledge_base".into(),
            shards_num: Some(1),
            replica_number: Some(1),
        }
    }

    fn weaviate_connection(
        http_address: SocketAddr,
        grpc_address: SocketAddr,
    ) -> VectorDatabaseConnection {
        VectorDatabaseConnection::Weaviate {
            host: http_address.to_string(),
            grpc_address: grpc_address.to_string(),
            schema: Some(WeaviateSchema::Http),
            collection_prefix: "knowledge".into(),
            desire_shard_count: Some(1),
            replication_factor: Some(1),
        }
    }

    fn elasticsearch_connection(address: SocketAddr, username: &str) -> VectorDatabaseConnection {
        VectorDatabaseConnection::Elasticsearch {
            addr: format!("http://{address}"),
            username: username.into(),
            index_name: "knowledge_base".into(),
            number_of_shards: Some(1),
            number_of_replicas: Some(0),
        }
    }

    async fn service() -> VectorDatabaseService {
        let directory = tempdir().expect("temp directory");
        let path = directory.keep().join("vector-service.sqlite3");
        let persistence = Persistence::for_test(&path, Arc::new(TestDataProtector)).await;
        VectorDatabaseService::new(VectorDatabaseRepository::from_persistence(&persistence))
            .expect("vector database service")
    }

    fn receipt(id: &str, expires_at: Instant) -> TestReceipt {
        TestReceipt {
            id: id.into(),
            engine: VectorDatabaseEngine::Qdrant,
            fingerprint: [7; 32],
            result: VectorDatabaseTestResult {
                engine: VectorDatabaseEngine::Qdrant,
                status: VectorDatabaseTestStatus::Healthy,
                latency_ms: 3,
                tested_at: Utc::now().to_rfc3339(),
                code: "vector_database.connection_healthy".into(),
                message: "连接成功".into(),
                warnings: Vec::new(),
                pgvector_version: None,
                receipt_id: id.into(),
            },
            expires_at,
        }
    }

    #[test]
    fn fingerprints_change_with_secret_and_connection() {
        let base = VectorDatabaseConnection::Qdrant {
            host: "127.0.0.1".into(),
            port: Some(6333),
            use_tls: false,
            collection_prefix: "knowledge".into(),
            shard_number: Some(1),
            replication_factor: Some(1),
        };
        assert_ne!(
            connection_fingerprint(&base, Some("one")).expect("fingerprint"),
            connection_fingerprint(&base, Some("two")).expect("fingerprint")
        );
        let mut changed = base.clone();
        if let VectorDatabaseConnection::Qdrant { port, .. } = &mut changed {
            *port = Some(6334);
        }
        assert_ne!(
            connection_fingerprint(&base, None).expect("fingerprint"),
            connection_fingerprint(&changed, None).expect("fingerprint")
        );
    }

    #[test]
    fn postgresql_ssl_modes_and_pgvector_capabilities_are_mapped() {
        assert!(matches!(
            postgresql_ssl_mode(PostgreSqlSslMode::Disable),
            PgSslMode::Disable
        ));
        assert!(matches!(
            postgresql_ssl_mode(PostgreSqlSslMode::Prefer),
            PgSslMode::Prefer
        ));
        assert!(matches!(
            postgresql_ssl_mode(PostgreSqlSslMode::Require),
            PgSslMode::Require
        ));
        assert!(matches!(
            postgresql_ssl_mode(PostgreSqlSslMode::VerifyFull),
            PgSslMode::VerifyFull
        ));

        let healthy = postgresql_outcome(
            PgVectorProbe::Present("0.8.0".into()),
            false,
            PostgreSqlSslMode::Prefer,
        );
        assert_eq!(healthy.status, VectorDatabaseTestStatus::Healthy);
        assert_eq!(healthy.pgvector_version.as_deref(), Some("0.8.0"));

        let missing = postgresql_outcome(PgVectorProbe::Missing, true, PostgreSqlSslMode::Disable);
        assert_eq!(missing.status, VectorDatabaseTestStatus::Warning);
        assert_eq!(missing.warnings.len(), 2);

        let unknown = postgresql_outcome(PgVectorProbe::Unknown, false, PostgreSqlSslMode::Require);
        assert_eq!(unknown.status, VectorDatabaseTestStatus::Warning);
    }

    #[tokio::test]
    async fn qdrant_sends_api_key_and_accepts_a_bounded_success_response() {
        let body = r#"{"result":{"collections":[]},"status":"ok","time":0.01}"#.to_owned();
        let (address, request) = serve_once("200 OK", "", body).await;
        let outcome = test_qdrant(
            &http_client(),
            &qdrant_connection(address),
            Some("qdrant-secret"),
        )
        .await;
        let request = request.await.expect("request capture");
        assert_eq!(outcome.status, VectorDatabaseTestStatus::Warning);
        assert!(request.starts_with("GET /collections HTTP/1.1"));
        assert!(request.contains("api-key: qdrant-secret"));
    }

    #[tokio::test]
    async fn qdrant_rejects_redirects_and_oversized_responses() {
        let (address, request) = serve_once(
            "302 Found",
            "Location: http://127.0.0.1:1/collections\r\n",
            String::new(),
        )
        .await;
        let redirect = test_qdrant(&http_client(), &qdrant_connection(address), None).await;
        request.await.expect("request capture");
        assert_eq!(redirect.code, "vector_database.qdrant_request_failed");

        let oversized = "x".repeat(MAX_TEST_RESPONSE_BYTES + 1);
        let (address, request) = serve_once("200 OK", "", oversized).await;
        let outcome = test_qdrant(&http_client(), &qdrant_connection(address), None).await;
        request.await.expect("request capture");
        assert_eq!(outcome.code, "vector_database.response_too_large");
    }

    #[tokio::test]
    async fn milvus_sends_database_and_optional_bearer_credentials() {
        let (address, request) = serve_once("200 OK", "", r#"{"code":0,"data":[]}"#.into()).await;
        let outcome = test_milvus(
            &http_client(),
            &milvus_connection(address, "root"),
            Some("Milvus"),
        )
        .await;
        let request = request.await.expect("request capture");
        assert_eq!(outcome.status, VectorDatabaseTestStatus::Warning);
        assert!(request.starts_with("POST /v2/vectordb/collections/list HTTP/1.1"));
        assert!(request.contains("authorization: Bearer root:Milvus"));
        assert!(request.contains(r#""dbName":"_default""#));
    }

    #[tokio::test]
    async fn milvus_maps_business_errors_without_forwarding_remote_messages() {
        let body = r#"{"code":100,"message":"sensitive remote detail"}"#.to_owned();
        let (address, request) = serve_once("200 OK", "", body).await;
        let outcome = test_milvus(&http_client(), &milvus_connection(address, ""), None).await;
        request.await.expect("request capture");
        assert_eq!(outcome.code, "vector_database.milvus_operation_failed");
        assert!(!outcome.message.contains("sensitive"));
    }

    #[tokio::test]
    async fn weaviate_checks_http_metadata_grpc_and_bearer_api_key() {
        let body = r#"{"hostname":"node-1","version":"1.31.0"}"#.to_owned();
        let (http_address, request) = serve_once("200 OK", "", body).await;
        let (grpc_address, grpc_connection) = accept_tcp_once().await;
        let outcome = test_weaviate(
            &http_client(),
            &weaviate_connection(http_address, grpc_address),
            Some("weaviate-secret"),
        )
        .await;
        let request = request.await.expect("request capture");
        grpc_connection.await.expect("gRPC connection capture");
        assert_eq!(outcome.status, VectorDatabaseTestStatus::Warning);
        assert!(request.starts_with("GET /v1/meta HTTP/1.1"));
        assert!(request.contains("authorization: Bearer weaviate-secret"));
    }

    #[tokio::test]
    async fn elasticsearch_checks_root_metadata_and_basic_credentials() {
        let body = r#"{"name":"node-1","version":{"number":"9.1.0"}}"#.to_owned();
        let (address, request) = serve_once("200 OK", "", body).await;
        let outcome = test_elasticsearch(
            &http_client(),
            &elasticsearch_connection(address, "elastic"),
            Some("password"),
        )
        .await;
        let request = request.await.expect("request capture");
        assert_eq!(outcome.status, VectorDatabaseTestStatus::Warning);
        assert!(request.starts_with("GET / HTTP/1.1"));
        assert!(request.contains("authorization: Basic ZWxhc3RpYzpwYXNzd29yZA=="));
    }

    #[tokio::test]
    async fn receipts_are_single_use_expire_and_reject_tampering() {
        let service = service().await;
        service.insert_receipt(receipt("matching", Instant::now() + RECEIPT_TTL));
        assert!(
            service
                .consume_receipt("matching", VectorDatabaseEngine::Qdrant, [7; 32])
                .is_some()
        );
        assert!(
            service
                .consume_receipt("matching", VectorDatabaseEngine::Qdrant, [7; 32])
                .is_none()
        );

        service.insert_receipt(receipt("tampered", Instant::now() + RECEIPT_TTL));
        assert!(
            service
                .consume_receipt("tampered", VectorDatabaseEngine::Qdrant, [8; 32])
                .is_none()
        );
        service.insert_receipt(receipt("expired", Instant::now() - Duration::from_secs(1)));
        assert!(
            service
                .consume_receipt("expired", VectorDatabaseEngine::Qdrant, [7; 32])
                .is_none()
        );
    }

    #[tokio::test]
    async fn receipt_cache_evicts_the_oldest_entry_at_its_hard_limit() {
        let service = service().await;
        assert_eq!(service.test_slots.available_permits(), 2);
        for index in 0..=MAX_TEST_RECEIPTS {
            service.insert_receipt(receipt(
                &format!("receipt-{index}"),
                Instant::now() + RECEIPT_TTL,
            ));
        }
        assert_eq!(service.receipts.lock().len(), MAX_TEST_RECEIPTS);
        assert!(
            service
                .consume_receipt("receipt-0", VectorDatabaseEngine::Qdrant, [7; 32])
                .is_none()
        );
    }
}
