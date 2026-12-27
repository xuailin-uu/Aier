use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use futures::{FutureExt, TryStreamExt};
use parking_lot::RwLock;
use sqlx::{
    ConnectOptions, MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode},
};
use std::panic::AssertUnwindSafe;
use tokio::sync::{Mutex, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::domain::*;
use super::sqlite::SqliteRuntime;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::{
    managed_database_repository::ManagedDatabaseRepository,
    terminal_asset_repository::TerminalAssetRepository,
};
use crate::tasks::{TaskRegistry, TaskState};

#[derive(Clone)]
pub(super) enum SqlOpen {
    Session,
    Tested(Vec<String>),
}

// Pool acquisition retries transient failures. A test must make one attempt
// and list databases on the same socket, even if the server drops it.
pub(super) async fn test_sql_once<O: ConnectOptions<Connection: Sized>>(
    options: &O,
    timeout: Duration,
    latency: &RwLock<Option<u32>>,
    map_error: fn(sqlx::Error) -> AppErrorDto,
    list: impl AsyncFnOnce(&mut O::Connection) -> AppResult<Vec<String>>,
) -> AppResult<SqlOpen> {
    let started = Instant::now();
    let mut connection = tokio::time::timeout(timeout, options.connect())
        .await
        .map_err(|_| AppErrorDto::new("database.timeout", "数据库连接超时").retryable())?
        .map_err(map_error)?;
    *latency.write() = Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32);
    let result = tokio::time::timeout(Duration::from_secs(10), list(&mut connection))
        .await
        .map_err(|_| AppErrorDto::new("database.timeout", "读取数据库列表超时").retryable())?
        .map(SqlOpen::Tested);
    // Keep shutdown bounded even if the remote server stopped responding.
    let _ = tokio::time::timeout(Duration::from_secs(1), sqlx::Connection::close(connection)).await;
    result
}

pub(super) struct Connection {
    pub(super) owner: String,
    pub(super) metadata_slot: Arc<Semaphore>,
    pub(super) pool: MySqlPool,
    pub(super) cancellation: CancellationToken,
    pub(super) ready: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) result: RwLock<Option<AppResult<SqlOpen>>>,
    pub(super) ssh_latency_ms: RwLock<Option<u32>>,
    pub(super) database_latency_ms: RwLock<Option<u32>>,
}

pub(super) struct Inner {
    pub(super) repository: ManagedDatabaseRepository,
    pub(super) terminal_assets: Option<TerminalAssetRepository>,
    pub(super) ephemeral_ssh_credentials: RwLock<HashMap<String, DatabaseSshCredentials>>,
    pub(super) ssh_probes: RwLock<HashMap<String, super::ssh_config::SshProbe>>,
    pub(super) connections: RwLock<HashMap<String, Arc<Connection>>>,
    pub(super) postgres: super::postgres::PostgresRuntime,
    pub(super) sqlite: SqliteRuntime,
    pub(super) redis: super::redis::RedisRuntime,
    pub(super) mongo: super::mongo::MongoRuntime,
    pub(super) errors: RwLock<HashMap<String, String>>,
    pub(super) logical_slots: Arc<Semaphore>,
    pub(super) physical_slots: Arc<Semaphore>,
    pub(super) operation_slots: Arc<Semaphore>,
    pub(super) tunnel_slots: Arc<Semaphore>,
    pub(super) blocking_slots: Arc<Semaphore>,
    pub(super) read_slots: Semaphore,
    pub(super) mutation: Mutex<()>,
    pub(super) shutdown: CancellationToken,
    pub(super) tracker: TaskTracker,
    pub(super) tasks: TaskRegistry,
    pub(super) files: super::file_transfer::FileRuntime,
    pub(super) auto_started: AtomicBool,
    pub(super) queries: super::query::QueryRuntime,
}

#[derive(Clone)]
pub struct ManagedDatabaseService(pub(super) Arc<Inner>);

pub(super) fn busy() -> AppErrorDto {
    AppErrorDto::new("database.busy", "数据库连接操作正在进行，请稍后重试").retryable()
}
fn closing() -> AppErrorDto {
    AppErrorDto::new("database.closing", "应用正在关闭")
}
pub(super) fn cancelled() -> AppErrorDto {
    AppErrorDto::new("database.cancelled", "连接操作已取消")
}
pub(super) fn driver_error(error: sqlx::Error) -> AppErrorDto {
    if matches!(error, sqlx::Error::Tls(_)) {
        return AppErrorDto::new(
            "database.tls_failed",
            "TLS 握手或证书校验失败，请检查 TLS 模式、CA 与服务器证书",
        );
    }
    if matches!(&error, sqlx::Error::Protocol(message) if message == "toolbox_mysql_receive_limit")
    {
        return AppErrorDto::new(
            "database.result_too_large",
            "服务器响应超过接收预算，连接已停止",
        );
    }
    if matches!(error, sqlx::Error::PoolTimedOut) {
        return AppErrorDto::new("database.timeout", "数据库连接超时").retryable();
    }
    let number = error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
        .map(|error| error.number());
    match number {
        Some(1045 | 1698) => {
            AppErrorDto::new("database.auth_failed", "数据库认证失败，请检查用户名与密码")
        }
        Some(1044 | 1142 | 1227) => {
            AppErrorDto::new("database.permission_denied", "数据库账号权限不足")
        }
        _ => AppErrorDto::new(
            "database.connection_failed",
            "数据库连接失败，请检查地址、端口与服务状态",
        )
        .retryable(),
    }
}

impl ManagedDatabaseService {
    pub fn new(repository: ManagedDatabaseRepository, tasks: TaskRegistry) -> Self {
        Self::with_blocking_slots(repository, tasks, Arc::new(Semaphore::new(4)))
    }

    pub fn with_blocking_slots(
        repository: ManagedDatabaseRepository,
        tasks: TaskRegistry,
        blocking_slots: Arc<Semaphore>,
    ) -> Self {
        Self::with_resources(repository, tasks, blocking_slots, None)
    }

    pub fn with_terminal_assets(
        repository: ManagedDatabaseRepository,
        tasks: TaskRegistry,
        blocking_slots: Arc<Semaphore>,
        terminal_assets: TerminalAssetRepository,
    ) -> Self {
        Self::with_resources(repository, tasks, blocking_slots, Some(terminal_assets))
    }

