use super::{
    domain::{
        self, DatabaseConnectionConfig, DatabaseConnectionTestResult, DatabaseEngine,
        DatabasePasswordChange, DatabaseTlsMode, MongoAuthentication, MongoDeployment,
        TestDatabaseConnectionRequest, validate_id,
    },
    service::{ManagedDatabaseService, busy, cancelled},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ssh::{SshTcpTunnel, SshTcpTunnelListener},
};
use futures::TryStreamExt;
use mongodb::{
    Client, IndexModel,
    bson::{Bson, Document, doc},
    error::{ErrorKind, WriteFailure},
    options::{ClientOptions, Credential, IndexOptions, ServerAddress, Tls, TlsOptions},
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::HashMap,
    future::Future,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

mod legacy;

const MONGO_MEMBER_LIMIT: usize = 128;
// One application socket plus the driver's two monitor sockets, for one target.
pub(super) const MONGO_TARGET_PHYSICAL_CONNECTIONS: u32 = 3;
const MONGO_OPERATION_TIMEOUT: Duration = Duration::from_secs(10);
const MONGO_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const MONGO_TEST_LIMIT: usize = 2;
const MONGO_DATABASE_LIMIT: usize = 128;
const MONGO_COLLECTION_LIMIT: usize = 512;
const MONGO_INDEX_LIMIT: usize = 128;
const MONGO_PAGE_SIZE: u32 = 50;
const MONGO_SKIP_LIMIT: u32 = 100_000;
const MONGO_DOCUMENT_BYTES: usize = 1024 * 1024;
const MONGO_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MONGO_QUERY_BYTES: usize = 64 * 1024;
const MONGO_PIPELINE_STAGES: usize = 20;
const MONGO_DOCUMENT_DEPTH: usize = 32;

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoCollectionRequest {
    pub connection_id: String,
    pub database: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MongoCollectionView {
    pub name: String,
    pub is_view: bool,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoCollectionMutationRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
    pub action: MongoCollectionAction,
}

#[derive(Clone, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MongoCollectionAction {
    Create,
    Drop,
    CreateView {
        view_on: String,
        pipeline_json: String,
    },
    CreateFunction {
        body: String,
    },
    DropFunction,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoDocumentPageRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
    pub filter_json: String,
    pub sort_json: String,
    pub skip: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MongoDocumentPage {
    pub documents_json: Vec<String>,
    pub skip: u32,
    pub has_more: bool,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoAggregateRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
    pub pipeline_json: String,
    pub skip: u32,
    pub page_size: u32,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoDocumentMutationRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
    pub mutation: MongoDocumentMutation,
}

#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MongoDocumentMutation {
    Insert {
        document_json: String,
    },
    InsertMany {
        documents_json: String,
    },
    Replace {
        id_json: String,
        document_json: String,
    },
    Delete {
        id_json: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MongoDocumentMutationResult {
    pub affected_count: u64,
    pub document_id_json: Option<String>,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoIndexListRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MongoIndexView {
    pub name: String,
    pub definition_json: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoIndexMutationRequest {
    pub connection_id: String,
    pub database: String,
    pub collection: String,
    pub action: MongoIndexAction,
}

#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MongoIndexAction {
    Create {
        keys_json: String,
        name: Option<String>,
        unique: bool,
    },
    Drop {
        name: String,
    },
}

pub(super) struct MongoRuntime {
    pub(super) connections: RwLock<HashMap<String, Arc<MongoConnection>>>,
    tests: RwLock<HashMap<String, MongoTestState>>,
    operations: Arc<Semaphore>,
}

impl Default for MongoRuntime {
    fn default() -> Self {
        Self {
            connections: RwLock::new(HashMap::new()),
            tests: RwLock::new(HashMap::new()),
            operations: Arc::new(Semaphore::new(4)),
        }
    }
}

#[derive(Clone)]
struct MongoTestState {
    owner: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
}

pub(super) struct MongoConnection {
    pub(super) cli_endpoint: (String, u16),
    pub(super) owner: String,
    client: Option<Client>,
    legacy: Option<Arc<legacy::LegacyClient>>,
    pub(super) cancellation: CancellationToken,
    operations: Arc<Semaphore>,
    closed: AtomicBool,
    client_shutdown: AtomicBool,
    close_gate: AsyncMutex<()>,
    tunnel: AsyncMutex<Option<SshTcpTunnel>>,
    _logical_slot: OwnedSemaphorePermit,
    _physical_slot: OwnedSemaphorePermit,
    _tunnel_slot: Option<OwnedSemaphorePermit>,
    _tls_ca_file: Option<NamedTempFile>,
    ssh_latency_ms: Option<u32>,
    database_latency_ms: u32,
}

impl MongoConnection {
    pub(super) fn latency_ms(&self) -> u32 {
        self.database_latency_ms
    }
    pub(super) fn is_legacy(&self) -> bool {
        self.legacy.is_some()
    }
    fn modern(&self) -> AppResult<&Client> {
        self.client
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("database.connection_failed", "MongoDB 连接已关闭"))
    }
}

async fn mongo_hello(client: &Client, cancellation: &CancellationToken) -> AppResult<Document> {
    let database = client.database("admin");
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        result = database.run_command(doc! { "hello": 1 }) => result.map_err(mongo_connect_error),
    }
}

fn mongo_primary_target(
    hello: &Document,
    deployment: MongoDeployment,
    seed: &ServerAddress,
) -> AppResult<Option<ServerAddress>> {
    let mismatch = || domain::invalid("mongo", "MongoDB 服务端类型与所选类型不符");
    let is_mongos = hello.get_str("msg").ok() == Some("isdbgrid");
    let is_replica = hello.get_str("setName").is_ok();
    match deployment {
        MongoDeployment::Standalone if !is_mongos && !is_replica => Ok(None),
        MongoDeployment::ShardCluster if is_mongos => Ok(None),
        MongoDeployment::ReplicaSet if is_replica && !is_mongos => {
            let members = hello.get_array("hosts").map_err(|_| mismatch())?;
            if members.is_empty() || members.len() > MONGO_MEMBER_LIMIT {
                return Err(domain::invalid(
                    "mongo",
                    "副本集节点列表无效或超出元数据上限",
                ));
            }
            let primary = hello.get_str("primary").map_err(|_| {
                AppErrorDto::new("database.connection_failed", "副本集当前没有可用主节点")
                    .retryable()
            })?;
            if !members
                .iter()
                .any(|member| member.as_str() == Some(primary))
            {
                return Err(mismatch());
            }
            let address = ServerAddress::parse(primary).map_err(|_| mismatch())?;
            Ok(
                (address != *seed && hello.get_bool("isWritablePrimary").ok() != Some(true))
                    .then_some(address),
            )
        }
        _ => Err(mismatch()),
    }
}

impl ManagedDatabaseService {
    pub(super) async fn connect_mongo(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        if let Some(connection) = self.0.mongo.connections.read().get(id) {
            return if connection.owner == owner {
                Ok(())
            } else {
                Err(AppErrorDto::new(
                    "database.owner_mismatch",
                    "连接属于其他窗口",
                ))
            };
        }
        let saved = self.0.repository.get(id).await?;
        if saved.config.engine != DatabaseEngine::MongoDb {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "该连接不是 MongoDB",
            ));
        }
        let connection = self
            .open_mongo(
                owner,
                id,
                &saved.config,
                &DatabasePasswordChange::Keep,
                Some(id),
                self.0.shutdown.child_token(),
            )
            .await?;
        self.0
            .mongo
            .connections
            .write()
            .insert(id.to_owned(), connection);
        self.0.errors.write().remove(id);
        Ok(())
    }

    async fn open_mongo(
        &self,
        owner: &str,
        key: &str,
        config: &DatabaseConnectionConfig,
        password: &DatabasePasswordChange,
        saved_id: Option<&str>,
        cancellation: CancellationToken,
    ) -> AppResult<Arc<MongoConnection>> {
        self.accepting()?;
        config.validate()?;
        if config.engine != DatabaseEngine::MongoDb {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "该连接不是 MongoDB",
            ));
        }
        if config.tls_mode != DatabaseTlsMode::Disabled {
            crate::install_rustls_crypto_provider();
        }
        password.validate(saved_id.is_some())?;
        if self.0.mongo.connections.read().contains_key(key) {
            return Err(busy());
        }
        let connect_slot = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let logical_slot = self
            .0
            .logical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("database.limit_exceeded", "活动连接已达到 8 个上限"))?;
        let mut physical_slot = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到上限"))?;
        let tunnel_slot = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(
                self.0
                    .tunnel_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| {
                        AppErrorDto::new("database.limit_exceeded", "SSH 隧道已达到全局 4 条上限")
                    })?,
            )
        } else {
            None
        };
        let timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
        let mut listener = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(SshTcpTunnelListener::bind(&config.host, config.port).await?)
        } else {
            None
        };
        let mut tunnel = None;
        let mut tls_ca_file = None;
        let mut client = None;
        let mut legacy_client = None;
        let mut ssh_latency_ms = None;
        let mut tunnel_address = None;
        let mut client_endpoint = None;
        let opened = tokio::time::timeout(timeout, async {
            if let Some(listener) = listener.take() {
                let started = Instant::now();
                let address = listener.local_address();
                tunnel_address = Some((address.ip().to_string(), address.port()));
            let prepared = super::ssh_config::prepare(&self.0, config, saved_id).await?;
                let opened = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => Err(cancelled()),
                    result = listener.start(prepared, cancellation.clone(), timeout) => result,
                }?;
                tunnel = Some(opened);
                ssh_latency_ms = Some(
                    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                );
            }

            let secret = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                result = self.0.repository.password(saved_id, password) => result?,
            };
            if config.mongo.is_none() && config.username.trim().is_empty() && !secret.is_empty() {
                return Err(domain::invalid("username", "MongoDB 有密码时必须填写用户名"));
            }
            let (host, port) = tunnel_address
                .clone()
                .unwrap_or_else(|| (config.host.clone(), config.port));

            if config.tls_mode == DatabaseTlsMode::Disabled {
                let legacy = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => return Err(cancelled()),
                    legacy = super::mongo_handshake::is_legacy_server(&host, port) => legacy?,
                };
                if legacy {
                    if config.mongo_authentication(!secret.is_empty()) == MongoAuthentication::Password {
                        return Err(AppErrorDto::new("database.unsupported_authentication", "旧版 MongoDB 兼容连接当前仅支持 None 验证"));
                    }
                    let started = Instant::now();
                    let mut opened = legacy::LegacyClient::connect(&host, port).await?;
                    // Keep the live socket owned even if validation is cancelled.
                    legacy_client = Some(opened.clone());
                    let hello = opened.hello().await?;
                    if let Some(options) = &config.mongo
                        && let Some(primary) = mongo_primary_target(&hello, options.deployment, &ServerAddress::Tcp { host: host.clone(), port: Some(port) })? {
                        if tunnel_address.is_some() { return Err(domain::invalid("ssh", "SSH 入口不是副本集主节点，请改用主节点地址")); }
                        let ServerAddress::Tcp { host: primary_host, port: primary_port } = primary else { return Err(domain::invalid("host", "副本集主节点地址无效")); };
                        let mut target = config.clone(); target.host = primary_host; target.port = primary_port.unwrap_or(27017); target.validate()?;
                        opened.close().await;
                        opened = legacy::LegacyClient::connect(&target.host, target.port).await?;
                        legacy_client = Some(opened.clone());
                        let reply = opened.hello().await?;
                        if reply.get_str("setName").ok() != hello.get_str("setName").ok() || mongo_primary_target(&reply, options.deployment, &ServerAddress::Tcp { host: target.host.clone(), port: Some(target.port) })?.is_some() {
                            return Err(AppErrorDto::new("database.stale_connection", "副本集主节点已变化，请重新连接"));
                        }
                        client_endpoint = Some((target.host, target.port));
                    }
                    opened.command(config.mongo_database.as_deref().unwrap_or("admin"), doc! { "ping": 1 }, false).await?;
                    return Ok(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32);
                }
            }

            if let Some(certificate) = config.tls_ca_certificate.as_deref() {
                let mut file = NamedTempFile::new().map_err(|_| {
                    AppErrorDto::new("database.tls_failed", "无法准备 MongoDB CA 证书")
                })?;
                file.write_all(certificate.as_bytes()).map_err(|_| {
                    AppErrorDto::new("database.tls_failed", "无法准备 MongoDB CA 证书")
                })?;
                tls_ca_file = Some(file);
            }

            let mut options = ClientOptions::default();
            options.hosts = vec![ServerAddress::Tcp {
                host,
                port: Some(port),
            }];
            options.connect_timeout = Some(timeout);
            options.server_selection_timeout = Some(timeout);
            options.max_pool_size = Some(1);
            options.min_pool_size = Some(0);
            options.max_connecting = Some(1);
            options.direct_connection = Some(true);
            options.retry_reads = Some(false);
            options.retry_writes = Some(false);
            options.app_name = Some("DeveloperToolbox".into());
            options.default_database = config.mongo_database.clone();
            if config.mongo_authentication(!secret.is_empty()) == MongoAuthentication::Password {
                options.credential = Some(
                    Credential::builder()
                        .username(config.username.clone())
                        .password(secret.to_string())
                        .source(
                            config
                                .mongo_auth_database
                                .clone()
                                .unwrap_or_else(|| "admin".into()),
                        )
                        .build(),
                );
            }
            match config.tls_mode {
                DatabaseTlsMode::Disabled => {}
                DatabaseTlsMode::Required => {
                    options.tls = Some(Tls::Enabled(
                        TlsOptions::builder()
                            .allow_invalid_certificates(true)
                            .build(),
                    ));
                }
                DatabaseTlsMode::VerifyCa | DatabaseTlsMode::VerifyIdentity => {
                    let tls_options = if let Some(file) = &tls_ca_file {
                        TlsOptions::builder()
                            .ca_file_path(file.path().to_owned())
                            .build()
                    } else {
                        TlsOptions::builder().build()
                    };
                    options.tls = Some(Tls::Enabled(tls_options));
                }
            }
            // Reserve the two modern-driver monitor sockets after the single
            // preflight socket is gone; legacy connections keep one permit.
            let monitors = self.0.physical_slots.clone().try_acquire_many_owned(MONGO_TARGET_PHYSICAL_CONNECTIONS - 1)
                .map_err(|_| AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到上限"))?;
            physical_slot.merge(monitors);
            // A single direct target bounds monitor sockets. Replica sets resolve their
            // primary once per connect; a later election requires explicit reconnect.
            let mut opened_client = Client::with_options(options.clone()).map_err(mongo_connect_error)?;
            client = Some(opened_client.clone());
            if let Some(mongo) = &config.mongo {
                let hello = mongo_hello(&opened_client, &cancellation).await?;
                if let Some(primary) = mongo_primary_target(&hello, mongo.deployment, &options.hosts[0])? {
                    if tunnel_address.is_some() {
                        return Err(domain::invalid("ssh", "SSH 入口不是副本集主节点，请改用主节点地址"));
                    }
                    let ServerAddress::Tcp { host, port } = &primary else {
                        return Err(domain::invalid("host", "MongoDB 主节点必须为 TCP 地址"));
                    };
                    let mut target_config = config.clone();
                    target_config.host = host.clone();
                    target_config.port = port.unwrap_or(27017);
                    target_config.validate()?;
                    tokio::time::timeout(MONGO_CLOSE_TIMEOUT, opened_client.clone().shutdown().immediate(true)).await
                        .map_err(|_| AppErrorDto::new("database.timeout", "MongoDB 入口连接仍在关闭"))?;
                    client = None;
                    client_endpoint = Some((target_config.host, target_config.port));
                    options.hosts = vec![primary];
                    opened_client = Client::with_options(options.clone()).map_err(mongo_connect_error)?;
                    client = Some(opened_client.clone());
                    let primary_hello = mongo_hello(&opened_client, &cancellation).await?;
                    if primary_hello.get_str("setName").ok() != hello.get_str("setName").ok()
                        || mongo_primary_target(&primary_hello, mongo.deployment, &options.hosts[0])?.is_some() {
                        return Err(AppErrorDto::new("database.stale_connection", "MongoDB 主节点已变化，请重新连接"));
                    }
                }
            }
            let target_database = config.mongo_database.as_deref().unwrap_or("admin");
            let database_started = Instant::now();
            let database = opened_client.database(target_database);
            let ping = database.run_command(doc! { "ping": 1 });
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(cancelled()),
                result = tokio::time::timeout(timeout, ping) => {
                    result
                        .map_err(|_| AppErrorDto::new("database.timeout", "MongoDB 握手超时").retryable())?
                        .map_err(mongo_connect_error)?;
                    Ok(())
                }
            }?;
            Ok(database_started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32)
        }).await.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "MongoDB 握手超时").retryable()));

        let database_latency_ms = match opened {
            Ok(value) => value,
            Err(error) => {
                drop(connect_slot);
                if let Some(client) = client.take() {
                    let _ = tokio::time::timeout(
                        MONGO_CLOSE_TIMEOUT,
                        client.shutdown().immediate(true),
                    )
                    .await;
                }
                if let Some(legacy) = legacy_client.take() {
                    legacy.close().await;
                }
                if let Some(tunnel) = tunnel.take() {
                    let _ = tokio::time::timeout(MONGO_CLOSE_TIMEOUT, tunnel.close()).await;
                }
                return Err(error);
            }
        };
        drop(connect_slot);
        if client.is_none() && legacy_client.is_none() {
            return Err(AppErrorDto::new(
                "database.connection_failed",
                "MongoDB 客户端未能建立",
            ));
        }
        let connection = Arc::new(MongoConnection {
            cli_endpoint: client_endpoint
                .or(tunnel_address)
                .unwrap_or_else(|| (config.host.clone(), config.port)),
            owner: owner.into(),
            client,
            legacy: legacy_client,
            cancellation,
            operations: Arc::new(Semaphore::new(2)),
            closed: AtomicBool::new(false),
            client_shutdown: AtomicBool::new(false),
            close_gate: AsyncMutex::new(()),
            tunnel: AsyncMutex::new(tunnel),
            _logical_slot: logical_slot,
            _physical_slot: physical_slot,
            _tunnel_slot: tunnel_slot,
            _tls_ca_file: tls_ca_file,
            ssh_latency_ms,
            database_latency_ms,
        });
        Ok(connection)
    }

    pub(super) async fn close_mongo(&self, owner: &str, id: &str) -> AppResult<()> {
        let Some(connection) = self.0.mongo.connections.read().get(id).cloned() else {
            return Ok(());
        };
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        let _gate = tokio::time::timeout(MONGO_CLOSE_TIMEOUT, connection.close_gate.lock())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "MongoDB 连接仍在释放").retryable()
            })?;
        connection.closed.store(true, Ordering::Release);
        connection.cancellation.cancel();
        let operation_guards = tokio::time::timeout(
            MONGO_CLOSE_TIMEOUT,
            connection.operations.clone().acquire_many_owned(2),
        )
        .await
        .map_err(|_| {
            AppErrorDto::new("database.timeout", "MongoDB 操作仍在结束，连接尚未释放").retryable()
        })?
        .map_err(|_| cancelled())?;
        drop(operation_guards);
        if !connection.client_shutdown.load(Ordering::Acquire) {
            if let Some(client) = &connection.client {
                tokio::time::timeout(MONGO_CLOSE_TIMEOUT, client.clone().shutdown())
                    .await
                    .map_err(|_| {
                        AppErrorDto::new("database.timeout", "MongoDB 客户端仍在关闭").retryable()
                    })?;
            }
            if let Some(legacy) = &connection.legacy {
                legacy.close().await;
            }
            connection.client_shutdown.store(true, Ordering::Release);
        }
        if let Some(tunnel) = connection.tunnel.lock().await.take() {
            tokio::time::timeout(MONGO_CLOSE_TIMEOUT, tunnel.close())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "MongoDB SSH 隧道释放超时").retryable()
                })??;
        }
        self.0.mongo.connections.write().remove(id);
        Ok(())
    }

    pub(super) async fn test_mongo(
        &self,
        owner: &str,
        request: TestDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionTestResult> {
        validate_id(&request.operation_id)?;
        let key = format!("test:{owner}:{}", request.operation_id);
        let state = MongoTestState {
            owner: owner.into(),
            cancellation: self.0.shutdown.child_token(),
            finished: CancellationToken::new(),
        };
        let connection_cancellation = state.cancellation.child_token();
        {
            let mut tests = self.0.mongo.tests.write();
            if tests.contains_key(&key) {
                return Err(busy());
            }
            if tests.len() >= MONGO_TEST_LIMIT {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "MongoDB 连接测试并发已达到 2 个上限",
                ));
            }
            tests.insert(key.clone(), state.clone());
        }
        let started = Instant::now();
        let opened = self
            .open_mongo(
                owner,
                &key,
                &request.config,
                &request.password,
                request.saved_connection_id.as_deref(),
                connection_cancellation,
            )
            .await;
        let connection = match opened {
            Ok(connection) => connection,
            Err(error) => {
                self.0.mongo.tests.write().remove(&key);
                state.finished.cancel();
                return Err(error);
            }
        };
        self.0
            .mongo
            .connections
            .write()
            .insert(key.clone(), connection.clone());
        let databases = self.mongo_database_names(owner, &key).await;
        let close_result = self.close_mongo(owner, &key).await;
        self.0.mongo.tests.write().remove(&key);
        state.finished.cancel();
        let databases = databases?;
        close_result?;
        if state.cancellation.is_cancelled() {
            return Err(cancelled());
        }
        Ok(DatabaseConnectionTestResult {
            latency_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            ssh_latency_ms: connection.ssh_latency_ms,
            database_latency_ms: connection.database_latency_ms,
            databases,
        })
    }

    pub(super) async fn cancel_mongo_test(&self, owner: &str, id: &str) -> AppResult<bool> {
        let key = format!("test:{owner}:{id}");
        let state = self.0.mongo.tests.read().get(&key).cloned();
        let Some(state) = state else {
            return Ok(false);
        };
        if state.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接测试属于其他窗口",
            ));
        }
        state.cancellation.cancel();
        self.close_mongo(owner, &key).await?;
        tokio::time::timeout(MONGO_CLOSE_TIMEOUT, state.finished.cancelled())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "MongoDB 连接测试仍在释放").retryable()
            })?;
        Ok(true)
    }

    pub(super) fn connected_mongo(&self, owner: &str, id: &str) -> AppResult<Arc<MongoConnection>> {
        let connection = self
            .0
            .mongo
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| {
                AppErrorDto::new("database.stale_connection", "连接已关闭，请重新连接")
            })?;
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "连接已关闭，请重新连接",
            ));
        }
        Ok(connection)
    }

    async fn mongo_operation<T>(
        &self,
        connection: &Arc<MongoConnection>,
        is_write: bool,
        future: impl Future<Output = AppResult<T>>,
    ) -> AppResult<T> {
        self.accepting()?;
        if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
            return Err(mongo_cancelled(is_write));
        }
        let global = self
            .0
            .mongo
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let local = connection
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
            drop(local);
            drop(global);
            return Err(mongo_cancelled(is_write));
        }
        let result = tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(mongo_cancelled(is_write)),
            result = tokio::time::timeout(MONGO_OPERATION_TIMEOUT, future) => result.unwrap_or_else(|_| {
                if is_write {
                    Err(AppErrorDto::new("database.execution_unknown", "MongoDB 写入超时，无法确认是否已生效；请刷新核对后再操作"))
                } else {
                    Err(AppErrorDto::new("database.timeout", "MongoDB 操作超时").retryable())
                }
            }),
        };
        drop(local);
        drop(global);
        result
    }

    pub async fn mongo_databases(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        self.accepting()?;
        validate_id(id)?;
        self.mongo_database_names(owner, id).await
    }

    async fn mongo_database_names(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        let connection = self.connected_mongo(owner, id)?;
        self.mongo_operation(&connection, false, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.databases().await;
            }
            let mut names = connection
                .modern()?
                .list_database_names()
                .authorized_databases(true)
                .await
                .map_err(mongo_read_error)?;
            if names.len() > MONGO_DATABASE_LIMIT {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "MongoDB 数据库列表超过 128 项上限",
                ));
            }
            names.sort();
            Ok(names)
        })
        .await
    }

    pub async fn mongo_collections(
        &self,
        owner: &str,
        request: MongoCollectionRequest,
    ) -> AppResult<Vec<MongoCollectionView>> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        self.mongo_operation(&connection, false, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.collections(&request.database).await;
            }
            let mut cursor = connection
                .modern()?
                .database(&request.database)
                .list_collections()
                .batch_size(64)
                .await
                .map_err(mongo_read_error)?;
            let mut names = Vec::new();
            let mut bytes = 0usize;
            while let Some(specification) = cursor.try_next().await.map_err(mongo_read_error)? {
                if names.len() >= MONGO_COLLECTION_LIMIT {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "MongoDB 集合列表超过 512 项上限",
                    ));
                }
                bytes = bytes.saturating_add(specification.name.len());
                if bytes > MONGO_RESPONSE_BYTES {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "MongoDB 集合名称超过响应大小上限",
                    ));
                }
                names.push(MongoCollectionView {
                    name: specification.name,
                    is_view: specification.options.view_on.is_some(),
                });
            }
            Ok(names)
        })
        .await
    }

    pub async fn mutate_mongo_collection(
        &self,
        owner: &str,
        request: MongoCollectionMutationRequest,
    ) -> AppResult<()> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        let command = mongo_object_command(&request)?;
        self.mongo_operation(&connection, true, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.collection_action(&request).await;
            }
            let reply = connection
                .modern()?
                .database(&request.database)
                .run_command(command)
                .await
                .map_err(mongo_write_error)?;
            if reply
                .get_array("writeErrors")
                .is_ok_and(|errors| !errors.is_empty())
            {
                return Err(AppErrorDto::new(
                    "database.conflict",
                    "MongoDB 对象写入被拒绝，请检查名称是否已存在及账号权限",
                ));
            }
            if reply.contains_key("writeConcernError") {
                return Err(AppErrorDto::new(
                    "database.execution_unknown",
                    "MongoDB 写入确认失败，请刷新核对后再操作",
                ));
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn load_mongo_objects(
        &self,
        owner: &str,
        request: domain::LoadDatabaseObjectsRequest,
    ) -> AppResult<domain::DatabaseObjectPage> {
        use domain::{DatabaseObject, DatabaseObjectKind, DatabaseObjectPage};
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        if request.schema.is_some()
            || request.table.is_some()
            || !matches!(
                request.kind,
                DatabaseObjectKind::Collections
                    | DatabaseObjectKind::Views
                    | DatabaseObjectKind::Functions
            )
        {
            return Err(domain::invalid(
                "kind",
                "MongoDB 仅支持集合、视图与函数分组",
            ));
        }
        self.mongo_operation(&connection, false, async {
            let database = connection.client.as_ref().map(|client| client.database(&request.database));
            let mut objects = Vec::new();
            if request.kind == DatabaseObjectKind::Functions {
                let documents = if let Some(legacy) = &connection.legacy {
                    legacy.object_functions(&request.database, request.offset).await?
                } else {
                    let database = database.as_ref().ok_or_else(invalid_response)?;
                    let mut cursor = database.collection::<Document>("system.js").find(doc! {}).sort(doc! {"_id": 1}).skip(u64::from(request.offset)).limit(201).batch_size(32).await.map_err(mongo_read_error)?;
                    let mut documents = Vec::new();
                    let mut bytes = 0usize;
                    while let Some(document) = cursor.try_next().await.map_err(mongo_read_error)? {
                        bytes += mongodb::bson::serialize_to_vec(&document).map_err(|_| invalid_response())?.len();
                        if bytes > MONGO_RESPONSE_BYTES { return Err(AppErrorDto::new("database.result_too_large", "MongoDB 函数定义超过 2 MiB 上限")); }
                        documents.push(document);
                    }
                    documents
                };
                for document in documents {
                    let name = document.get_str("_id").map_err(|_| invalid_response())?.to_owned();
                    let body = match document.get("value") {
                        Some(Bson::JavaScriptCode(body)) | Some(Bson::String(body)) => body.clone(),
                        _ => return Err(invalid_response()),
                    };
                    objects.push(DatabaseObject { name, details: vec![body] });
                }
            } else {
                let documents = if let Some(legacy) = &connection.legacy {
                    legacy.object_collections(&request.database).await?
                } else {
                    let database = database.as_ref().ok_or_else(invalid_response)?;
                    let mut cursor = database.list_collections().batch_size(64).await.map_err(mongo_read_error)?;
                    let mut documents = Vec::new();
                    while let Some(spec) = cursor.try_next().await.map_err(mongo_read_error)? {
                        if documents.len() >= MONGO_COLLECTION_LIMIT { return Err(AppErrorDto::new("database.result_too_large", "MongoDB 对象超过 512 项上限")); }
                        documents.push(doc! { "name": spec.name, "type": if spec.options.view_on.is_some() { "view" } else { "collection" } });
                    }
                    documents
                };
                for document in documents {
                    let name = document.get_str("name").map_err(|_| invalid_response())?;
                    let is_view = document.get_str("type").unwrap_or("collection") == "view";
                    if !name.starts_with("system.") && is_view == (request.kind == DatabaseObjectKind::Views) {
                        objects.push(DatabaseObject { name: name.into(), details: vec![] });
                    }
                }
                objects.sort_by(|a,b| a.name.cmp(&b.name));
                objects = objects.into_iter().skip(request.offset as usize).take(201).collect();
            }
            let bytes: usize = objects.iter().map(|o| o.name.len() + o.details.iter().map(String::len).sum::<usize>()).sum();
            if bytes > MONGO_RESPONSE_BYTES { return Err(AppErrorDto::new("database.result_too_large", "MongoDB 对象超过 2 MiB 上限")); }
            let has_more = objects.len() > 200;
            objects.truncate(200);
            Ok(DatabaseObjectPage { objects, has_more, total: None })
        }).await
    }

    pub async fn mongo_find(
        &self,
        owner: &str,
        request: MongoDocumentPageRequest,
    ) -> AppResult<MongoDocumentPage> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        validate_page(request.skip, request.page_size)?;
        let filter = parse_query_document("filterJson", &request.filter_json)?;
        let sort = parse_sort_document(&request.sort_json)?;
        self.mongo_operation(&connection, false, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.find(&request, filter, sort).await;
            }
            let collection = connection
                .modern()?
                .database(&request.database)
                .collection::<Document>(&request.collection);
            let mut cursor = collection
                .find(filter)
                .sort(sort)
                .skip(u64::from(request.skip))
                .limit(i64::from(request.page_size + 1))
                .batch_size(request.page_size + 1)
                .max_time(MONGO_OPERATION_TIMEOUT)
                .await
                .map_err(mongo_read_error)?;
            collect_page(&mut cursor, request.skip, request.page_size).await
        })
        .await
    }

    pub async fn mongo_aggregate(
        &self,
        owner: &str,
        request: MongoAggregateRequest,
    ) -> AppResult<MongoDocumentPage> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        validate_page(request.skip, request.page_size)?;
        let mut pipeline = parse_pipeline(&request.pipeline_json)?;
        pipeline.push(doc! { "$skip": i64::from(request.skip) });
        pipeline.push(doc! { "$limit": i64::from(request.page_size + 1) });
        self.mongo_operation(&connection, false, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.aggregate(&request, pipeline).await;
            }
            let collection = connection
                .modern()?
                .database(&request.database)
                .collection::<Document>(&request.collection);
            let mut cursor = collection
                .aggregate(pipeline)
                .max_time(MONGO_OPERATION_TIMEOUT)
                .await
                .map_err(mongo_read_error)?;
            collect_page(&mut cursor, request.skip, request.page_size).await
        })
        .await
    }

    pub async fn mutate_mongo_document(
        &self,
        owner: &str,
        request: MongoDocumentMutationRequest,
    ) -> AppResult<MongoDocumentMutationResult> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        if let Some(legacy) = &connection.legacy {
            return self
                .mongo_operation(&connection, true, legacy.mutate_document(request))
                .await;
        }
        let collection = connection
            .modern()?
            .database(&request.database)
            .collection::<Document>(&request.collection);
        self.mongo_operation(&connection, true, async {
            match request.mutation {
                MongoDocumentMutation::Insert { document_json } => {
                    let document = parse_document("documentJson", &document_json)?;
                    ensure_document_size(&document)?;
                    let id = collection
                        .insert_one(document)
                        .await
                        .map_err(mongo_write_error)?
                        .inserted_id;
                    Ok(MongoDocumentMutationResult {
                        affected_count: 1,
                        document_id_json: Some(canonical_value(id)?),
                    })
                }
                MongoDocumentMutation::InsertMany { documents_json } => {
                    let documents = parse_documents(&documents_json)?;
                    let count = documents.len() as u64;
                    collection
                        .insert_many(documents)
                        .await
                        .map_err(mongo_write_error)?;
                    Ok(MongoDocumentMutationResult {
                        affected_count: count,
                        document_id_json: None,
                    })
                }
                MongoDocumentMutation::Replace {
                    id_json,
                    document_json,
                } => {
                    let id = parse_id_value(&id_json)?;
                    let document = parse_document("documentJson", &document_json)?;
                    ensure_document_size(&document)?;
                    let document_id = document.get("_id").cloned().ok_or_else(|| {
                        domain::invalid("documentJson", "更新文档必须保留现有 _id 字段")
                    })?;
                    if document_id != id {
                        return Err(domain::invalid(
                            "documentJson",
                            "更新文档的 _id 必须与目标文档一致",
                        ));
                    }
                    let result = collection
                        .replace_one(id_filter(id), document)
                        .await
                        .map_err(mongo_write_error)?;
                    if result.matched_count != 1 {
                        return Err(AppErrorDto::new(
                            "database.not_found",
                            "目标 MongoDB 文档已不存在，请刷新后重试",
                        ));
                    }
                    Ok(MongoDocumentMutationResult {
                        affected_count: result.modified_count,
                        document_id_json: Some(canonical_value(document_id)?),
                    })
                }
                MongoDocumentMutation::Delete { id_json } => {
                    let id = parse_id_value(&id_json)?;
                    let result = collection
                        .delete_one(id_filter(id))
                        .await
                        .map_err(mongo_write_error)?;
                    if result.deleted_count != 1 {
                        return Err(AppErrorDto::new(
                            "database.not_found",
                            "目标 MongoDB 文档已不存在，请刷新后重试",
                        ));
                    }
                    Ok(MongoDocumentMutationResult {
                        affected_count: result.deleted_count,
                        document_id_json: None,
                    })
                }
            }
        })
        .await
    }

    pub async fn mongo_indexes(
        &self,
        owner: &str,
        request: MongoIndexListRequest,
    ) -> AppResult<Vec<MongoIndexView>> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        self.mongo_operation(&connection, false, async {
            if let Some(legacy) = &connection.legacy {
                return legacy.indexes(&request).await;
            }
            let collection = connection
                .modern()?
                .database(&request.database)
                .collection::<Document>(&request.collection);
            let mut cursor = collection
                .list_indexes()
                .batch_size(32)
                .max_time(MONGO_OPERATION_TIMEOUT)
                .await
                .map_err(mongo_read_error)?;
            let mut indexes = Vec::new();
            let mut bytes = 0usize;
            while let Some(index) = cursor.try_next().await.map_err(mongo_read_error)? {
                if indexes.len() >= MONGO_INDEX_LIMIT {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "MongoDB 索引列表超过 128 项上限",
                    ));
                }
                let definition = mongodb::bson::serialize_to_document(&index).map_err(|_| {
                    AppErrorDto::new("database.invalid_response", "索引定义无法序列化")
                })?;
                let definition_json = canonical_document(definition)?;
                bytes = bytes.saturating_add(definition_json.len());
                if bytes > MONGO_RESPONSE_BYTES {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "MongoDB 索引定义超过响应大小上限",
                    ));
                }
                let name = index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.clone())
                    .ok_or_else(|| AppErrorDto::new("database.invalid_response", "索引名称无效"))?;
                indexes.push(MongoIndexView {
                    name,
                    definition_json,
                });
            }
            Ok(indexes)
        })
        .await
    }

    pub async fn mutate_mongo_index(
        &self,
        owner: &str,
        request: MongoIndexMutationRequest,
    ) -> AppResult<()> {
        self.accepting()?;
        let connection = self.connected_mongo(owner, &request.connection_id)?;
        validate_mongo_database(&request.database)?;
        validate_mongo_collection(&request.collection)?;
        if let Some(legacy) = &connection.legacy {
            return self
                .mongo_operation(&connection, true, legacy.mutate_index(request))
                .await;
        }
        let collection = connection
            .modern()?
            .database(&request.database)
            .collection::<Document>(&request.collection);
        self.mongo_operation(&connection, true, async {
            match request.action {
                MongoIndexAction::Create {
                    keys_json,
                    name,
                    unique,
                } => {
                    if let Some(name) = name.as_deref() {
                        validate_index_name(name)?;
                    }
                    let keys = parse_index_keys(&keys_json)?;
                    let options = IndexOptions::builder().name(name).unique(unique).build();
                    let model = IndexModel::builder().keys(keys).options(options).build();
                    collection
                        .create_index(model)
                        .await
                        .map(|_| ())
                        .map_err(mongo_write_error)
                }
                MongoIndexAction::Drop { name } => {
                    validate_index_name(&name)?;
                    collection
                        .drop_index(name)
                        .await
                        .map(|_| ())
                        .map_err(mongo_write_error)
                }
            }
        })
        .await
    }
}

