use super::{
    domain::*,
    service::{ManagedDatabaseService, SqlOpen, busy, cancelled, test_sql_once},
};
use crate::{
    error::{AppErrorDto, AppResult},
    tasks::TaskState,
};
use parking_lot::RwLock;
use sqlx::{
    ConnectOptions, Connection as _, Row,
    postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions, PgSslMode},
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub(super) const MAX_POSTGRES_SESSIONS: usize = 8;

pub(super) struct PostgresConnection {
    pub(super) owner: String,
    pub(super) pool: PgPool,
    pub(super) cancellation: CancellationToken,
    pub(super) ready: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) result: RwLock<Option<AppResult<SqlOpen>>>,
    pub(super) ssh_latency_ms: RwLock<Option<u32>>,
    pub(super) database_latency_ms: RwLock<Option<u32>>,
}

pub(super) async fn connect_database(
    connection: &PostgresConnection,
    database: &str,
    timeout: Duration,
) -> AppResult<PgConnection> {
    validate_database_name(database)?;
    if connection.cancellation.is_cancelled() {
        return Err(cancelled());
    }
    let options = connection
        .pool
        .connect_options()
        .as_ref()
        .clone()
        .database(database)
        .application_name("DeveloperToolbox metadata")
        .statement_cache_capacity(0)
        .disable_statement_logging();
    tokio::select! {
        biased;
        _ = connection.cancellation.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(timeout, PgConnection::connect_with(&options)) => {
            result
                .map_err(|_| AppErrorDto::new("database.timeout", "连接 PostgreSQL 数据库超时").retryable())?
                .map_err(db_error)
        }
    }
}

#[derive(Default)]
pub(super) struct PostgresRuntime {
    pub(super) connections: RwLock<HashMap<String, Arc<PostgresConnection>>>,
    pub(super) sessions: RwLock<HashMap<String, Arc<PostgresSession>>>,
}

pub(super) struct PostgresSession {
    pub(super) owner: String,
    pub(super) connection_id: String,
    pub(super) database: String,
    pub(super) id: String,
    pub(super) tab_id: String,
    pub(super) cancellation: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) ready: CancellationToken,
    pub(super) result: RwLock<Option<AppResult<()>>>,
    pub(super) transaction: RwLock<DatabaseTransactionStatus>,
    pub(super) active: parking_lot::Mutex<Option<Arc<super::query::QueryTask>>>,
    pub(super) last_operation: parking_lot::Mutex<Option<(String, String)>>,
    pub(super) backend_pid: RwLock<Option<i32>>,
    pub(super) sender: tokio::sync::mpsc::Sender<super::query::QueryWork>,
}

pub(super) fn db_error(error: sqlx::Error) -> AppErrorDto {
    if matches!(&error, sqlx::Error::Tls(_))
        || matches!(&error, sqlx::Error::Io(error) if error.kind() == std::io::ErrorKind::InvalidData)
    {
        return AppErrorDto::new(
            "database.tls_failed",
            "TLS 握手或证书校验失败，请检查 TLS 模式、CA 与服务器证书",
        );
    }
    let code = error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sqlx::postgres::PgDatabaseError>())
        .map(|error| error.code());
    match code {
        Some("57P03" | "53300") => AppErrorDto::new(
            "database.connection_failed",
            "PostgreSQL 正在启动或连接数已满，请稍后手动重试",
        )
        .retryable(),
        Some("28P01" | "28000") => AppErrorDto::new(
            "database.auth_failed",
            "PostgreSQL 认证失败，请检查用户名与密码",
        ),
        Some("42501") => AppErrorDto::new("database.permission_denied", "PostgreSQL 账号权限不足"),
        Some("42601" | "42602" | "42703") => AppErrorDto::new(
            "database.invalid_input",
            "PostgreSQL SQL 语法无效，或引用了不存在的字段",
        ),
        Some("42P01" | "3F000") => AppErrorDto::new(
            "database.not_found",
            "PostgreSQL 表、数据库或 Schema 不存在",
        ),
        Some("23505" | "23503" | "23514" | "23P01") => {
            AppErrorDto::new("database.conflict", "写入违反唯一键、外键或检查约束")
        }
        Some("40P01") => AppErrorDto::new(
            "database.deadlock",
            "PostgreSQL 检测到死锁并回滚事务，会话已关闭；未自动重试写入",
        ),
        Some("40001") => AppErrorDto::new(
            "database.serialization_failure",
            "PostgreSQL 事务序列化失败；请刷新数据后重新操作",
        )
        .retryable(),
        Some("55P03" | "57014") => {
            AppErrorDto::new("database.timeout", "PostgreSQL 锁等待或语句执行超时").retryable()
        }
        Some("25006") => AppErrorDto::new(
            "database.unsupported_operation",
            "PostgreSQL 当前事务为只读，服务器拒绝该写入",
        ),
        Some("08000" | "08003" | "08006" | "57P01") => AppErrorDto::new(
            "database.execution_unknown",
            "PostgreSQL 连接中断，无法确认当前语句是否已提交；请刷新核对，勿直接重放写入",
        ),
        Some(_) => AppErrorDto::new(
            "database.query_failed",
            "PostgreSQL 无法执行该语句，请检查 SQL 与账号权限",
        ),
        None => AppErrorDto::new(
            "database.connection_failed",
            "PostgreSQL 连接失败，请检查地址、端口、数据库与服务状态",
        )
        .retryable(),
    }
}