    fn with_resources(
        repository: ManagedDatabaseRepository,
        tasks: TaskRegistry,
        blocking_slots: Arc<Semaphore>,
        terminal_assets: Option<TerminalAssetRepository>,
    ) -> Self {
        Self(Arc::new(Inner {
            repository,
            terminal_assets,
            ephemeral_ssh_credentials: RwLock::new(HashMap::new()),
            ssh_probes: RwLock::new(HashMap::new()),
            connections: RwLock::new(HashMap::new()),
            postgres: super::postgres::PostgresRuntime::default(),
            sqlite: SqliteRuntime::default(),
            redis: super::redis::RedisRuntime::default(),
            mongo: super::mongo::MongoRuntime::default(),
            errors: RwLock::new(HashMap::new()),
            logical_slots: Arc::new(Semaphore::new(MAX_ACTIVE_CONNECTIONS)),
            physical_slots: Arc::new(Semaphore::new(MAX_PHYSICAL_CONNECTIONS)),
            operation_slots: Arc::new(Semaphore::new(MAX_CONNECTION_OPERATIONS)),
            tunnel_slots: Arc::new(Semaphore::new(4)),
            blocking_slots: blocking_slots.clone(),
            read_slots: Semaphore::new(4),
            mutation: Mutex::new(()),
            shutdown: CancellationToken::new(),
            tracker: TaskTracker::new(),
            tasks,
            files: super::file_transfer::FileRuntime::new(blocking_slots.clone()),
            auto_started: AtomicBool::new(false),
            queries: super::query::QueryRuntime::default(),
        }))
    }

    pub(super) fn accepting(&self) -> AppResult<()> {
        if self.0.shutdown.is_cancelled() {
            Err(closing())
        } else {
            Ok(())
        }
    }

    pub async fn list(&self) -> AppResult<Vec<DatabaseConnectionView>> {
        self.accepting()?;
        let _read = self.0.read_slots.try_acquire().map_err(|_| busy())?;
        let mut views = self.0.repository.list().await?;
        let connections = self.0.connections.read();
        let postgres_connections = self.0.postgres.connections.read();
        let sqlite_connections = self.0.sqlite.connections.read();
        let redis_connections = self.0.redis.connections.read();
        let mongo_connections = self.0.mongo.connections.read();
        let errors = self.0.errors.read();
        for view in &mut views {
            if let Some(connection) = connections.get(&view.id) {
                view.latency_ms = *connection.database_latency_ms.read();
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else if connection.ready.is_cancelled() {
                    DatabaseConnectionState::Connected
                } else {
                    DatabaseConnectionState::Connecting
                };
            } else if let Some(connection) = postgres_connections.get(&view.id) {
                view.latency_ms = *connection.database_latency_ms.read();
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else if connection.ready.is_cancelled() {
                    DatabaseConnectionState::Connected
                } else {
                    DatabaseConnectionState::Connecting
                };
            } else if let Some(connection) = sqlite_connections.get(&view.id) {
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else {
                    DatabaseConnectionState::Connected
                };
            } else if let Some(connection) = redis_connections.get(&view.id) {
                view.latency_ms = Some(connection.database_latency_ms);
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else {
                    DatabaseConnectionState::Connected
                };
            } else if let Some(connection) = mongo_connections.get(&view.id) {
                view.latency_ms = Some(connection.latency_ms());
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else {
                    DatabaseConnectionState::Connected
                };
            } else if let Some(code) = errors.get(&view.id) {
                view.state = DatabaseConnectionState::Failed;
                view.last_error_code = Some(code.clone());
            }
        }
        Ok(views)
    }

    pub(crate) async fn editor_ssh_password(
        &self,
        id: &str,
        passphrase: bool,
    ) -> AppResult<String> {
        self.accepting()?;
        validate_id(id)?;
        let session = self.0.ephemeral_ssh_credentials.read().get(id).cloned();
        let credentials = match session {
            Some(value) => Some(value),
            None => self.0.repository.ssh_credentials(id).await?,
        };
        match (credentials.as_ref(), passphrase) {
            (Some(DatabaseSshCredentials::Password { password }), false) => Ok(password.clone()),
            (
                Some(DatabaseSshCredentials::PrivateKey {
                    passphrase: Some(value),
                    ..
                }),
                true,
            ) => Ok(value.clone()),
            _ => Err(AppErrorDto::new(
                "database.ssh_password_missing",
                "未保存该 SSH 口令",
            )),
        }
    }

    pub async fn reveal_password(&self, owner: &str, id: &str) -> AppResult<String> {
        self.accepting()?;
        if owner != "main" {
            return Err(crate::error::AppErrorDto::new(
                "database.owner_mismatch",
                "当前窗口不能查看数据库密码",
            ));
        }
        validate_id(id)?;
        let secret = self
            .0
            .repository
            .password(Some(id), &DatabasePasswordChange::Keep)
            .await?;
        Ok(secret.to_string())
    }