async fn collect_page(
    cursor: &mut mongodb::Cursor<Document>,
    skip: u32,
    page_size: u32,
) -> AppResult<MongoDocumentPage> {
    let mut documents_json = Vec::new();
    let mut response_bytes = 0usize;
    let mut has_more = false;
    while let Some(document) = cursor.try_next().await.map_err(mongo_read_error)? {
        if documents_json.len() >= page_size as usize {
            has_more = true;
            break;
        }
        let encoded = canonical_document(document)?;
        response_bytes = response_bytes.saturating_add(encoded.len());
        if response_bytes > MONGO_RESPONSE_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "MongoDB 文档页超过 2 MiB 响应上限，请缩小分页或投影字段",
            ));
        }
        documents_json.push(encoded);
    }
    Ok(MongoDocumentPage {
        documents_json,
        skip,
        has_more,
    })
}

fn parse_document(field: &str, input: &str) -> AppResult<Document> {
    if input.len() > MONGO_DOCUMENT_BYTES {
        return Err(domain::invalid(
            field,
            "Canonical Extended JSON 文档不能超过 1 MiB",
        ));
    }
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| domain::invalid(field, "Extended JSON 格式无效"))?;
    let bson =
        Bson::try_from(value).map_err(|_| domain::invalid(field, "Extended JSON 类型无效"))?;
    let document = bson
        .as_document()
        .cloned()
        .ok_or_else(|| domain::invalid(field, "MongoDB 文档必须是 JSON 对象"))?;
    ensure_document_size(&document)?;
    Ok(document)
}