fn ssl_mode(mode: DatabaseTlsMode) -> PgSslMode {
    match mode {
        DatabaseTlsMode::Disabled => PgSslMode::Disable,
        DatabaseTlsMode::Required => PgSslMode::Require,
        DatabaseTlsMode::VerifyCa => PgSslMode::VerifyCa,
        DatabaseTlsMode::VerifyIdentity => PgSslMode::VerifyFull,
    }
}

impl ManagedDatabaseService {
    pub(super) fn connected_postgres(
        &self,
        owner: &str,
        id: &str,
    ) -> AppResult<Arc<PostgresConnection>> {
        validate_id(id)?;
        let connection = self
            .0
            .postgres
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
        if connection.cancellation.is_cancelled()
            || !connection.ready.is_cancelled()
            || !matches!(*connection.result.read(), Some(Ok(SqlOpen::Session)))
        {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "连接已关闭，请重新连接",
            ));
        }
        Ok(connection)
    }

    async fn start_postgres(
        &self,
        owner: &str,
        key: String,
        config: &DatabaseConnectionConfig,
        password: &DatabasePasswordChange,
        saved_id: Option<&str>,
    ) -> AppResult<Arc<PostgresConnection>> {
        self.accepting()?;
        config.validate()?;
        if config.engine != DatabaseEngine::PostgreSql {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "该连接不是 PostgreSQL",
            ));
        }
        if config.tls_mode != DatabaseTlsMode::Disabled {
            crate::install_rustls_crypto_provider();
        }
        password.validate(saved_id.is_some())?;
        if self.0.connections.read().contains_key(&key)
            || self.0.postgres.connections.read().contains_key(&key)
        {
            return Err(busy());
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
        let timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
        let mut tunnel_listener = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(
                crate::infrastructure::ssh::SshTcpTunnelListener::bind(&config.host, config.port)
                    .await?,
            )
        } else {
            None
        };
        let (host, port) = tunnel_listener
            .as_ref()
            .map(|listener| {
                let address = listener.local_address();
                (address.ip().to_string(), address.port())
            })
            .unwrap_or_else(|| (config.host.clone(), config.port));
        let mut options = PgConnectOptions::new_without_pgpass()
            .host(&host)
            .port(port)
            .username(&config.username)
            .database(config.postgres_database.as_deref().unwrap_or("postgres"))
            .ssl_mode(ssl_mode(config.tls_mode))
            .statement_cache_capacity(0)
            .application_name("DeveloperToolbox")
            .disable_statement_logging();
        if let Some(certificate) = &config.tls_ca_certificate {
            options = options.ssl_root_cert_from_pem(certificate.as_bytes().to_vec());
        }
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .min_connections(0)
            .idle_timeout(Some(Duration::from_secs(300)))
            .max_lifetime(Some(Duration::from_secs(1800)))
            .acquire_timeout(timeout)
            .connect_lazy_with(options);
        let connection = Arc::new(PostgresConnection {
            owner: owner.into(),
            pool,
            cancellation: self.0.shutdown.child_token(),
            ready: CancellationToken::new(),
            finished: CancellationToken::new(),
            result: RwLock::new(None),
            ssh_latency_ms: RwLock::new(None),
            database_latency_ms: RwLock::new(None),
        });
        self.accepting()?;
        self.0
            .postgres
            .connections
            .write()
            .insert(key.clone(), connection.clone());
        let inner = self.0.clone();
        let worker = connection.clone();
        let saved_id = saved_id.map(str::to_owned);
        let password = password.clone();
        let ssh_config = config.clone();
        let ssh_saved_id = saved_id.clone();
        self.0.tracker.spawn(async move {
            let registration = inner.tasks.register(format!("database:{key}"), "database_connection");
            inner.tasks.set_state(&registration.id, TaskState::Running);
            let credential_repository = inner.repository.clone();
            let mut credentials = tokio::spawn(async move {
                credential_repository.password(saved_id.as_deref(), &password).await
            });
            let mut received = false;
            let mut tunnel = None;
            let result = async {
                if let Some(listener) = tunnel_listener.take() {
                    let started = Instant::now();
                    let prepared = super::ssh_config::prepare(&inner, &ssh_config, ssh_saved_id.as_deref()).await?;
                    let opened = tokio::select! { biased;
                        result = listener.start(prepared, worker.cancellation.clone(), timeout) => result,
                        _ = registration.cancellation.cancelled() => Err(cancelled()),
                    }?;
                    tunnel = Some(opened);
                    *worker.ssh_latency_ms.write() = Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32);
                }
                let secret = tokio::select! { biased;
                    _ = worker.cancellation.cancelled() => return Err(cancelled()),
                    _ = registration.cancellation.cancelled() => return Err(cancelled()),
                    result = &mut credentials => result,
                };
                received = true;
                let secret = secret.map_err(|_| AppErrorDto::new("database.storage_failed", "无法读取连接凭据"))??;
                let mut options = worker.pool.connect_options().as_ref().clone();
                if !secret.is_empty() { options = options.password(secret.as_str()); }
                if key.starts_with("test:") {
                    return tokio::select! {
                        biased;
                        _ = worker.cancellation.cancelled() => Err(cancelled()),
                        _ = registration.cancellation.cancelled() => Err(cancelled()),
                        result = test_sql_once(&options, timeout, &worker.database_latency_ms, db_error, Self::postgres_names) => result,
                    };
                }
                worker.pool.set_connect_options(options);
                let started = Instant::now();
                tokio::select! { biased;
                    _ = worker.cancellation.cancelled() => Err(cancelled()),
                    _ = registration.cancellation.cancelled() => Err(cancelled()),
                    result = worker.pool.acquire() => {
                        let result = result.map(|_| SqlOpen::Session).map_err(db_error);
                        if result.is_ok() { *worker.database_latency_ms.write() = Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32); }
                        result
                    }
                }
            }.await;
            if !received { let _ = credentials.await; }
            drop(operation);
            if let Err(error) = &result {
                if !key.starts_with("test:") && error.code != "database.cancelled" {
                    inner.errors.write().insert(key.clone(), error.code.clone());
                }
            } else if !key.starts_with("test:") {
                inner.errors.write().remove(&key);
            }
            *worker.result.write() = Some(result.clone());
            worker.ready.cancel();
            if matches!(result, Ok(SqlOpen::Session)) {
                tokio::select! {
                    _ = worker.cancellation.cancelled() => {},
                    _ = registration.cancellation.cancelled() => {},
                }
            }
            worker.cancellation.cancel();
            if let Some(tunnel) = tunnel
                && let Err(error) = tunnel.close().await
            {
                inner.errors.write().insert(key.clone(), error.code);
            }
            worker.pool.close().await;
            inner.postgres.connections.write().remove(&key);
            inner.tasks.set_state(&registration.id, if result.is_ok() { TaskState::Completed } else { TaskState::Failed });
            inner.tasks.remove(&registration.id);
            drop(tunnel_slot);
            drop(physical);
            drop(logical);
            worker.finished.cancel();
        });
        Ok(connection)
    }

    pub(super) async fn connect_postgres(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
        let connection = {
            let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
            if let Some(existing) = self.0.postgres.connections.read().get(id).cloned() {
                if existing.owner != owner {
                    return Err(AppErrorDto::new(
                        "database.owner_mismatch",
                        "连接属于其他窗口",
                    ));
                }
                existing
            } else {
                let config = self.0.repository.get(id).await?.config;
                self.start_postgres(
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

    pub(super) async fn close_postgres(&self, owner: &str, id: &str) -> AppResult<()> {
        let connection = self.0.postgres.connections.read().get(id).cloned();
        if let Some(connection) = connection {
            if connection.owner != owner {
                return Err(AppErrorDto::new(
                    "database.owner_mismatch",
                    "连接属于其他窗口",
                ));
            }
            super::query::wait_connection_sessions(&self.0, id).await;
            connection.cancellation.cancel();
            tokio::time::timeout(Duration::from_secs(3), connection.finished.cancelled())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL 连接仍在释放").retryable()
                })?;
        }
        Ok(())
    }

    pub(super) async fn test_postgres(
        &self,
        owner: &str,
        request: TestDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionTestResult> {
        validate_id(&request.operation_id)?;
        let key = format!("test:{owner}:{}", request.operation_id);
        let started = Instant::now();
        let connection = self
            .start_postgres(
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
        Ok(DatabaseConnectionTestResult {
            latency_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            ssh_latency_ms: *connection.ssh_latency_ms.read(),
            database_latency_ms: connection.database_latency_ms.read().unwrap_or_default(),
            databases,
        })
    }

    pub(super) async fn postgres_databases(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        let connection = self.connected_postgres(owner, id)?;
        self.read_postgres_databases(&connection).await
    }

    async fn postgres_names(raw: &mut PgConnection) -> AppResult<Vec<String>> {
        let rows = sqlx::query("SELECT datname FROM pg_catalog.pg_database WHERE datallowconn AND NOT datistemplate ORDER BY datname LIMIT 129")
                .fetch_all(raw).await.map_err(db_error)?;
        if rows.len() > 128 {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "可见数据库超过 128 个上限",
            ));
        }
        rows.iter()
            .map(|row| row.try_get::<String, _>("datname").map_err(db_error))
            .collect()
    }

    async fn read_postgres_databases(
        &self,
        connection: &PostgresConnection,
    ) -> AppResult<Vec<String>> {
        let read = async {
            let mut raw = connection.pool.acquire().await.map_err(db_error)?;
            Self::postgres_names(&mut raw).await
        };
        tokio::select! { biased;
            _ = connection.cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout(Duration::from_secs(10), read) => result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "读取 PostgreSQL 数据库列表超时").retryable())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::{database::Persistence, protection::TestDataProtector},
        modules::managed_databases::domain::SaveDatabaseConnectionRequest,
        tasks::TaskRegistry,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use tokio::sync::Semaphore;

    async fn capture_query(
        service: &ManagedDatabaseService,
        session_id: &str,
        sql: Option<&str>,
        action: Option<DatabaseTransactionAction>,
    ) -> Vec<DatabaseQueryFrame> {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(32);
        let acknowledger = service.clone();
        let sink = move |frame: DatabaseQueryFrame| {
            let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            let task_id = frame.task_id.clone();
            let sequence = frame.sequence;
            if sender.try_send(frame).is_err() {
                return false;
            }
            if !terminal {
                let _ = acknowledger.ack_query("main", &task_id, sequence);
            }
            true
        };
        let operation_id = uuid::Uuid::new_v4().to_string();
        let task_id = match action {
            Some(action) => service.control_transaction(
                "main",
                ControlDatabaseTransactionRequest {
                    session_id: session_id.into(),
                    operation_id,
                    action,
                },
                sink,
            ),
            None => service.start_query(
                "main",
                StartDatabaseQueryRequest {
                    session_id: session_id.into(),
                    operation_id,
                    sql: sql.unwrap_or_default().into(),
                    timeout_seconds: 15,
                    allow_implicit_commit: false,
                },
                sink,
            ),
        }
        .expect("enqueue PostgreSQL query");
        let mut frames = Vec::new();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .expect("PostgreSQL query frame timeout")
                .expect("query stream stays open");
            if frame.task_id == task_id {
                let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
                frames.push(frame);
                if terminal {
                    return frames;
                }
            }
        }
    }

    async fn capture_table(
        service: &ManagedDatabaseService,
        session_id: &str,
        database: &str,
        schema: &str,
        table: &str,
    ) -> Vec<DatabaseQueryFrame> {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(32);
        let acknowledger = service.clone();
        let sink = move |frame: DatabaseQueryFrame| {
            let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            let task_id = frame.task_id.clone();
            let sequence = frame.sequence;
            if sender.try_send(frame).is_err() {
                return false;
            }
            if !terminal {
                let _ = acknowledger.ack_query("main", &task_id, sequence);
            }
            true
        };
        let task_id = service
            .browse_table(
                "main",
                BrowseDatabaseTableRequest {
                    session_id: session_id.into(),
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    database: database.into(),
                    schema: Some(schema.into()),
                    table: table.into(),
                    offset: 0,
                    page_size: None,
                },
                sink,
            )
            .expect("enqueue PostgreSQL table browse");
        let mut frames = Vec::new();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .expect("PostgreSQL table frame timeout")
                .expect("table stream stays open");
            if frame.task_id == task_id {
                let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
                frames.push(frame);
                if terminal {
                    return frames;
                }
            }
        }
    }

    type FrameSink = Box<dyn Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static>;

    async fn capture_task(
        service: &ManagedDatabaseService,
        enqueue: impl FnOnce(&ManagedDatabaseService, FrameSink) -> AppResult<String>,
    ) -> Vec<DatabaseQueryFrame> {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(32);
        let acknowledger = service.clone();
        let sink: FrameSink = Box::new(move |frame| {
            let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            let task_id = frame.task_id.clone();
            let sequence = frame.sequence;
            if sender.try_send(frame).is_err() {
                return false;
            }
            if !terminal {
                let _ = acknowledger.ack_query("main", &task_id, sequence);
            }
            true
        });
        let task_id = enqueue(service, sink).expect("enqueue PostgreSQL table operation");
        let mut frames = Vec::new();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .expect("PostgreSQL table operation frame timeout")
                .expect("table operation stream stays open");
            if frame.task_id == task_id {
                let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
                frames.push(frame);
                if terminal {
                    return frames;
                }
            }
        }
    }

    async fn capture_table_save(
        service: &ManagedDatabaseService,
        request: SaveDatabaseTableRequest,
    ) -> Vec<DatabaseQueryFrame> {
        capture_task(service, |service, sink| {
            service.save_table("main", request, sink)
        })
        .await
    }

    async fn capture_cell_preview(
        service: &ManagedDatabaseService,
        request: PreviewDatabaseCellRequest,
    ) -> Vec<DatabaseQueryFrame> {
        capture_task(service, |service, sink| {
            service.preview_cell("main", request, sink)
        })
        .await
    }

    #[tokio::test]
    #[ignore = "requires isolated PostgreSQL 17/16 from the P9 fixture"]
    async fn isolated_postgres_connection_verifies_tls_lists_databases_and_releases() {
        let port: u16 = std::env::var("POSTGRES_TEST_PORT")
            .expect("isolated PostgreSQL port")
            .parse()
            .expect("fixture port");
        let password = std::env::var("POSTGRES_TEST_PASSWORD").expect("isolated password");
        let certificate = String::from_utf8(
            STANDARD
                .decode(std::env::var("POSTGRES_TEST_CA_PEM_B64").expect("fixture CA"))
                .expect("base64 fixture CA"),
        )
        .expect("PEM certificate");
        let dir = tempfile::tempdir().expect("temp");
        let persistence =
            Persistence::for_test(&dir.path().join("postgres.db"), Arc::new(TestDataProtector))
                .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            crate::infrastructure::managed_database_repository::ManagedDatabaseRepository::new(
                &persistence,
                blocking.clone(),
            ),
            TaskRegistry::default(),
            blocking,
        );
        let mut config = super::super::domain::config();
        config.name = "P9 isolated PostgreSQL".into();
        config.engine = DatabaseEngine::PostgreSql;
        config.postgres_database = Some("postgres".into());
        config.host = "127.0.0.1".into();
        config.port = port;
        config.username = "toolbox_p9".into();
        config.tls_mode = DatabaseTlsMode::VerifyIdentity;
        config.tls_ca_certificate = Some(certificate);
        let view = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Replace(password),
                },
            )
            .await
            .expect("save PostgreSQL connection");
        let tested = service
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
            .expect("TLS verified connection test");
        assert!(tested.databases.contains(&"toolbox_p9".into()));
        assert!(tested.databases.contains(&"toolbox_p9_other".into()));
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );

        service
            .connect("main", &view.id)
            .await
            .expect("connect saved profile");
        assert!(
            service
                .databases("main", &view.id)
                .await
                .expect("database list")
                .contains(&"toolbox_p9".into())
        );
        let schemas = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: None,
                    table: None,
                    kind: DatabaseObjectKind::Schemas,
                    offset: 0,
                },
            )
            .await
            .expect("load PostgreSQL schemas from a non-default database");
        assert!(
            schemas
                .objects
                .iter()
                .any(|object| object.name == "commerce")
        );
        let tables = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some("commerce".into()),
                    table: None,
                    kind: DatabaseObjectKind::Tables,
                    offset: 0,
                },
            )
            .await
            .expect("load PostgreSQL schema tables");
        assert!(tables.objects.iter().any(|object| object.name == "items"));
        let columns = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some("commerce".into()),
                    table: Some("items".into()),
                    kind: DatabaseObjectKind::Columns,
                    offset: 0,
                },
            )
            .await
            .expect("load PostgreSQL table columns");
        assert!(
            columns
                .objects
                .iter()
                .any(|object| object.name == "payload")
        );
        assert!(columns.objects.iter().any(|object| object.name == "bytes"));
        let indexes = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some("commerce".into()),
                    table: Some("items".into()),
                    kind: DatabaseObjectKind::Indexes,
                    offset: 0,
                },
            )
            .await
            .expect("load PostgreSQL table indexes");
        assert!(
            indexes
                .objects
                .iter()
                .any(|object| object.name == "items_pkey")
        );
        let foreign_keys = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some("commerce".into()),
                    table: Some("child_values".into()),
                    kind: DatabaseObjectKind::ForeignKeys,
                    offset: 0,
                },
            )
            .await
            .expect("load PostgreSQL table foreign keys");
        assert!(
            foreign_keys
                .objects
                .iter()
                .any(|object| object.name == "child_values_parent_id_fkey")
        );
        let session = service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: view.id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: Some("toolbox_p9".into()),
                },
            )
            .await
            .expect("open isolated PostgreSQL query session");
        let browsed = capture_table(&service, &session.id, "toolbox_p9", "commerce", "items").await;
        assert!(
            browsed.iter().any(|frame| matches!(
                &frame.payload,
                DatabaseQueryPayload::TableInfo { definition }
                    if definition.schema.as_deref() == Some("commerce")
                        && definition.columns.iter().any(|column| column.name == "payload")
                        && definition.editable
            )),
            "PostgreSQL table metadata: {:?}",
            browsed
        );
        assert!(
            browsed.iter().any(|frame| matches!(
                &frame.payload,
                DatabaseQueryPayload::Rows { rows }
                    if rows.iter().any(|row| matches!(&row[1], DatabaseValue::Text { value, .. } if value == "first"))
            )),
            "PostgreSQL table rows: {:?}",
            browsed
        );
        assert!(
            browsed.iter().any(|frame| matches!(
                &frame.payload,
                DatabaseQueryPayload::Terminal { error: None, .. }
            )),
            "PostgreSQL table browse terminal: {:?}",
            browsed
        );
        let definition = browsed
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::TableInfo { definition } => Some(definition.clone()),
                _ => None,
            })
            .expect("PostgreSQL table definition");
        let original_hash = browsed
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::Rows { rows } => {
                    rows.first().and_then(|row| match row.last() {
                        Some(DatabaseValue::Text { value, .. }) => Some(value.clone()),
                        _ => None,
                    })
                }
                _ => None,
            })
            .expect("PostgreSQL row fingerprint");
        let original_key = vec![DatabaseColumnEdit {
            column: "id".into(),
            value: DatabaseEditValue::Scalar { value: "1".into() },
        }];
        let preview = capture_cell_preview(
            &service,
            PreviewDatabaseCellRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: "toolbox_p9".into(),
                schema: Some("commerce".into()),
                table: "items".into(),
                schema_hash: definition.schema_hash.clone(),
                original_key: original_key.clone(),
                original_hash: original_hash.clone(),
                column: "payload".into(),
            },
        )
        .await;
        assert!(
            preview.iter().any(|frame| matches!(
                &frame.payload,
                DatabaseQueryPayload::CellPreview {
                    total_bytes,
                    truncated: false,
                    is_null: false,
                    ..
                } if total_bytes == "19"
            )),
            "PostgreSQL cell preview metadata: {:?}",
            preview
        );
        let preview_text = preview
            .iter()
            .filter_map(|frame| match &frame.payload {
                DatabaseQueryPayload::CellPreviewChunk { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(preview_text, "{\"kind\": \"fixture\"}");
        let saved = capture_table_save(
            &service,
            SaveDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: "toolbox_p9".into(),
                schema: Some("commerce".into()),
                table: "items".into(),
                schema_hash: definition.schema_hash.clone(),
                changes: vec![DatabaseRowChange::Update {
                    original_key: original_key.clone(),
                    original_hash: original_hash.clone(),
                    values: vec![DatabaseColumnEdit {
                        column: "label".into(),
                        value: DatabaseEditValue::Scalar {
                            value: "temporary".into(),
                        },
                    }],
                }],
            },
        )
        .await;
        assert!(
            matches!(
                &saved.last().expect("PostgreSQL save terminal").payload,
                DatabaseQueryPayload::Terminal {
                    error: None,
                    table_save: Some(result),
                    ..
                } if result.updated == 1 && result.committed
            ),
            "PostgreSQL autocommit table save: {:?}",
            saved
        );
        let changed = capture_table(&service, &session.id, "toolbox_p9", "commerce", "items").await;
        let changed_hash = changed
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::Rows { rows } => {
                    rows.first().and_then(|row| match row.last() {
                        Some(DatabaseValue::Text { value, .. }) => Some(value.clone()),
                        _ => None,
                    })
                }
                _ => None,
            })
            .expect("updated PostgreSQL row fingerprint");
        let restored = capture_table_save(
            &service,
            SaveDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: "toolbox_p9".into(),
                schema: Some("commerce".into()),
                table: "items".into(),
                schema_hash: definition.schema_hash.clone(),
                changes: vec![DatabaseRowChange::Update {
                    original_key,
                    original_hash: changed_hash,
                    values: vec![DatabaseColumnEdit {
                        column: "label".into(),
                        value: DatabaseEditValue::Scalar {
                            value: "first".into(),
                        },
                    }],
                }],
            },
        )
        .await;
        assert!(
            matches!(
                &restored.last().expect("PostgreSQL restore terminal").payload,
                DatabaseQueryPayload::Terminal {
                    error: None,
                    table_save: Some(result),
                    ..
                } if result.updated == 1 && result.committed
            ),
            "PostgreSQL second autocommit table save: {:?}",
            restored
        );
        let typed = capture_query(
            &service,
            &session.id,
            Some("SELECT 12::SMALLINT, 42::INTEGER, 9007199254740993::BIGINT, 12345.6700::NUMERIC, TRUE, 'alpha'::TEXT, DATE '2024-01-02', TIME '03:04:05.123456', TIMESTAMP '2024-01-02 03:04:05.123456', TIMESTAMPTZ '2024-01-02 03:04:05.123456+00', '{\"ok\":true}'::JSONB, decode('00ff','hex')"),
            None,
        )
        .await;
        let row = typed
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::Rows { rows } => rows.first(),
                _ => None,
            })
            .expect("typed PostgreSQL row");
        assert!(matches!(&row[0], DatabaseValue::Integer { value } if value == "12"));
        assert!(matches!(&row[2], DatabaseValue::Integer { value } if value == "9007199254740993"));
        assert!(matches!(&row[3], DatabaseValue::Decimal { value } if value == "12345.6700"));
        assert!(matches!(&row[4], DatabaseValue::Integer { value } if value == "1"));
        assert!(matches!(&row[6], DatabaseValue::Temporal { value, .. } if value == "2024-01-02"));
        assert!(matches!(&row[10], DatabaseValue::Json { value, .. } if value == "{\"ok\":true}"));
        assert!(
            matches!(&row[11], DatabaseValue::Binary { base64, bytes: 2, .. } if base64 == "AP8=")
        );

        let manual = capture_query(
            &service,
            &session.id,
            None,
            Some(DatabaseTransactionAction::SetManual),
        )
        .await;
        assert!(
            matches!(&manual.last().expect("manual status").payload, DatabaseQueryPayload::Terminal { transaction, .. } if transaction.mode == DatabaseTransactionMode::Manual)
        );
        let active = capture_query(&service, &session.id, Some("SELECT 1"), None).await;
        assert!(
            matches!(&active.last().expect("active status").payload, DatabaseQueryPayload::Terminal { transaction, .. } if transaction.state == DatabaseTransactionState::Active),
            "active query terminal: {:?}",
            active.last()
        );
        let manual_browse =
            capture_table(&service, &session.id, "toolbox_p9", "commerce", "items").await;
        let manual_definition = manual_browse
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::TableInfo { definition } => Some(definition.clone()),
                _ => None,
            })
            .expect("manual PostgreSQL table definition");
        let manual_hash = manual_browse
            .iter()
            .find_map(|frame| match &frame.payload {
                DatabaseQueryPayload::Rows { rows } => {
                    rows.first().and_then(|row| match row.last() {
                        Some(DatabaseValue::Text { value, .. }) => Some(value.clone()),
                        _ => None,
                    })
                }
                _ => None,
            })
            .expect("manual PostgreSQL row fingerprint");
        let manual_save = capture_table_save(
            &service,
            SaveDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: "toolbox_p9".into(),
                schema: Some("commerce".into()),
                table: "items".into(),
                schema_hash: manual_definition.schema_hash,
                changes: vec![DatabaseRowChange::Update {
                    original_key: vec![DatabaseColumnEdit {
                        column: "id".into(),
                        value: DatabaseEditValue::Scalar { value: "1".into() },
                    }],
                    original_hash: manual_hash,
                    values: vec![DatabaseColumnEdit {
                        column: "label".into(),
                        value: DatabaseEditValue::Scalar {
                            value: "rolled back".into(),
                        },
                    }],
                }],
            },
        )
        .await;
        assert!(
            matches!(
                &manual_save.last().expect("manual PostgreSQL save terminal").payload,
                DatabaseQueryPayload::Terminal {
                    error: None,
                    table_save: Some(result),
                    transaction,
                    ..
                } if result.updated == 1 && !result.committed && transaction.state == DatabaseTransactionState::Active
            ),
            "PostgreSQL manual transaction save: {:?}",
            manual_save
        );
        capture_query(
            &service,
            &session.id,
            None,
            Some(DatabaseTransactionAction::Rollback),
        )
        .await;
        let rolled_back =
            capture_table(&service, &session.id, "toolbox_p9", "commerce", "items").await;
        assert!(
            rolled_back.iter().any(|frame| matches!(
                &frame.payload,
                DatabaseQueryPayload::Rows { rows }
                    if rows.iter().any(|row| matches!(&row[1], DatabaseValue::Text { value, .. } if value == "first"))
            )),
            "PostgreSQL manual table save rollback: {:?}",
            rolled_back
        );
        service
            .close_session("main", &session.id)
            .await
            .expect("close PostgreSQL query session");
        assert!(service.0.postgres.sessions.read().is_empty());
        service
            .close("main", &view.id)
            .await
            .expect("close saved profile");
        assert!(service.0.postgres.connections.read().is_empty());
        assert_eq!(
            service.0.logical_slots.available_permits(),
            MAX_ACTIVE_CONNECTIONS
        );
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );

        let wrong_ca = String::from_utf8(
            STANDARD
                .decode(std::env::var("POSTGRES_TEST_WRONG_CA_PEM_B64").expect("wrong fixture CA"))
                .expect("base64 wrong CA"),
        )
        .expect("PEM certificate");
        let mut wrong_tls_config = config.clone();
        wrong_tls_config.tls_ca_certificate = Some(wrong_ca);
        let tls_error = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: Some(view.id.clone()),
                    config: wrong_tls_config,
                    password: DatabasePasswordChange::Keep,
                },
            )
            .await
            .expect_err("reject untrusted PostgreSQL certificate");
        assert_eq!(tls_error.code, "database.tls_failed");
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );

        let error = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config,
                    password: DatabasePasswordChange::Replace("wrong isolated password".into()),
                },
            )
            .await
            .expect_err("reject bad authentication");
        assert_eq!(error.code, "database.auth_failed");
        assert!(service.0.postgres.connections.read().is_empty());
        assert_eq!(
            service.0.physical_slots.available_permits(),
            MAX_PHYSICAL_CONNECTIONS
        );

        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }
}