    pub async fn save(
        &self,
        owner: &str,
        mut request: SaveDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionView> {
        if request.config.ssh.is_some()
            && request.ssh_credentials.is_none()
            && let Some(id) = request.id.as_deref()
        {
            request.ssh_credentials = self.0.ephemeral_ssh_credentials.read().get(id).cloned();
            if request.ssh_credentials.is_none() {
                request.ssh_credentials = self.0.repository.ssh_credentials(id).await?;
            }
        }
        if let (Some(ssh), Some(secret)) = (&request.config.ssh, &request.ssh_credentials) {
            secret.validate(ssh.authentication)?;
        }
        self.accepting()?;
        request.config.validate()?;
        request.password.validate(request.id.is_some())?;
        if request.config.engine == DatabaseEngine::Sqlite
            && !matches!(request.password, DatabasePasswordChange::Clear)
        {
            return Err(invalid("password", "SQLite 文件连接不使用数据库密码"));
        }
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        if let Some(id) = &request.id {
            self.close_key(owner, id).await?;
        }
        self.accepting()?;
        let sqlite_path = if request.config.engine == DatabaseEngine::Sqlite {
            Some(
                self.resolve_sqlite_path(owner, &request.config, request.id.as_deref())
                    .await?,
            )
        } else {
            None
        };
        let view = self
            .0
            .repository
            .save_with_sqlite_path(&request, sqlite_path.as_deref())
            .await?;
        {
            let mut secrets = self.0.ephemeral_ssh_credentials.write();
            if request
                .config
                .ssh
                .as_ref()
                .is_some_and(|ssh| !ssh.save_password)
            {
                if let Some(secret) = &request.ssh_credentials {
                    secrets.insert(view.id.clone(), secret.clone());
                }
            } else {
                secrets.remove(&view.id);
            }
        }
        if let Some(token) = request.config.sqlite_file_token.as_deref() {
            self.0.sqlite.consume_authorization(token);
        }
        self.0.errors.write().remove(&view.id);
        Ok(view)
    }

    pub async fn copy(&self, id: &str) -> AppResult<DatabaseConnectionView> {
        self.accepting()?;
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        self.0.repository.copy(id).await
    }

    pub async fn delete(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        self.close_key(owner, id).await?;
        self.0.repository.delete(id).await?;
        self.0.ephemeral_ssh_credentials.write().remove(id);
        self.0.errors.write().remove(id);
        Ok(())
    }

    async fn start(
        &self,
        owner: &str,
        key: String,
        config: &DatabaseConnectionConfig,
        password: &DatabasePasswordChange,
        saved_id: Option<&str>,
    ) -> AppResult<Arc<Connection>> {
        self.accepting()?;
        config.validate()?;
        password.validate(saved_id.is_some())?;
        if config.tls_mode != DatabaseTlsMode::Disabled {
            crate::install_rustls_crypto_provider();
        }
        {
            let connections = self.0.connections.read();
            self.accepting()?;
            if connections.contains_key(&key) {
                return Err(busy());
            }
        }
        let operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let logical = self
            .0
            .logical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("database.limit_exceeded", "活动连接已达到 8 个上限"))?;
        let physical = self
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
        self.accepting()?;
        let timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
        let tunnel_listener = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(
                crate::infrastructure::ssh::SshTcpTunnelListener::bind(&config.host, config.port)
                    .await?,
            )
        } else {
            None
        };
        let (mysql_host, mysql_port) = tunnel_listener
            .as_ref()
            .map(|listener| {
                let address = listener.local_address();
                (address.ip().to_string(), address.port())
            })
            .unwrap_or_else(|| (config.host.clone(), config.port));
        // Never construct a connection URL, enable LOCAL INFILE, or log driver options.
        // MySQL's VerifyIdentity uses the configured host; SSH-forwarded connections
        // deliberately allow CA-chain verification only because SQLx connects locally.
        let mut options = MySqlConnectOptions::new()
            .host(&mysql_host)
            .port(mysql_port)
            .retry_connection_refused(false)
            .username(&config.username)
            .ssl_mode(match config.tls_mode {
                DatabaseTlsMode::Disabled => MySqlSslMode::Disabled,
                DatabaseTlsMode::Required => MySqlSslMode::Required,
                DatabaseTlsMode::VerifyCa => MySqlSslMode::VerifyCa,
                DatabaseTlsMode::VerifyIdentity => MySqlSslMode::VerifyIdentity,
            })
            .statement_cache_capacity(0)
            .disable_statement_logging();
        if let Some(certificate) = &config.tls_ca_certificate {
            options = options.ssl_ca_from_pem(certificate.as_bytes().to_vec());
        }
        let pool = MySqlPoolOptions::new()
            .max_connections(1)
            .min_connections(0)
            .idle_timeout(Some(Duration::from_secs(300)))
            .max_lifetime(Some(Duration::from_secs(1800)))
            .acquire_timeout(timeout)
            .connect_lazy_with(options);
        let mut connections = self.0.connections.write();
        if connections.contains_key(&key) {
            return Err(busy());
        }
        let connection = Arc::new(Connection {
            owner: owner.into(),
            metadata_slot: Arc::new(Semaphore::new(1)),
            pool,
            cancellation: self.0.shutdown.child_token(),
            ready: CancellationToken::new(),
            finished: CancellationToken::new(),
            result: RwLock::new(None),
            ssh_latency_ms: RwLock::new(None),
            database_latency_ms: RwLock::new(None),
        });
        connections.insert(key.clone(), connection.clone());
        drop(connections);
        let inner = self.0.clone();
        let password = password.clone();
        let saved_id = saved_id.map(str::to_owned);
        let ssh_config = config.clone();
        let ssh_saved_id = saved_id.clone();
        let mut tunnel_listener = tunnel_listener;
        let mut tunnel_slot = tunnel_slot;
        let worker = connection.clone();
        self.0.tracker.spawn(async move {
            let registration = inner.tasks.register_hosted(format!("database:{key}"), "database_connection");
            inner.tasks.set_state(&registration.id, TaskState::Running);
            // A dropped spawn_blocking join does not cancel DPAPI. This child is
            // owned by the connection worker and drained before releasing its slots.
            let credential_repository = inner.repository.clone();
            let mut credentials = tokio::spawn(async move {
                credential_repository.password(saved_id.as_deref(), &password).await
            });
            let mut credentials_received = false;
            let mut tunnel = None;
            let establish = async {
                if let Some(listener) = tunnel_listener.take() {
                    let ssh_started = Instant::now();
                    let prepared = super::ssh_config::prepare(&inner, &ssh_config, ssh_saved_id.as_deref()).await?;
                    let mut opening = Box::pin(listener.start(
                        prepared,
                        worker.cancellation.clone(),
                        timeout,
                    ));
                    let opened = tokio::select! {
                        biased;
                        result = &mut opening => result,
                        _ = registration.cancellation.cancelled() => {
                            worker.cancellation.cancel();
                            opening.await
                        }
                    }?;
                    tunnel = Some(opened);
                    *worker.ssh_latency_ms.write() = Some(
                        ssh_started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                    );
                }
                let secret = tokio::select! {
                    biased;
                    _ = worker.cancellation.cancelled() => return Err(cancelled()),
                    _ = registration.cancellation.cancelled() => return Err(cancelled()),
                    result = &mut credentials => result,
                };
                credentials_received = true;
                let secret = secret.map_err(|_| AppErrorDto::new("database.storage_failed", "无法读取连接凭据"))??;
                let options = worker.pool.connect_options().as_ref().clone();
                // SQLx distinguishes no password from Some(""): an empty password
                // must omit the auth response rather than hash an empty string.
                let options = if secret.is_empty() { options } else { options.password(&secret) };
                if key.starts_with("test:") {
                    return tokio::select! {
                        biased;
                        _ = worker.cancellation.cancelled() => Err(cancelled()),
                        _ = registration.cancellation.cancelled() => Err(cancelled()),
                        result = test_sql_once(&options, timeout, &worker.database_latency_ms, driver_error, Self::mysql_names) => result,
                    };
                }
                worker.pool.set_connect_options(options);
                let database_started = Instant::now();
                tokio::select! {
                    biased;
                    _ = worker.cancellation.cancelled() => Err(cancelled()),
                    _ = registration.cancellation.cancelled() => Err(cancelled()),
                    result = worker.pool.acquire() => {
                        let result = result.map(|_| SqlOpen::Session).map_err(driver_error);
                        if result.is_ok() {
                            *worker.database_latency_ms.write() = Some(
                                database_started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                            );
                        }
                        result
                    },
                }
            };
            let result = AssertUnwindSafe(establish)
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    Err(AppErrorDto::new(
                        "database.connection_failed",
                        "数据库连接任务异常结束",
                    ))
                });
            if !credentials_received { let _ = credentials.await; }
            drop(operation);
            if let Err(error) = &result {
                if !key.starts_with("test:") && error.code != "database.cancelled" { inner.errors.write().insert(key.clone(), error.code.clone()); }
            } else { inner.errors.write().remove(&key); }
            *worker.result.write() = Some(result.clone());
            worker.ready.cancel();
            if matches!(result, Ok(SqlOpen::Session)) {
                tokio::select! {
                    _ = worker.cancellation.cancelled() => {},
                    _ = registration.cancellation.cancelled() => {},
                }
            }
            worker.cancellation.cancel();
            super::query::wait_connection_sessions(&inner, &key).await;
            worker.pool.close().await;
            if let Some(tunnel) = tunnel
                && let Err(error) = tunnel.close().await
            {
                inner.errors.write().insert(key.clone(), error.code);
            }
            inner.connections.write().remove(&key);
            inner.tasks.set_state(&registration.id, if result.is_ok() { TaskState::Completed } else { TaskState::Failed });
            inner.tasks.remove(&registration.id);
            drop(tunnel_slot.take());
            drop(physical); drop(logical);
            worker.finished.cancel();
        });
        Ok(connection)
    }

    pub async fn connect(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
        let config = self.0.repository.get(id).await?.config;
        match config.engine {
            DatabaseEngine::Sqlite => return self.connect_sqlite(owner, id).await,
            DatabaseEngine::PostgreSql => return self.connect_postgres(owner, id).await,
            DatabaseEngine::Redis => return self.connect_redis(owner, id).await,
            DatabaseEngine::MongoDb => return self.connect_mongo(owner, id).await,
            DatabaseEngine::MySql => {}
        }
        let connection = {
            let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
            let existing = self.0.connections.read().get(id).cloned();
            if let Some(existing) = existing {
                if existing.owner != owner {
                    return Err(AppErrorDto::new(
                        "database.owner_mismatch",
                        "连接属于其他窗口",
                    ));
                }
                existing
            } else {
                self.start(
                    owner,
                    id.into(),
                    &config,
                    &DatabasePasswordChange::Keep,
                    Some(id),
                )
                .await?
            }
        };
        connection.ready.cancelled().await;
        let result = connection.result.read().clone().ok_or_else(cancelled)?;
        if result.is_err() {
            connection.finished.cancelled().await;
        }
        result.map(drop)
    }

    pub async fn close(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
        let _gate = tokio::time::timeout(Duration::from_secs(2), self.0.mutation.lock())
            .await
            .map_err(|_| busy())?;
        self.close_key(owner, id).await?;
        self.0.errors.write().remove(id);
        Ok(())
    }

    async fn close_key(&self, owner: &str, key: &str) -> AppResult<()> {
        if self.0.sqlite.connections.read().contains_key(key) {
            self.close_sqlite(owner, key).await?;
        }
        if self.0.redis.connections.read().contains_key(key) {
            self.close_redis(owner, key).await?;
        }
        if self.0.mongo.connections.read().contains_key(key) {
            self.close_mongo(owner, key).await?;
        }
        if self.0.postgres.connections.read().contains_key(key) {
            self.close_postgres(owner, key).await?;
        }
        let connection = self.0.connections.read().get(key).cloned();
        if let Some(connection) = connection {
            if connection.owner != owner {
                return Err(AppErrorDto::new(
                    "database.owner_mismatch",
                    "连接属于其他窗口",
                ));
            }
            connection.cancellation.cancel();
            tokio::time::timeout(Duration::from_secs(2), connection.finished.cancelled())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "连接仍在释放，尚未关闭完成").retryable()
                })?;
        }
        if self
            .0
            .errors
            .read()
            .get(key)
            .is_some_and(|code| code == "database.cancel_unconfirmed")
        {
            return Err(AppErrorDto::new(
                "database.cancel_unconfirmed",
                "客户端连接已关闭，无法确认服务器执行或事务是否已结束；请检查服务器后重新连接",
            )
            .retryable());
        }
        Ok(())
    }

    pub async fn databases(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        self.accepting()?;
        validate_id(id)?;
        if self.0.sqlite.connections.read().contains_key(id) {
            return self.sqlite_databases(owner, id);
        }
        if self.0.postgres.connections.read().contains_key(id) {
            return self.postgres_databases(owner, id).await;
        }
        if self.0.redis.connections.read().contains_key(id) {
            return self.redis_databases(owner, id);
        }
        if self.0.mongo.connections.read().contains_key(id) {
            return self.mongo_databases(owner, id).await;
        }
        let config = self.0.repository.get(id).await?.config;
        match config.engine {
            DatabaseEngine::Sqlite => return self.sqlite_databases(owner, id),
            DatabaseEngine::PostgreSql => return self.postgres_databases(owner, id).await,
            DatabaseEngine::Redis => {
                return Err(AppErrorDto::new("database.not_found", "请先连接 Redis"));
            }
            DatabaseEngine::MongoDb => {
                return Err(AppErrorDto::new("database.not_found", "请先连接 MongoDB"));
            }
            DatabaseEngine::MySql => {}
        }
        let connection = self
            .0
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("database.not_found", "请先连接数据库"))?;
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        let result = self.read_databases(&connection).await;
        if let Err(error) = &result
            && error.code != "database.busy"
        {
            connection.cancellation.cancel();
            tokio::time::timeout(Duration::from_secs(2), connection.finished.cancelled())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "读取失败后的连接仍在释放").retryable()
                })?;
            if error.code != "database.cancelled" {
                self.0.errors.write().insert(id.into(), error.code.clone());
            }
        }
        result
    }

    async fn mysql_names(raw: &mut sqlx::MySqlConnection) -> AppResult<Vec<String>> {
        let mut rows = sqlx::query_scalar::<_, String>("SHOW DATABASES").fetch(raw);
        let mut databases = Vec::new();
        while let Some(name) = rows.try_next().await.map_err(driver_error)? {
            if databases.len() == 128 {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "数据库列表超过 128 项，请缩小账号可见范围",
                ));
            }
            databases.push(name);
        }
        Ok(databases)
    }

    async fn read_databases(&self, connection: &Connection) -> AppResult<Vec<String>> {
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let read = async {
            let mut raw = connection.pool.acquire().await.map_err(driver_error)?;
            Self::mysql_names(&mut raw).await
        };
        tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout(Duration::from_secs(10), read) => result.map_err(|_| AppErrorDto::new("database.timeout", "读取数据库列表超时").retryable())?,
        }
    }

    pub async fn test(
        &self,
        owner: &str,
        mut request: TestDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionTestResult> {
        request.config.pending_ssh_credentials = request.ssh_credentials.clone();
        if request.config.engine == DatabaseEngine::Redis {
            return self.test_redis(owner, request).await;
        }
        if request.config.engine == DatabaseEngine::MongoDb {
            return self.test_mongo(owner, request).await;
        }
        if request.config.engine == DatabaseEngine::Sqlite {
            return self.test_sqlite(owner, request).await;
        }
        if request.config.engine == DatabaseEngine::PostgreSql {
            return self.test_postgres(owner, request).await;
        }
        validate_id(&request.operation_id)?;
        let key = format!("test:{}:{}", owner, request.operation_id);
        let start = Instant::now();
        let connection = self
            .start(
                owner,
                key,
                &request.config,
                &request.password,
                request.saved_connection_id.as_deref(),
            )
            .await?;
        connection.finished.cancelled().await;
        let SqlOpen::Tested(databases) =
            connection.result.write().take().ok_or_else(cancelled)??
        else {
            return Err(cancelled());
        };
        let ssh_latency_ms = *connection.ssh_latency_ms.read();
        let database_latency_ms = connection.database_latency_ms.read().unwrap_or_default();
        Ok(DatabaseConnectionTestResult {
            latency_ms: start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            ssh_latency_ms,
            database_latency_ms,
            databases,
        })
    }

    pub async fn cancel_test(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
        let probe = self
            .0
            .ssh_probes
            .read()
            .get(&format!("{owner}:{id}"))
            .cloned();
        if let Some(probe) = probe {
            probe.cancellation.cancel();
            tokio::time::timeout(Duration::from_secs(2), probe.finished.cancelled())
                .await
                .map_err(|_| AppErrorDto::new("database.timeout", "SSH 检查仍在释放"))?;
            return Ok(());
        }
        if self.cancel_mongo_test(owner, id).await? {
            return Ok(());
        }
        if self.cancel_redis_test(owner, id).await? {
            return Ok(());
        }
        self.close_key(owner, &format!("test:{owner}:{id}")).await
    }

    pub fn start_auto_connect(&self, owner: String) {
        if self.0.auto_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        tauri::async_runtime::spawn(self.0.tracker.track_future(async move {
            let Ok(configs) = service.0.repository.list().await else {
                return;
            };
            for config in configs.into_iter().filter(|view| view.config.auto_connect) {
                if service.accepting().is_err() {
                    break;
                }
                if let Err(error) = service.connect(&owner, &config.id).await {
                    service.0.errors.write().insert(config.id, error.code);
                }
            }
        }));
    }

    pub fn shutdown(&self) {
        self.0.shutdown.cancel();
        self.0.ephemeral_ssh_credentials.write().clear();
        for connection in self.0.sqlite.connections.read().values() {
            connection.cancellation.cancel();
        }
        for connection in self.0.redis.connections.read().values() {
            connection.closed.store(true, Ordering::Release);
            connection.cancellation.cancel();
        }
        for connection in self.0.mongo.connections.read().values() {
            connection.cancellation.cancel();
        }
        self.0.tracker.close();
    }

    pub async fn wait_for_shutdown(&self) {
        let sqlite_ids: Vec<String> = self.0.sqlite.connections.read().keys().cloned().collect();
        for id in sqlite_ids {
            let connection = { self.0.sqlite.connections.read().get(&id).cloned() };
            if let Some(connection) = connection {
                let _ = self.close_sqlite(&connection.owner, &id).await;
            }
        }
        let redis_connections: Vec<(String, String)> = self
            .0
            .redis
            .connections
            .read()
            .iter()
            .map(|(id, connection)| (id.clone(), connection.owner.clone()))
            .collect();
        for (id, owner) in redis_connections {
            let _ = self.close_redis(&owner, &id).await;
        }
        let mongo_connections: Vec<(String, String)> = self
            .0
            .mongo
            .connections
            .read()
            .iter()
            .map(|(id, connection)| (id.clone(), connection.owner.clone()))
            .collect();
        let closes = mongo_connections.into_iter().map(|(id, owner)| async move {
            let _ = self.close_mongo(&owner, &id).await;
        });
        futures::future::join_all(closes).await;
        self.0.tracker.wait().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::{database::Persistence, protection::TestDataProtector};

    async fn service() -> (tempfile::TempDir, Persistence, ManagedDatabaseService) {
        let dir = tempfile::tempdir().expect("temp");
        let persistence =
            Persistence::for_test(&dir.path().join("test.db"), Arc::new(TestDataProtector)).await;
        let service = ManagedDatabaseService::new(
            ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
            TaskRegistry::default(),
        );
        (dir, persistence, service)
    }

    #[tokio::test]
    async fn database_password_reveal_is_explicit_and_rejects_other_windows() {
        let (_dir, persistence, service) = service().await;
        let connection = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: super::super::domain::config(),
                    password: DatabasePasswordChange::Replace("fixture-secret".into()),
                },
            )
            .await
            .expect("save isolated credential");
        assert_eq!(
            service
                .reveal_password("main", &connection.id)
                .await
                .expect("reveal"),
            "fixture-secret"
        );
        assert_eq!(
            service
                .reveal_password("other", &connection.id)
                .await
                .expect_err("reject other window")
                .code,
            "database.owner_mismatch"
        );
        assert!(service.reveal_password("main", "invalid-id").await.is_err());
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    struct DelayedProtector {
        started: tokio::sync::Notify,
        released: (std::sync::Mutex<bool>, std::sync::Condvar),
    }

    impl crate::infrastructure::protection::DataProtector for DelayedProtector {
        fn protect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn unprotect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            self.started.notify_one();
            let (released, condition) = &self.released;
            let mut released = released.lock().expect("test release lock");
            while !*released {
                released = condition.wait(released).expect("test release wait");
            }
            Ok(value.to_vec())
        }
        fn is_available(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn auto_connect_can_start_from_native_event_thread() {
        let (_dir, persistence, service) = service().await;
        let native_service = service.clone();
        std::thread::spawn(move || {
            native_service.start_auto_connect("main".into());
            native_service.start_auto_connect("main".into());
        })
        .join()
        .expect("native Ready callback must not require a current Tokio runtime");
        assert!(service.0.auto_started.load(Ordering::Acquire));
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn close_waits_for_inflight_blocking_credential_work() {
        let dir = tempfile::tempdir().expect("temp");
        let protector = Arc::new(DelayedProtector {
            started: tokio::sync::Notify::new(),
            released: (std::sync::Mutex::new(false), std::sync::Condvar::new()),
        });
        let persistence =
            Persistence::for_test(&dir.path().join("test.db"), protector.clone()).await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::new(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            TaskRegistry::default(),
        );
        let mut config = config();
        config.connect_timeout_seconds = 60;
        let view = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config,
                    password: DatabasePasswordChange::Replace("isolated test credential".into()),
                },
            )
            .await
            .expect("save");
        let connector = service.clone();
        let id = view.id.clone();
        let connect = tokio::spawn(async move { connector.connect("main", &id).await });
        protector.started.notified().await;
        let connection = service
            .0
            .connections
            .read()
            .get(&view.id)
            .cloned()
            .expect("connection");
        let closer = service.clone();
        let id = view.id.clone();
        let close = tokio::spawn(async move { closer.close("main", &id).await });
        connection.cancellation.cancelled().await;
        let released_early = connection.finished.is_cancelled();
        let closed_early = close.is_finished();
        *protector.released.0.lock().expect("release") = true;
        protector.released.1.notify_all();
        close.await.expect("join close").expect("released");
        assert!(!released_early);
        assert!(!closed_early);
        assert_eq!(
            connect
                .await
                .expect("join connect")
                .expect_err("cancelled")
                .code,
            "database.cancelled"
        );
        assert_eq!(blocking.available_permits(), 4);
        assert_eq!(
            service.0.logical_slots.available_permits(),
            MAX_ACTIVE_CONNECTIONS
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn close_cancels_pending_handshake_and_releases_budget_before_returning() {
        let (_dir, persistence, service) = service().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let mut config = config();
        config.port = listener.local_addr().expect("port").port();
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
            .expect("save");
        let connector = service.clone();
        let id = view.id.clone();
        let connect = tokio::spawn(async move { connector.connect("main", &id).await });
        let (_socket, _) = listener.accept().await.expect("handshake started");
        assert_eq!(
            service
                .close("other", &view.id)
                .await
                .expect_err("owner")
                .code,
            "database.owner_mismatch"
        );
        service
            .close("main", &view.id)
            .await
            .expect("cancel and wait");
        assert_eq!(
            connect.await.expect("join").expect_err("cancelled").code,
            "database.cancelled"
        );
        service.close("main", &view.id).await.expect("idempotent");
        assert_eq!(
            service.0.logical_slots.available_permits(),
            MAX_ACTIVE_CONNECTIONS
        );
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );
        assert_eq!(
            service.0.operation_slots.available_permits(),
            MAX_CONNECTION_OPERATIONS
        );
        assert!(service.0.connections.read().is_empty());
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn dropped_handshake_ends_the_test_without_reconnecting() {
        let (_dir, persistence, service) = service().await;
        for engine in [DatabaseEngine::MySql, DatabaseEngine::MongoDb] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("listen");
            let mut config = config();
            config.engine = engine;
            config.port = listener.local_addr().expect("port").port();
            let probe = service.test(
                "main",
                TestDatabaseConnectionRequest {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config,
                    password: DatabasePasswordChange::Clear,
                    ssh_credentials: None,
                },
            );
            tokio::pin!(probe);
            let mut attempts = 0;
            loop {
                tokio::select! {
                    result = &mut probe => {
                        assert_eq!(result.expect_err("peer closed").code, "database.connection_failed");
                        break;
                    }
                    socket = listener.accept() => {
                        drop(socket.expect("accept"));
                        attempts += 1;
                    }
                }
            }
            assert_eq!(attempts, 1);
            assert_eq!(
                service.0.physical_slots.available_permits(),
                MAX_PHYSICAL_CONNECTIONS
            );
        }
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn postgres_test_connects_once_even_when_the_server_is_starting() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (_dir, persistence, service) = service().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let mut config = config();
        config.engine = DatabaseEngine::PostgreSql;
        config.host = "127.0.0.1".into();
        config.port = listener.local_addr().expect("port").port();
        config.postgres_database = Some("postgres".into());
        let mut attempts = 0;
        // SQLx pools normally retry 57P03 until the acquire deadline.
        for expected in 1..=2 {
            let probe = service.test(
                "main",
                TestDatabaseConnectionRequest {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Clear,
                    ssh_credentials: None,
                },
            );
            tokio::pin!(probe);
            loop {
                tokio::select! {
                    result = &mut probe => {
                        assert_eq!(result.expect_err("starting up").code, "database.connection_failed");
                        break;
                    }
                    socket = listener.accept() => {
                        attempts += 1;
                        let (mut socket, _) = socket.expect("accept");
                        let size = socket.read_u32().await.expect("startup length");
                        assert!((8..4096).contains(&size));
                        socket.read_exact(&mut vec![0; size as usize - 4]).await.expect("startup");
                        let fields = b"SFATAL\0C57P03\0Mstarting up\0\0";
                        socket.write_u8(b'E').await.expect("error response");
                        socket.write_u32(fields.len() as u32 + 4).await.expect("length");
                        socket.write_all(fields).await.expect("fields");
                    }
                }
            }
            assert_eq!(attempts, expected, "one socket per explicit test");
            assert!(service.0.postgres.connections.read().is_empty());
        }
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn mysql_connection_refused_finishes_without_pool_retry() {
        let (_dir, persistence, service) = service().await;
        // Keep the port reserved without listening so local connects are refused.
        let socket = tokio::net::TcpSocket::new_v4().expect("reserve socket");
        socket
            .bind("127.0.0.1:0".parse().unwrap())
            .expect("reserve port");
        let mut config = config();
        config.host = "127.0.0.1".into();
        config.port = socket.local_addr().expect("reserved address").port();
        config.connect_timeout_seconds = 10;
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
            .expect("save");
        let attempt =
            tokio::time::timeout(Duration::from_secs(3), service.connect("main", &view.id)).await;
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
        assert_eq!(
            attempt
                .expect("refusal must end this attempt before the pool deadline")
                .expect_err("local port is not listening")
                .code,
            "database.connection_failed"
        );
        assert!(service.0.connections.read().is_empty());
    }

    #[tokio::test]
    async fn timeout_and_shutdown_are_terminal_and_reject_new_operations() {
        let (_dir, persistence, service) = service().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let mut config = config();
        config.port = listener.local_addr().expect("port").port();
        let id = uuid::Uuid::new_v4().to_string();
        let tester = service.clone();
        let test = tokio::spawn(async move {
            tester
                .test(
                    "main",
                    TestDatabaseConnectionRequest {
                        ssh_credentials: None,
                        operation_id: id,
                        saved_connection_id: None,
                        config,
                        password: DatabasePasswordChange::Clear,
                    },
                )
                .await
        });
        let (_socket, _) = listener.accept().await.expect("accept");
        let error = test.await.expect("join").expect_err("timeout");
        assert!(matches!(
            error.code.as_str(),
            "database.timeout" | "database.connection_failed"
        ));
        assert!(service.0.connections.read().is_empty());
        service.shutdown();
        service.shutdown();
        service.wait_for_shutdown().await;
        assert_eq!(
            service.list().await.expect_err("closed").code,
            "database.closing"
        );
        persistence.close().await;
    }

    #[tokio::test]
    async fn test_cancellation_and_operation_limit_are_bounded() {
        let (_dir, persistence, service) = service().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let mut config = config();
        config.port = listener.local_addr().expect("port").port();
        config.connect_timeout_seconds = 5;
        let id = uuid::Uuid::new_v4().to_string();
        let one = service
            .start(
                "main",
                format!("test:main:{id}"),
                &config,
                &DatabasePasswordChange::Clear,
                None,
            )
            .await
            .expect("start");
        let (_socket, _) = listener.accept().await.expect("accept");
        let two = service
            .start(
                "main",
                "test:main:second".into(),
                &config,
                &DatabasePasswordChange::Clear,
                None,
            )
            .await
            .expect("second");
        assert_eq!(
            service
                .start(
                    "main",
                    "test:main:third".into(),
                    &config,
                    &DatabasePasswordChange::Clear,
                    None
                )
                .await
                .err()
                .expect("limit")
                .code,
            "database.busy"
        );
        service.cancel_test("main", &id).await.expect("cancel");
        assert!(one.finished.is_cancelled());
        service.shutdown();
        service.wait_for_shutdown().await;
        assert!(two.finished.is_cancelled());
        assert_eq!(
            service.0.logical_slots.available_permits(),
            MAX_ACTIVE_CONNECTIONS
        );
        persistence.close().await;
    }

    // Explicit opt-in only: this must point to the disposable database created by this task.
    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT"]
    async fn isolated_mysql_connect_test_auth_copy_scope_and_shutdown() {
        let port: u16 = std::env::var("MYSQL_TEST_PORT")
            .expect("isolated port")
            .parse()
            .expect("port");
        let (_dir, persistence, service) = service().await;
        let mut config = config();
        config.port = port;
        config.username = "toolbox_reader".into();
        config.connect_timeout_seconds = 5;
        let view = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("save");
        service
            .connect("main", &view.id)
            .await
            .expect("connect real mysql");
        service
            .connect("main", &view.id)
            .await
            .expect("duplicate is idempotent");
        assert_eq!(service.0.connections.read().len(), 1);
        assert_eq!(
            service
                .databases("other", &view.id)
                .await
                .expect_err("owner")
                .code,
            "database.owner_mismatch"
        );
        assert!(
            service
                .databases("main", &view.id)
                .await
                .expect("databases")
                .contains(&"toolbox_p1".into())
        );
        let result = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: Some(view.id.clone()),
                    config: config.clone(),
                    password: DatabasePasswordChange::Keep,
                },
            )
            .await
            .expect("test real mysql");
        assert!(result.databases.contains(&"toolbox_p1".into()));
        assert_eq!(
            service.0.connections.read().len(),
            1,
            "test connection released"
        );
        let mut protected_config = config.clone();
        protected_config.username = "toolbox_password_reader".into();
        let protected_password =
            std::env::var("MYSQL_TEST_PASSWORD").expect("isolated test password");
        service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config: protected_config,
                    password: DatabasePasswordChange::Replace(protected_password),
                },
            )
            .await
            .expect("nonempty caching_sha2_password authentication");
        let failed = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config,
                    password: DatabasePasswordChange::Replace("incorrect isolated password".into()),
                },
            )
            .await
            .expect_err("authentication");
        assert_eq!(failed.code, "database.auth_failed");
        let copy = service.copy(&view.id).await.expect("copy");
        assert!(!copy.has_password);
        assert!(!copy.config.auto_connect);
        service.close("main", &view.id).await.expect("close");
        assert!(service.0.connections.read().is_empty());
        service.connect("main", &view.id).await.expect("reconnect");
        for index in 1..MAX_ACTIVE_CONNECTIONS {
            let mut extra = view.config.clone();
            extra.name = format!("extra {index}");
            let saved = service
                .save(
                    "main",
                    SaveDatabaseConnectionRequest {
                        ssh_credentials: None,
                        id: None,
                        config: extra,
                        password: DatabasePasswordChange::Clear,
                    },
                )
                .await
                .expect("extra config");
            service
                .connect("main", &saved.id)
                .await
                .expect("extra connection");
        }
        let mut extra = view.config.clone();
        extra.name = "over budget".into();
        let saved = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: extra,
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("overflow config");
        assert_eq!(
            service
                .connect("main", &saved.id)
                .await
                .expect_err("budget")
                .code,
            "database.limit_exceeded"
        );
        assert_eq!(service.0.connections.read().len(), MAX_ACTIVE_CONNECTIONS);
        service.shutdown();
        service.wait_for_shutdown().await;
        assert!(service.0.connections.read().is_empty());
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );
        persistence.close().await;
    }

    struct DatabaseForwardingSshServer {
        target: std::net::SocketAddr,
    }

    impl russh::server::Handler for DatabaseForwardingSshServer {
        type Error = russh::Error;

        async fn auth_none(&mut self, user: &str) -> Result<russh::server::Auth, Self::Error> {
            Ok(if user == "tester" {
                russh::server::Auth::Accept
            } else {
                russh::server::Auth::reject()
            })
        }

        async fn channel_open_direct_tcpip(
            &mut self,
            channel: russh::Channel<russh::server::Msg>,
            _host_to_connect: &str,
            _port_to_connect: u32,
            _originator_address: &str,
            _originator_port: u32,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            let Ok(mut target) = tokio::net::TcpStream::connect(self.target).await else {
                return Ok(());
            };
            reply.accept().await;
            tokio::spawn(async move {
                let mut channel = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut target, &mut channel).await;
            });
            Ok(())
        }
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT from the P8 MySQL fixture"]
    async fn isolated_mysql_service_uses_saved_ssh_asset_and_releases_tunnel() {
        use crate::modules::terminal_assets::{
            MutateTerminalAssetRequest, SshAuthentication, TerminalAssetInput,
            TerminalAssetMutation, TerminalAssetTarget,
        };
        use base64::Engine;
        use russh::keys::ssh_key::private::Ed25519Keypair;

        let mysql_port: u16 = std::env::var("MYSQL_TEST_PORT")
            .expect("isolated P8 fixture")
            .parse()
            .expect("fixture port");
        let dir = tempfile::tempdir().expect("temp");
        let persistence = Persistence::for_test(
            &dir.path().join("ssh-service.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let asset_repository =
            crate::infrastructure::terminal_asset_repository::TerminalAssetRepository::with_test_protection(
                &dir.path().join("ssh-assets"),
            );
        let host_key: russh::keys::PrivateKey = Ed25519Keypair::from_seed(&[77; 32]).into();
        let fingerprint = host_key
            .public_key()
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string();
        let ssh_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("SSH listener");
        let ssh_address = ssh_listener.local_addr().expect("SSH address");
        let server_task = tokio::spawn(async move {
            let (stream, _) = ssh_listener.accept().await.expect("SSH socket");
            let config = russh::server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(10)),
                ..Default::default()
            };
            if let Ok(session) = russh::server::run_stream(
                Arc::new(config),
                stream,
                DatabaseForwardingSshServer {
                    target: std::net::SocketAddr::from(([127, 0, 0, 1], mysql_port)),
                },
            )
            .await
            {
                let _ = session.await;
            }
        });
        let library = asset_repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: 0,
                mutation: TerminalAssetMutation::Create {
                    input: TerminalAssetInput {
                        icon_color: None,
                        parent_id: None,
                        name: "P8 isolated SSH".into(),
                        notes: String::new(),
                        expires_at: None,
                        target: TerminalAssetTarget::Ssh {
                            host: "127.0.0.1".into(),
                            port: ssh_address.port(),
                            username: "tester".into(),
                            authentication: SshAuthentication::None,
                            host_key_fingerprint: Some(fingerprint),
                        },
                    },
                },
                password: None,
            })
            .expect("save trusted SSH asset");
        let asset_id = library.assets[0].id.clone();
        let blocking = Arc::new(Semaphore::new(4));
        let managed = ManagedDatabaseService::with_terminal_assets(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            TaskRegistry::default(),
            blocking,
            asset_repository,
        );
        let mut database_config = config();
        database_config.name = "MySQL via SSH".into();
        database_config.host = "127.0.0.1".into();
        database_config.port = mysql_port;
        database_config.username = "toolbox_p8_reader".into();
        database_config.connect_timeout_seconds = 5;
        database_config.ssh_asset_id = Some(asset_id);
        database_config.tls_mode = DatabaseTlsMode::VerifyCa;
        database_config.tls_ca_certificate = Some(
            String::from_utf8(
                base64::engine::general_purpose::STANDARD
                    .decode(std::env::var("MYSQL_TEST_CA_PEM_B64").expect("isolated MySQL CA"))
                    .expect("base64 CA certificate"),
            )
            .expect("PEM certificate"),
        );
        database_config.validate().expect("valid P8 SSH/TLS config");
        let result = managed
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config: database_config,
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await;
        tokio::time::timeout(Duration::from_secs(3), server_task)
            .await
            .expect("SSH server released")
            .expect("SSH server join");
        let result = result.expect("SSH and MySQL TLS test");
        assert!(result.databases.contains(&"toolbox_p8".to_owned()));
        assert!(result.ssh_latency_ms.is_some());
        assert!(managed.0.connections.read().is_empty());
        assert_eq!(managed.0.tunnel_slots.available_permits(), 4);
        managed.shutdown();
        managed.wait_for_shutdown().await;
        persistence.close().await;
    }
}