fn parse_documents(input: &str) -> AppResult<Vec<Document>> {
    if input.len() > MONGO_RESPONSE_BYTES {
        return Err(domain::invalid("documentsJson", "导入数据不能超过 2 MiB"));
    }
    let values: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| domain::invalid("documentsJson", "Extended JSON 数组格式无效"))?;
    let values = values
        .as_array()
        .ok_or_else(|| domain::invalid("documentsJson", "导入内容必须是 Extended JSON 数组"))?;
    if values.is_empty() || values.len() > MONGO_PAGE_SIZE as usize {
        return Err(domain::invalid(
            "documentsJson",
            "每次导入必须包含 1—50 个文档",
        ));
    }
    values
        .iter()
        .map(|value| {
            let bson = Bson::try_from(value.clone())
                .map_err(|_| domain::invalid("documentsJson", "Extended JSON 文档类型无效"))?;
            let document = bson.as_document().cloned().ok_or_else(|| {
                domain::invalid("documentsJson", "导入数组中的每一项都必须是文档")
            })?;
            ensure_document_size(&document)?;
            Ok(document)
        })
        .collect()
}

fn parse_id_value(input: &str) -> AppResult<Bson> {
    if input.len() > MONGO_QUERY_BYTES {
        return Err(domain::invalid("idJson", "文档标识不能超过 64 KiB"));
    }
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| domain::invalid("idJson", "_id Extended JSON 格式无效"))?;
    Bson::try_from(value).map_err(|_| domain::invalid("idJson", "_id Extended JSON 类型无效"))
}

