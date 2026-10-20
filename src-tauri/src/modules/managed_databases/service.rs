use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use futures::TryStreamExt;
use parking_lot::RwLock;
use sqlx::{
    ConnectOptions, MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode},
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::domain::*;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::managed_database_repository::ManagedDatabaseRepository;
use crate::tasks::{TaskRegistry, TaskState};

pub(super) struct Connection {
    pub(super) owner: String,
    pub(super) metadata_slot: Semaphore,
    pub(super) pool: MySqlPool,
    pub(super) cancellation: CancellationToken,
    pub(super) ready: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) result: RwLock<Option<AppResult<()>>>,
}

pub(super) struct Inner {
    pub(super) repository: ManagedDatabaseRepository,
    pub(super) connections: RwLock<HashMap<String, Arc<Connection>>>,
    pub(super) errors: RwLock<HashMap<String, String>>,
    pub(super) logical_slots: Arc<Semaphore>,
    pub(super) physical_slots: Arc<Semaphore>,
    pub(super) operation_slots: Arc<Semaphore>,
    pub(super) read_slots: Semaphore,
    pub(super) mutation: Mutex<()>,
    pub(super) shutdown: CancellationToken,
    pub(super) tracker: TaskTracker,
    pub(super) tasks: TaskRegistry,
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
        Self(Arc::new(Inner {
            repository,
            connections: RwLock::new(HashMap::new()),
            errors: RwLock::new(HashMap::new()),
            logical_slots: Arc::new(Semaphore::new(MAX_ACTIVE_CONNECTIONS)),
            physical_slots: Arc::new(Semaphore::new(MAX_PHYSICAL_CONNECTIONS)),
            operation_slots: Arc::new(Semaphore::new(MAX_CONNECTION_OPERATIONS)),
            read_slots: Semaphore::new(4),
            mutation: Mutex::new(()),
            shutdown: CancellationToken::new(),
            tracker: TaskTracker::new(),
            tasks,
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
        let errors = self.0.errors.read();
        for view in &mut views {
            if let Some(connection) = connections.get(&view.id) {
                view.state = if connection.cancellation.is_cancelled() {
                    DatabaseConnectionState::Closing
                } else if connection.ready.is_cancelled() {
                    DatabaseConnectionState::Connected
                } else {
                    DatabaseConnectionState::Connecting
                };
            } else if let Some(code) = errors.get(&view.id) {
                view.state = DatabaseConnectionState::Failed;
                view.last_error_code = Some(code.clone());
            }
        }
        Ok(views)
    }

    pub async fn save(
        &self,
        owner: &str,
        request: SaveDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionView> {
        self.accepting()?;
        request.config.validate()?;
        request.password.validate(request.id.is_some())?;
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        if let Some(id) = &request.id {
            self.close_key(owner, id).await?;
        }
        self.accepting()?;
        let view = self.0.repository.save(&request).await?;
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
        let mut connections = self.0.connections.write();
        self.accepting()?;
        if connections.contains_key(&key) {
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
        self.accepting()?;
        let timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
        // P1 is direct TCP. TLS and verified certificate configuration are delivered in P8.
        // Never construct a connection URL, enable LOCAL INFILE, or log the driver options.
        let options = MySqlConnectOptions::new()
            .host(&config.host)
            .port(config.port)
            .username(&config.username)
            .ssl_mode(MySqlSslMode::Disabled)
            .statement_cache_capacity(0)
            .disable_statement_logging();
        let pool = MySqlPoolOptions::new()
            .max_connections(1)
            .min_connections(0)
            .idle_timeout(Some(Duration::from_secs(300)))
            .max_lifetime(Some(Duration::from_secs(1800)))
            .acquire_timeout(timeout)
            .connect_lazy_with(options);
        let connection = Arc::new(Connection {
            owner: owner.into(),
            metadata_slot: Semaphore::new(1),
            pool,
            cancellation: self.0.shutdown.child_token(),
            ready: CancellationToken::new(),
            finished: CancellationToken::new(),
            result: RwLock::new(None),
        });
        connections.insert(key.clone(), connection.clone());
        drop(connections);
        let inner = self.0.clone();
        let password = password.clone();
        let saved_id = saved_id.map(str::to_owned);
        let worker = connection.clone();
        self.0.tracker.spawn(async move {
            let registration = inner.tasks.register(format!("database:{key}"), "database_connection");
            inner.tasks.set_state(&registration.id, TaskState::Running);
            // A dropped spawn_blocking join does not cancel DPAPI. This child is
            // owned by the connection worker and drained before releasing its slots.
            let credential_repository = inner.repository.clone();
            let mut credentials = tokio::spawn(async move {
                credential_repository.password(saved_id.as_deref(), &password).await
            });
            let mut credentials_received = false;
            let establish = async {
                let secret = (&mut credentials).await;
                credentials_received = true;
                let secret = secret.map_err(|_| AppErrorDto::new("database.storage_failed", "无法读取连接凭据"))??;
                let options = worker.pool.connect_options().as_ref().clone();
                // SQLx distinguishes no password from Some(""): an empty password
                // must omit the auth response rather than hash an empty string.
                let options = if secret.is_empty() { options } else { options.password(&secret) };
                worker.pool.set_connect_options(options);
                worker.pool.acquire().await.map(drop).map_err(driver_error)
            };
            let result = tokio::select! {
                biased;
                _ = worker.cancellation.cancelled() => Err(cancelled()),
                _ = registration.cancellation.cancelled() => Err(cancelled()),
                result = tokio::time::timeout(timeout, establish) => match result {
                    Ok(result) => result,
                    Err(_) => Err(AppErrorDto::new("database.timeout", "数据库连接超时").retryable()),
                }
            };
            if !credentials_received { let _ = credentials.await; }
            drop(operation);
            if let Err(error) = &result {
                if !key.starts_with("test:") && error.code != "database.cancelled" { inner.errors.write().insert(key.clone(), error.code.clone()); }
            } else { inner.errors.write().remove(&key); }
            *worker.result.write() = Some(result.clone());
            worker.ready.cancel();
            if result.is_ok() {
                tokio::select! {
                    _ = worker.cancellation.cancelled() => {},
                    _ = registration.cancellation.cancelled() => {},
                    _ = tokio::time::sleep(Duration::from_secs(10)), if key.starts_with("test:") => {}
                }
            }
            worker.cancellation.cancel();
            super::query::wait_connection_sessions(&inner, &key).await;
            worker.pool.close().await;
            inner.connections.write().remove(&key);
            inner.tasks.set_state(&registration.id, if result.is_ok() { TaskState::Completed } else { TaskState::Failed });
            inner.tasks.remove(&registration.id);
            drop(physical); drop(logical);
            worker.finished.cancel();
        });
        Ok(connection)
    }

    pub async fn connect(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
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
                let config = self.0.repository.get(id).await?.config;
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
        result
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

    async fn read_databases(&self, connection: &Connection) -> AppResult<Vec<String>> {
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let read = async {
            let mut rows =
                sqlx::query_scalar::<_, String>("SHOW DATABASES").fetch(&connection.pool);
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
        request: TestDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionTestResult> {
        validate_id(&request.operation_id)?;
        let key = format!("test:{}:{}", owner, request.operation_id);
        let start = Instant::now();
        let connection = self
            .start(
                owner,
                key.clone(),
                &request.config,
                &request.password,
                request.saved_connection_id.as_deref(),
            )
            .await?;
        connection.ready.cancelled().await;
        let connected = connection.result.read().clone().ok_or_else(cancelled)?;
        let result = match connected {
            Ok(()) => self.read_databases(&connection).await,
            Err(error) => Err(error),
        };
        self.close_key(owner, &key).await?;
        Ok(DatabaseConnectionTestResult {
            latency_ms: start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            databases: result?,
        })
    }

    pub async fn cancel_test(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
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
        self.0.tracker.close();
    }

    pub async fn wait_for_shutdown(&self) {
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
}