fn id_filter(id: Bson) -> Document {
    [("_id".to_owned(), id)].into_iter().collect()
}

fn parse_query_document(field: &str, input: &str) -> AppResult<Document> {
    if input.len() > MONGO_QUERY_BYTES {
        return Err(domain::invalid(field, "MongoDB 查询 JSON 不能超过 64 KiB"));
    }
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| domain::invalid(field, "MongoDB 查询 JSON 格式无效"))?;
    let bson =
        Bson::try_from(value).map_err(|_| domain::invalid(field, "Extended JSON 查询类型无效"))?;
    let document = bson
        .as_document()
        .cloned()
        .ok_or_else(|| domain::invalid(field, "MongoDB 查询必须是 JSON 对象"))?;
    validate_query_operators(&Bson::Document(document.clone()), 0)?;
    Ok(document)
}

fn parse_sort_document(input: &str) -> AppResult<Document> {
    if input.trim().is_empty() {
        return Ok(Document::new());
    }
    let document = parse_query_document("sortJson", input)?;
    if document.is_empty()
        || document.iter().any(|(key, value)| {
            key.starts_with('$') || !matches!(value, Bson::Int32(1 | -1) | Bson::Int64(1 | -1))
        })
    {
        return Err(domain::invalid(
            "sortJson",
            "排序必须是字段名到 1 或 -1 的映射",
        ));
    }
    Ok(document)
}

fn parse_pipeline(input: &str) -> AppResult<Vec<Document>> {
    if input.len() > MONGO_QUERY_BYTES {
        return Err(domain::invalid(
            "pipelineJson",
            "MongoDB 聚合 JSON 不能超过 64 KiB",
        ));
    }
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| domain::invalid("pipelineJson", "聚合管道 JSON 格式无效"))?;
    let stages = value
        .as_array()
        .ok_or_else(|| domain::invalid("pipelineJson", "聚合管道必须是 JSON 数组"))?;
    if stages.is_empty() || stages.len() > MONGO_PIPELINE_STAGES {
        return Err(domain::invalid(
            "pipelineJson",
            "聚合管道必须包含 1—20 个阶段",
        ));
    }
    let mut pipeline = Vec::with_capacity(stages.len());
    for stage in stages {
        let bson = Bson::try_from(stage.clone())
            .map_err(|_| domain::invalid("pipelineJson", "聚合阶段类型无效"))?;
        let document = bson
            .as_document()
            .cloned()
            .ok_or_else(|| domain::invalid("pipelineJson", "每个聚合阶段必须是 JSON 对象"))?;
        if document.len() != 1 {
            return Err(domain::invalid(
                "pipelineJson",
                "每个聚合阶段必须且只能有一个操作符",
            ));
        }
        let (stage_name, body) = document
            .iter()
            .next()
            .ok_or_else(|| domain::invalid("pipelineJson", "聚合阶段不能为空"))?;
        if !matches!(
            stage_name.as_str(),
            "$match"
                | "$sort"
                | "$skip"
                | "$limit"
                | "$unwind"
                | "$project"
                | "$addFields"
                | "$set"
                | "$unset"
                | "$replaceRoot"
                | "$replaceWith"
                | "$group"
                | "$count"
        ) {
            return Err(domain::invalid(
                "pipelineJson",
                "聚合管道包含不支持的阶段；写入、JavaScript 与服务端文件阶段均禁止",
            ));
        }
        match stage_name.as_str() {
            "$match" => {
                let filter = body
                    .as_document()
                    .ok_or_else(|| domain::invalid("pipelineJson", "$match 阶段必须是对象"))?;
                validate_query_operators(&Bson::Document(filter.clone()), 0)?;
            }
            "$sort" => {
                let sort = body
                    .as_document()
                    .ok_or_else(|| domain::invalid("pipelineJson", "$sort 阶段必须是对象"))?;
                if sort.is_empty()
                    || sort.iter().any(|(key, value)| {
                        key.starts_with('$')
                            || !matches!(value, Bson::Int32(1 | -1) | Bson::Int64(1 | -1))
                    })
                {
                    return Err(domain::invalid(
                        "pipelineJson",
                        "$sort 只接受字段排序 1 或 -1",
                    ));
                }
            }
            "$skip" | "$limit" => {
                let value = body.as_i64().filter(|value| *value >= 0).ok_or_else(|| {
                    domain::invalid("pipelineJson", "$skip/$limit 必须是非负整数")
                })?;
                let maximum = if stage_name == "$skip" {
                    i64::from(MONGO_SKIP_LIMIT)
                } else {
                    1_000
                };
                if value > maximum {
                    return Err(domain::invalid("pipelineJson", "$skip/$limit 超出安全上限"));
                }
            }
            "$count" => {
                let name = body.as_str().unwrap_or_default();
                if !valid_field_name(name) {
                    return Err(domain::invalid("pipelineJson", "$count 字段名无效"));
                }
            }
            _ => validate_aggregate_expression(body, 0)?,
        }
        pipeline.push(document);
    }
    Ok(pipeline)
}

fn validate_query_operators(value: &Bson, depth: usize) -> AppResult<()> {
    if depth > MONGO_DOCUMENT_DEPTH {
        return Err(domain::invalid("filterJson", "MongoDB 查询嵌套超过 32 层"));
    }
    match value {
        Bson::Document(document) => {
            for (key, child) in document {
                if key.starts_with('$')
                    && !matches!(
                        key.as_str(),
                        "$and"
                            | "$or"
                            | "$nor"
                            | "$eq"
                            | "$ne"
                            | "$gt"
                            | "$gte"
                            | "$lt"
                            | "$lte"
                            | "$in"
                            | "$nin"
                            | "$exists"
                            | "$type"
                            | "$regex"
                            | "$options"
                            | "$elemMatch"
                            | "$all"
                            | "$size"
                            | "$not"
                            | "$mod"
                            | "$bitsAllSet"
                            | "$bitsAnySet"
                    )
                {
                    return Err(domain::invalid(
                        "filterJson",
                        "查询包含不支持的操作符；JavaScript 执行器禁止使用",
                    ));
                }
                validate_query_operators(child, depth + 1)?;
            }
        }
        Bson::Array(values) => {
            for child in values {
                validate_query_operators(child, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_aggregate_expression(value: &Bson, depth: usize) -> AppResult<()> {
    if depth > MONGO_DOCUMENT_DEPTH {
        return Err(domain::invalid("pipelineJson", "聚合表达式嵌套超过 32 层"));
    }
    match value {
        Bson::Document(document) => {
            for (key, child) in document {
                if key.starts_with('$')
                    && !matches!(
                        key.as_str(),
                        "$abs"
                            | "$add"
                            | "$and"
                            | "$arrayElemAt"
                            | "$ceil"
                            | "$concat"
                            | "$cond"
                            | "$divide"
                            | "$eq"
                            | "$floor"
                            | "$gt"
                            | "$gte"
                            | "$ifNull"
                            | "$in"
                            | "$literal"
                            | "$lt"
                            | "$lte"
                            | "$max"
                            | "$min"
                            | "$mod"
                            | "$multiply"
                            | "$ne"
                            | "$not"
                            | "$or"
                            | "$size"
                            | "$slice"
                            | "$subtract"
                            | "$sum"
                            | "$toInt"
                            | "$toLong"
                            | "$toString"
                            | "$type"
                            | "$year"
                            | "$month"
                            | "$dayOfMonth"
                            | "$first"
                            | "$last"
                            | "$push"
                            | "$addToSet"
                            | "$mergeObjects"
                            | "$nin"
                    )
                {
                    return Err(domain::invalid(
                        "pipelineJson",
                        "聚合表达式包含不支持的操作符；JavaScript 执行器禁止使用",
                    ));
                }
                validate_aggregate_expression(child, depth + 1)?;
            }
        }
        Bson::Array(values) => {
            for child in values {
                validate_aggregate_expression(child, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_index_keys(input: &str) -> AppResult<Document> {
    let keys = parse_query_document("keysJson", input)?;
    if keys.is_empty()
        || keys
            .iter()
            .any(|(key, value)| !valid_field_name(key) || !valid_index_value(value))
    {
        return Err(domain::invalid(
            "keysJson",
            "索引字段值仅支持 1、-1、text、2dsphere 或 hashed",
        ));
    }
    Ok(keys)
}

fn valid_index_value(value: &Bson) -> bool {
    match value {
        Bson::Int32(1 | -1) | Bson::Int64(1 | -1) => true,
        Bson::String(value) => matches!(value.as_str(), "text" | "2dsphere" | "hashed"),
        _ => false,
    }
}

fn ensure_document_size(document: &Document) -> AppResult<()> {
    let bytes = document
        .to_vec()
        .map_err(|_| domain::invalid("documentJson", "MongoDB 文档 BSON 编码失败"))?;
    if bytes.len() > MONGO_DOCUMENT_BYTES {
        return Err(domain::invalid(
            "documentJson",
            "单个 MongoDB 文档不能超过 1 MiB",
        ));
    }
    Ok(())
}

fn canonical_document(document: Document) -> AppResult<String> {
    canonical_value(Bson::Document(document))
}

fn canonical_value(value: Bson) -> AppResult<String> {
    serde_json::to_string(&value.into_canonical_extjson()).map_err(|_| {
        AppErrorDto::new(
            "database.invalid_response",
            "MongoDB Extended JSON 序列化失败",
        )
    })
}

fn validate_page(skip: u32, page_size: u32) -> AppResult<()> {
    if skip > MONGO_SKIP_LIMIT || !(1..=MONGO_PAGE_SIZE).contains(&page_size) {
        return Err(domain::invalid(
            "pageSize",
            "分页范围无效；每页最多 50 条且偏移最多 100000",
        ));
    }
    Ok(())
}

pub(super) fn validate_mongo_database(name: &str) -> AppResult<()> {
    if name.is_empty()
        || name.len() > 63
        || name.chars().any(|value| {
            value.is_control()
                || matches!(
                    value,
                    '/' | '\\' | '.' | ' ' | '"' | '$' | '*' | '<' | '>' | ':' | '|' | '?'
                )
        })
    {
        return Err(domain::invalid("database", "MongoDB 数据库名称无效"));
    }
    Ok(())
}

fn validate_mongo_collection(name: &str) -> AppResult<()> {
    if name.is_empty()
        || name.len() > 120
        || name.starts_with("system.")
        || name.contains('\0')
        || name.chars().any(char::is_control)
    {
        return Err(domain::invalid(
            "collection",
            "MongoDB 集合名称无效或属于系统集合",
        ));
    }
    Ok(())
}

fn validate_index_name(name: &str) -> AppResult<()> {
    if name.is_empty()
        || name.len() > 127
        || name
            .chars()
            .any(|value| value.is_control() || value == '\0')
    {
        return Err(domain::invalid(
            "name",
            "MongoDB 索引名称应为 1—127 个非控制字符",
        ));
    }
    Ok(())
}

fn valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with('$')
        && !name.contains('\0')
        && !name.chars().any(char::is_control)
}

fn mongo_cancelled(is_write: bool) -> AppErrorDto {
    if is_write {
        AppErrorDto::new(
            "database.execution_unknown",
            "MongoDB 连接关闭时写入正在执行，无法确认是否已生效；请刷新核对",
        )
    } else {
        cancelled()
    }
}

fn incompatible_mongo_server() -> AppErrorDto {
    // mongodb 3.9.1 requires wire version 9 (MongoDB 4.4).
    AppErrorDto::new(
        "database.unsupported_server_version",
        "MongoDB 版本不兼容：当前驱动需要 MongoDB 4.4 或更高版本",
    )
}

fn mongo_selection_version_incompatible(message: &str) -> bool {
    // SDAM wraps handshake incompatibility inside a server-selection message.
    // Return fixed text so endpoint details and other server text stay private.
    let message = message.to_ascii_lowercase();
    message.contains("wire version") && message.contains("driver requires")
}

fn mongo_connect_error(error: mongodb::error::Error) -> AppErrorDto {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => AppErrorDto::new(
            "database.auth_failed",
            "MongoDB 认证失败，请检查用户名、密码与认证数据库",
        ),
        ErrorKind::InvalidTlsConfig { .. } => {
            AppErrorDto::new("database.tls_failed", "MongoDB TLS 配置或证书校验失败")
        }
        ErrorKind::IncompatibleServer { .. } => incompatible_mongo_server(),
        ErrorKind::ServerSelection { message, .. }
            if mongo_selection_version_incompatible(message) =>
        {
            incompatible_mongo_server()
        }
        ErrorKind::ServerSelection { .. } | ErrorKind::DnsResolve { .. } | ErrorKind::Io(_) => {
            AppErrorDto::new(
                "database.connection_failed",
                "MongoDB 连接失败，请检查地址、端口与服务状态",
            )
            .retryable()
        }
        _ => AppErrorDto::new(
            "database.connection_failed",
            "MongoDB 连接失败，请检查地址、端口、TLS 与服务状态",
        )
        .retryable(),
    }
}

fn mongo_read_error(error: mongodb::error::Error) -> AppErrorDto {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => {
            AppErrorDto::new("database.auth_failed", "MongoDB 认证失败")
        }
        ErrorKind::InvalidTlsConfig { .. } => {
            AppErrorDto::new("database.tls_failed", "MongoDB TLS 配置或证书校验失败")
        }
        ErrorKind::Command(command) if command.code == 13 => {
            AppErrorDto::new("database.permission_denied", "MongoDB 账号权限不足")
        }
        ErrorKind::Command(command) if command.code == 50 => {
            AppErrorDto::new("database.timeout", "MongoDB 服务器操作超时").retryable()
        }
        ErrorKind::ServerSelection { .. }
        | ErrorKind::DnsResolve { .. }
        | ErrorKind::Io(_)
        | ErrorKind::ConnectionPoolCleared { .. } => AppErrorDto::new(
            "database.connection_failed",
            "MongoDB 连接中断，读取操作未完成",
        )
        .retryable(),
        _ => AppErrorDto::new(
            "database.query_failed",
            "MongoDB 查询失败，请检查查询语法与账号权限",
        ),
    }
}

fn mongo_write_error(error: mongodb::error::Error) -> AppErrorDto {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => {
            AppErrorDto::new("database.auth_failed", "MongoDB 认证失败")
        }
        ErrorKind::Write(WriteFailure::WriteError(write_error)) if write_error.code == 13 => {
            AppErrorDto::new("database.permission_denied", "MongoDB 账号权限不足")
        }
        ErrorKind::Write(WriteFailure::WriteError(write_error)) if write_error.code == 11000 => {
            AppErrorDto::new("database.conflict", "MongoDB 写入违反唯一索引约束")
        }
        ErrorKind::InsertMany(error)
            if error.write_errors.as_ref().is_some_and(|errors| {
                errors.iter().any(|write_error| write_error.code == 11000)
            }) =>
        {
            AppErrorDto::new(
                "database.conflict",
                "MongoDB 批量写入遇到唯一索引冲突；部分文档可能已插入，请刷新核对后再操作",
            )
        }
        ErrorKind::Command(command) if command.code == 13 => {
            AppErrorDto::new("database.permission_denied", "MongoDB 账号权限不足")
        }
        ErrorKind::Command(command) if command.code == 11000 => {
            AppErrorDto::new("database.conflict", "MongoDB 写入违反唯一索引约束")
        }
        ErrorKind::Command(command) if command.code == 50 => AppErrorDto::new(
            "database.execution_unknown",
            "MongoDB 写入超时，无法确认是否已生效；请刷新核对后再操作",
        ),
        ErrorKind::ServerSelection { .. }
        | ErrorKind::DnsResolve { .. }
        | ErrorKind::Io(_)
        | ErrorKind::ConnectionPoolCleared { .. } => AppErrorDto::new(
            "database.execution_unknown",
            "MongoDB 连接中断，无法确认写入是否已生效；请刷新核对，勿直接重放",
        )
        .retryable(),
        _ => AppErrorDto::new(
            "database.write_failed",
            "MongoDB 写入失败，请检查数据、索引与账号权限",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{DateTime, Decimal128, oid::ObjectId};
    use std::str::FromStr;

    #[test]
    fn object_commands_restrict_view_writes_and_bound_function_definitions() {
        let request = |action| MongoCollectionMutationRequest {
            connection_id: uuid::Uuid::new_v4().to_string(),
            database: "fixture".into(),
            collection: "sample".into(),
            action,
        };
        let view = mongo_object_command(&request(MongoCollectionAction::CreateView {
            view_on: "source".into(),
            pipeline_json: "[]".into(),
        }))
        .expect("empty view pipeline");
        assert_eq!(view.get_str("viewOn").expect("source"), "source");
        for pipeline in [r#"[{"$out":"victim"}]"#, r#"[{"$merge":"victim"}]"#, "{}"] {
            assert!(
                mongo_object_command(&request(MongoCollectionAction::CreateView {
                    view_on: "source".into(),
                    pipeline_json: pipeline.into()
                }))
                .is_err()
            );
        }
        assert!(
            mongo_object_command(&request(MongoCollectionAction::CreateView {
                view_on: "source".into(),
                pipeline_json: format!("{}[]", " ".repeat(MONGO_QUERY_BYTES))
            }))
            .is_err()
        );
        for body in [
            String::new(),
            "x".repeat(MONGO_QUERY_BYTES + 1),
            "function(){\0}".into(),
        ] {
            assert!(
                mongo_object_command(&request(MongoCollectionAction::CreateFunction { body }))
                    .is_err()
            );
        }
        let command = mongo_object_command(&request(MongoCollectionAction::CreateFunction {
            body: "function(){return 1;}".into(),
        }))
        .expect("store function");
        assert_eq!(command.get_str("insert").expect("insert"), "system.js");
        assert!(!command.contains_key("eval"));
        let stored = command.get_array("documents").expect("documents")[0]
            .as_document()
            .expect("function");
        assert!(matches!(stored.get("value"), Some(Bson::JavaScriptCode(_))));
        let drop = mongo_object_command(&request(MongoCollectionAction::DropFunction))
            .expect("delete function");
        assert_eq!(drop.get_str("delete").expect("delete"), "system.js");
        assert_eq!(
            drop.get_array("deletes").expect("deletes")[0]
                .as_document()
                .expect("delete")
                .get_i32("limit")
                .expect("limit"),
            1
        );
        assert!(serde_json::from_value::<MongoCollectionMutationRequest>(serde_json::json!({"connectionId":"id","database":"db","collection":"name","action":{"createFunction":{"body":"function(){}","execute":true}}})).is_err());
    }

    #[test]
    fn mongo_deployments_validate_server_type_and_resolve_only_advertised_primary() {
        let seed = ServerAddress::parse("seed:27017").expect("seed");
        assert!(
            mongo_primary_target(&doc! {}, MongoDeployment::Standalone, &seed)
                .expect("standalone")
                .is_none()
        );
        assert!(
            mongo_primary_target(
                &doc! { "msg": "isdbgrid" },
                MongoDeployment::ShardCluster,
                &seed
            )
            .expect("mongos")
            .is_none()
        );
        assert!(mongo_primary_target(&doc! {}, MongoDeployment::ShardCluster, &seed).is_err());
        assert!(
            mongo_primary_target(
                &doc! { "msg": "isdbgrid" },
                MongoDeployment::Standalone,
                &seed
            )
            .is_err()
        );
        let mut hello = doc! { "setName": "rs", "primary": "primary:27017", "hosts": ["seed:27017", "primary:27017"], "isWritablePrimary": false };
        assert_eq!(
            mongo_primary_target(&hello, MongoDeployment::ReplicaSet, &seed).expect("primary"),
            Some(ServerAddress::parse("primary:27017").expect("address"))
        );
        assert!(mongo_primary_target(&hello, MongoDeployment::Standalone, &seed).is_err());
        // An SSH-forwarded or aliased primary stays on its authorized seed endpoint.
        hello.insert("isWritablePrimary", true);
        assert!(
            mongo_primary_target(&hello, MongoDeployment::ReplicaSet, &seed)
                .expect("already primary")
                .is_none()
        );
        hello.insert("primary", "not-a-member:27017");
        assert!(mongo_primary_target(&hello, MongoDeployment::ReplicaSet, &seed).is_err());
        hello.remove("primary");
        assert!(mongo_primary_target(&hello, MongoDeployment::ReplicaSet, &seed).is_err());
        hello.insert("hosts", vec!["seed:27017"; MONGO_MEMBER_LIMIT + 1]);
        assert!(mongo_primary_target(&hello, MongoDeployment::ReplicaSet, &seed).is_err());
    }

    #[test]
    fn canonical_extended_json_preserves_native_bson_types() {
        let id = ObjectId::new();
        let document = doc! {
            "_id": id,
            "date": DateTime::from_millis(1_725_000_000_123),
            "int64": Bson::Int64(9_007_199_254_740_993),
            "decimal": Decimal128::from_str("12345678901234567890.12345678").expect("decimal"),
        };
        let encoded = canonical_document(document).expect("canonical JSON");
        assert!(encoded.contains("$oid"));
        assert!(encoded.contains("$numberLong"));
        assert!(encoded.contains("$numberDecimal"));
        let reparsed = parse_document("documentJson", &encoded).expect("round trip");
        assert_eq!(reparsed.get_object_id("_id").expect("object id"), id);
        assert_eq!(
            reparsed.get_i64("int64").expect("i64"),
            9_007_199_254_740_993
        );
    }

    #[test]
    fn query_and_aggregate_reject_javascript_and_write_stages() {
        assert!(parse_query_document("filterJson", r#"{"x":{"$gt":1}}"#).is_ok());
        assert!(parse_query_document("filterJson", r#"{"$where":"return true"}"#).is_err());
        assert!(parse_pipeline(r#"[{"$match":{"x":{"$gt":1}}}]"#).is_ok());
        assert!(
            parse_pipeline(r#"[{"$addFields":{"x":{"$function":{"body":"return 1"}}}}]"#).is_err()
        );
        assert!(parse_pipeline(r#"[{"$out":"other"}]"#).is_err());
    }

    #[test]
    fn mongo_names_sort_page_and_index_bounds_are_checked() {
        assert!(validate_mongo_database("toolbox").is_ok());
        assert!(validate_mongo_database("bad.name").is_err());
        assert!(validate_mongo_collection("records").is_ok());
        assert!(validate_mongo_collection("system.users").is_err());
        assert!(validate_page(100_000, 50).is_ok());
        assert!(validate_page(100_001, 50).is_err());
        assert!(parse_sort_document(r#"{"createdAt":-1}"#).is_ok());
        assert!(parse_sort_document(r#"{"createdAt":{"$meta":"textScore"}}"#).is_err());
        assert!(parse_index_keys(r#"{"createdAt":-1,"name":"text"}"#).is_ok());
        assert!(parse_index_keys(r#"{"name":"$where"}"#).is_err());
    }

    #[tokio::test]
    #[ignore = "requires task-owned single-member MongoDB replica fixture"]
    async fn isolated_mongo_replica_options_honor_none_reject_wrong_type_and_release_budget() {
        assert_mongo_no_auth_connection_options(MongoDeployment::ReplicaSet).await;
    }

    #[tokio::test]
    #[ignore = "requires task-owned standalone MongoDB without authentication"]
    async fn isolated_mongo_standalone_options_honor_none_and_legacy_default_username() {
        assert_mongo_no_auth_connection_options(MongoDeployment::Standalone).await;
    }

    async fn assert_mongo_no_auth_connection_options(deployment: MongoDeployment) {
        use crate::infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        };
        let port = std::env::var("MONGO_OPTIONS_TEST_PORT")
            .or_else(|_| std::env::var("MONGO_REPLICA_TEST_PORT"))
            .expect("fixture port")
            .parse::<u16>()
            .expect("port");
        let directory = tempfile::tempdir().expect("temporary persistence");
        let persistence = Persistence::for_test(
            &directory.path().join("mongo.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            crate::tasks::TaskRegistry::default(),
            blocking,
        );
        let mut config = domain::config();
        config.engine = DatabaseEngine::MongoDb;
        config.host = "127.0.0.1".into();
        config.port = port;
        config.mongo = Some(domain::MongoConnectionOptions {
            deployment,
            authentication: MongoAuthentication::None,
        });
        config.username = "must-be-ignored".into();
        config.connect_timeout_seconds = 5;
        let saved = service
            .save(
                "main",
                domain::SaveDatabaseConnectionRequest {
                    id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Clear,
                    ssh_credentials: None,
                },
            )
            .await
            .expect("save None profile");
        let request = |config| TestDatabaseConnectionRequest {
            config,
            saved_connection_id: Some(saved.id.clone()),
            operation_id: uuid::Uuid::new_v4().to_string(),
            password: DatabasePasswordChange::Replace("must-be-ignored".into()),
            ssh_credentials: None,
        };
        service
            .test("main", request(config.clone()))
            .await
            .expect("None ignores stale user and password");
        let mut legacy = config.clone();
        legacy.mongo = None;
        let mut legacy_request = request(legacy);
        legacy_request.password = DatabasePasswordChange::Clear;
        service
            .test("main", legacy_request)
            .await
            .expect("legacy connection without password must not authenticate a default username");
        for wrong_deployment in [
            MongoDeployment::Standalone,
            MongoDeployment::ShardCluster,
            MongoDeployment::ReplicaSet,
        ]
        .into_iter()
        .filter(|candidate| *candidate != deployment)
        {
            let mut wrong = config.clone();
            wrong.mongo.as_mut().expect("options").deployment = wrong_deployment;
            assert_eq!(
                service
                    .test("main", request(wrong))
                    .await
                    .expect_err("wrong topology")
                    .field
                    .as_deref(),
                Some("mongo")
            );
        }
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS
        );
        service
            .connect("main", &saved.id)
            .await
            .expect("connect replica primary");
        assert_eq!(
            service
                .connected_mongo("main", &saved.id)
                .expect("connection")
                .cli_endpoint,
            ("127.0.0.1".into(), port)
        );
        let physical = if service
            .connected_mongo("main", &saved.id)
            .expect("connection")
            .legacy
            .is_some()
        {
            1
        } else {
            3
        };
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS - physical
        );
        service.close("main", &saved.id).await.expect("close");
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS
        );
        service.shutdown();
        service.wait_for_shutdown().await;
    }

    #[tokio::test]
    #[ignore = "requires isolated MongoDB 8.0/7.0 from the P12 fixture"]
    async fn isolated_mongo_connection_covers_extended_json_crud_indexes_and_close() {
        use crate::infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        };

        let port: u16 = std::env::var("MONGO_TEST_PORT")
            .expect("isolated MongoDB port")
            .parse()
            .expect("fixture port");
        let username = std::env::var("MONGO_TEST_USERNAME").expect("fixture username");
        let password = std::env::var("MONGO_TEST_PASSWORD").expect("fixture password");
        let directory = tempfile::tempdir().expect("temporary persistence");
        let persistence = Persistence::for_test(
            &directory.path().join("mongo.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            crate::tasks::TaskRegistry::default(),
            blocking,
        );
        let mut config = domain::config();
        config.name = "P12 isolated MongoDB".into();
        config.mongo = Some(domain::MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::Password,
        });
        config.engine = DatabaseEngine::MongoDb;
        config.mongo_database = Some("toolbox_p12".into());
        config.mongo_auth_database = Some("admin".into());
        config.host = "127.0.0.1".into();
        config.port = port;
        config.username = username;
        config.connect_timeout_seconds = 5;
        let saved = service
            .save(
                "main",
                super::super::domain::SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Replace(password.clone()),
                },
            )
            .await
            .expect("save MongoDB profile");

        let probe = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Replace(password.clone()),
                },
            )
            .await
            .expect("test isolated MongoDB connection");
        assert!(probe.databases.iter().any(|name| name == "admin"));
        assert!(service.0.mongo.connections.read().is_empty());
        let mut legacy = config.clone();
        legacy.mongo = None;
        service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: Some(saved.id.clone()),
                    config: legacy,
                    password: DatabasePasswordChange::Keep,
                },
            )
            .await
            .expect("legacy saved password still authenticates");

        let auth_error = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: Some(saved.id.clone()),
                    config: config.clone(),
                    password: DatabasePasswordChange::Replace("incorrect isolated password".into()),
                },
            )
            .await
            .expect_err("invalid password must fail");
        assert_eq!(auth_error.code, "database.auth_failed");

        let cancellation_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local MongoDB handshake listener");
        let cancellation_port = cancellation_listener
            .local_addr()
            .expect("listener address")
            .port();
        let (accepted_sender, accepted_receiver) = tokio::sync::oneshot::channel();
        let handshake_server = tokio::spawn(async move {
            let Ok((socket, _)) = cancellation_listener.accept().await else {
                return;
            };
            let _ = accepted_sender.send(());
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop(socket);
        });
        let test_operation_id = uuid::Uuid::new_v4().to_string();
        let mut stalled_config = config.clone();
        stalled_config.port = cancellation_port;
        stalled_config.connect_timeout_seconds = 20;
        let test_service = service.clone();
        let stalled_operation_id = test_operation_id.clone();
        let stalled_test = tokio::spawn(async move {
            test_service
                .test(
                    "main",
                    TestDatabaseConnectionRequest {
                        ssh_credentials: None,
                        operation_id: stalled_operation_id,
                        saved_connection_id: None,
                        config: stalled_config,
                        password: DatabasePasswordChange::Replace(password),
                    },
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), accepted_receiver)
            .await
            .expect("MongoDB client should reach the stalled handshake")
            .expect("handshake signal");
        service
            .cancel_test("main", &test_operation_id)
            .await
            .expect("cancel MongoDB connection test");
        assert_eq!(
            stalled_test
                .await
                .expect("connection test task")
                .expect_err("cancelled connection test")
                .code,
            "database.cancelled"
        );
        handshake_server.abort();
        let _ = handshake_server.await;
        assert_eq!(
            service.0.physical_slots.available_permits(),
            super::super::domain::MAX_PHYSICAL_CONNECTIONS
        );

        service
            .connect("main", &saved.id)
            .await
            .expect("connect isolated MongoDB");
        let database = "toolbox_p12";
        let collection = "documents";
        let collection_request = |action| MongoCollectionMutationRequest {
            connection_id: saved.id.clone(),
            database: database.into(),
            collection: collection.into(),
            action,
        };
        service
            .mutate_mongo_collection("main", collection_request(MongoCollectionAction::Create))
            .await
            .expect("create collection");
        assert!(
            service
                .mongo_databases("main", &saved.id)
                .await
                .expect("database names")
                .contains(&database.into())
        );
        assert_eq!(
            service
                .mongo_collections(
                    "main",
                    MongoCollectionRequest {
                        connection_id: saved.id.clone(),
                        database: database.into(),
                    },
                )
                .await
                .expect("collection names")[0]
                .name,
            collection
        );

        let first_id = ObjectId::new();
        let first_id_json = format!(r#"{{"$oid":"{}"}}"#, first_id.to_hex());
        let first_document = format!(
            r#"{{"_id":{},"name":"first","createdAt":{{"$date":{{"$numberLong":"1725000000123"}}}},"big":{{"$numberLong":"9007199254740993"}},"amount":{{"$numberDecimal":"12345678901234567890.12345678"}}}}"#,
            first_id_json
        );
        let inserted = service
            .mutate_mongo_document(
                "main",
                MongoDocumentMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    mutation: MongoDocumentMutation::Insert {
                        document_json: first_document,
                    },
                },
            )
            .await
            .expect("insert BSON document");
        assert_eq!(
            inserted.document_id_json.as_deref(),
            Some(first_id_json.as_str())
        );

        let second_id = ObjectId::new();
        let second_id_json = format!(r#"{{"$oid":"{}"}}"#, second_id.to_hex());
        let second_document = format!(r#"{{"_id":{},"name":"second"}}"#, second_id_json);
        service
            .mutate_mongo_document(
                "main",
                MongoDocumentMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    mutation: MongoDocumentMutation::InsertMany {
                        documents_json: format!("[{second_document}]"),
                    },
                },
            )
            .await
            .expect("insertMany");

        let page_request = |skip| MongoDocumentPageRequest {
            connection_id: saved.id.clone(),
            database: database.into(),
            collection: collection.into(),
            filter_json: "{}".into(),
            sort_json: r#"{"name":1}"#.into(),
            skip,
            page_size: 1,
        };
        let first_page = service
            .mongo_find("main", page_request(0))
            .await
            .expect("first document page");
        assert!(first_page.has_more);
        assert!(first_page.documents_json[0].contains("$numberLong"));
        assert!(first_page.documents_json[0].contains("$numberDecimal"));
        assert!(first_page.documents_json[0].contains("$date"));
        let second_page = service
            .mongo_find("main", page_request(1))
            .await
            .expect("second document page");
        assert_eq!(second_page.documents_json.len(), 1);

        let aggregate = service
            .mongo_aggregate(
                "main",
                MongoAggregateRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    pipeline_json: r#"[{"$match":{"name":"second"}},{"$project":{"name":1}}]"#
                        .into(),
                    skip: 0,
                    page_size: 10,
                },
            )
            .await
            .expect("aggregate documents");
        assert_eq!(aggregate.documents_json.len(), 1);
        assert!(
            service
                .mongo_aggregate(
                    "main",
                    MongoAggregateRequest {
                        connection_id: saved.id.clone(),
                        database: database.into(),
                        collection: collection.into(),
                        pipeline_json: r#"[{"$out":"other"}]"#.into(),
                        skip: 0,
                        page_size: 10,
                    },
                )
                .await
                .is_err()
        );

        let mut replacement = parse_document(
            "documentJson",
            &format!(r#"{{"_id":{},"name":"updated"}}"#, first_id_json),
        )
        .expect("replacement JSON");
        assert_eq!(replacement.get_object_id("_id").expect("_id"), first_id);
        replacement.insert("revision", 2);
        service
            .mutate_mongo_document(
                "main",
                MongoDocumentMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    mutation: MongoDocumentMutation::Replace {
                        id_json: first_id_json.clone(),
                        document_json: canonical_document(replacement)
                            .expect("canonical replacement"),
                    },
                },
            )
            .await
            .expect("replace preserving _id");

        service
            .mutate_mongo_index(
                "main",
                MongoIndexMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoIndexAction::Create {
                        keys_json: r#"{"name":1}"#.into(),
                        name: Some("p12_name_unique".into()),
                        unique: true,
                    },
                },
            )
            .await
            .expect("create unique index");
        assert!(
            service
                .mongo_indexes(
                    "main",
                    MongoIndexListRequest {
                        connection_id: saved.id.clone(),
                        database: database.into(),
                        collection: collection.into(),
                    },
                )
                .await
                .expect("list indexes")
                .iter()
                .any(|index| index.name == "p12_name_unique")
        );
        let duplicate = service
            .mutate_mongo_document(
                "main",
                MongoDocumentMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    mutation: MongoDocumentMutation::Insert {
                        document_json: r#"{"name":"second"}"#.into(),
                    },
                },
            )
            .await
            .expect_err("unique index rejects duplicate");
        assert_eq!(duplicate.code, "database.conflict");
        service
            .mutate_mongo_index(
                "main",
                MongoIndexMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoIndexAction::Drop {
                        name: "p12_name_unique".into(),
                    },
                },
            )
            .await
            .expect("drop index");

        service
            .mutate_mongo_document(
                "main",
                MongoDocumentMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    mutation: MongoDocumentMutation::Delete {
                        id_json: first_id_json,
                    },
                },
            )
            .await
            .expect("delete document by _id");
        let owner_error = service
            .mongo_collections(
                "other-window",
                MongoCollectionRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                },
            )
            .await
            .expect_err("connection is window-owned");
        assert_eq!(owner_error.code, "database.owner_mismatch");
        service
            .mutate_mongo_collection("main", collection_request(MongoCollectionAction::Drop))
            .await
            .expect("drop collection");
        let connection = service
            .connected_mongo("main", &saved.id)
            .expect("live MongoDB connection");
        let timed_out = service
            .mongo_operation(&connection, false, async {
                tokio::time::sleep(MONGO_OPERATION_TIMEOUT + Duration::from_millis(10)).await;
                Ok(())
            })
            .await
            .expect_err("operation exceeds bounded timeout");
        assert_eq!(timed_out.code, "database.timeout");
        drop(connection);
        let active_connection = service
            .connected_mongo("main", &saved.id)
            .expect("connection remains usable after read timeout");
        let operation_service = service.clone();
        let active_operation = tokio::spawn(async move {
            operation_service
                .mongo_operation(&active_connection, false, async {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Ok(())
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let close_started = Instant::now();
        service
            .close("main", &saved.id)
            .await
            .expect("close MongoDB");
        assert!(close_started.elapsed() < MONGO_CLOSE_TIMEOUT);
        assert_eq!(
            active_operation
                .await
                .expect("active operation task")
                .expect_err("connection close cancels active operation")
                .code,
            "database.cancelled"
        );
        assert!(service.mongo_databases("main", &saved.id).await.is_err());
        assert_eq!(
            service.0.physical_slots.available_permits(),
            super::super::domain::MAX_PHYSICAL_CONNECTIONS
        );
        service.shutdown();
        service.wait_for_shutdown().await;
    }
}

fn mongo_object_command(request: &MongoCollectionMutationRequest) -> AppResult<Document> {
    Ok(match &request.action {
        MongoCollectionAction::Create => doc! { "create": &request.collection },
        MongoCollectionAction::Drop => doc! { "drop": &request.collection },
        MongoCollectionAction::CreateView {
            view_on,
            pipeline_json,
        } => {
            validate_mongo_collection(view_on)?;
            if pipeline_json.len() > MONGO_QUERY_BYTES {
                return Err(domain::invalid("pipelineJson", "视图管道不能超过 64 KiB"));
            }
            let empty = serde_json::from_str::<serde_json::Value>(pipeline_json)
                .ok()
                .is_some_and(|v| v.as_array().is_some_and(Vec::is_empty));
            let pipeline = if empty {
                Vec::new()
            } else {
                parse_pipeline(pipeline_json)?
            };
            doc! { "create": &request.collection, "viewOn": view_on, "pipeline": pipeline }
        }
        MongoCollectionAction::CreateFunction { body } => {
            if body.trim().is_empty() || body.len() > MONGO_QUERY_BYTES || body.contains('\0') {
                return Err(domain::invalid("body", "函数正文应为 1—65536 字节有效代码"));
            }
            doc! { "insert": "system.js", "documents": [{ "_id": &request.collection, "value": Bson::JavaScriptCode(body.clone()) }], "ordered": true }
        }
        MongoCollectionAction::DropFunction => {
            doc! { "delete": "system.js", "deletes": [{ "q": { "_id": &request.collection }, "limit": 1 }], "ordered": true }
        }
    })
}

fn invalid_response() -> AppErrorDto {
    AppErrorDto::new("database.invalid_response", "MongoDB 对象元数据无法解析")
}
