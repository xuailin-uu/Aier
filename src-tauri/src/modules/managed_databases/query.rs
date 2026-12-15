use super::{
    domain::*,
    query_plan, query_values,
    service::{Connection, Inner, ManagedDatabaseService, SqlOpen, busy, cancelled, driver_error},
};
use crate::{
    error::{AppErrorDto, AppResult},
    tasks::TaskState,
};
use futures::TryStreamExt;
use parking_lot::{Mutex, RwLock};
use sqlx::Either;
use sqlx::{
    ConnectOptions, Connection as _, Executor, Row, SqlSafeStr, Statement,
    mysql::{MySqlConnectOptions, MySqlConnection, MySqlSslMode},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

#[path = "postgres_query.rs"]
mod postgres_execution;
#[path = "query_rows.rs"]
mod row_execution;
#[path = "sqlite_query.rs"]
mod sqlite_execution;
#[path = "table_execution.rs"]
mod table_execution;
#[path = "query_termination.rs"]
mod termination;

enum TableWork {
    Browse(BrowseDatabaseTableRequest),
    Save(SaveDatabaseTableRequest),
    Preview(PreviewDatabaseCellRequest),
}

struct ServerIdentity {
    thread_id: u32,
    server_uuid: uuid::Uuid,
    lock_name: zeroize::Zeroizing<String>,
}
struct OwnedConnection {
    mysql: MySqlConnection,
    identity: ServerIdentity,
}
struct FailedStop {
    id: String,
    session_id: String,
    owner: String,
    error: AppErrorDto,
}

type Sink = Arc<dyn Fn(DatabaseQueryFrame) -> bool + Send + Sync>;
struct Pending {
    sequence: u32,
    sent: Instant,
    _slot: OwnedSemaphorePermit,
}
pub(super) struct QueryTask {
    id: String,
    owner: String,
    session_id: String,
    operation_id: String,
    session_cancellation: CancellationToken,
    execution_ended: AtomicBool,
    cancellation: CancellationToken,
    finished: CancellationToken,
    pending: Mutex<VecDeque<Pending>>,
    acknowledged: Notify,
    blocking: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}
async fn drain_blocking(task: &QueryTask) -> AppResult<()> {
    let mut blocking = task.blocking.lock().await;
    let result = if let Some(job) = blocking.as_mut() {
        job.await
            .map_err(|_| invalid("changes", "表数据校验任务失败"))
    } else {
        Ok(())
    };
    // Clear even a failed join: a completed JoinHandle must never be polled twice.
    *blocking = None;
    result
}

pub(super) struct QueryWork {
    task: Arc<QueryTask>,
    request: StartDatabaseQueryRequest,
    transaction: Option<DatabaseTransactionAction>,
    table: Option<Arc<TableWork>>,
    sink: Sink,
    _slot: OwnedSemaphorePermit,
}
struct Session {
    view: DatabaseSessionView,
    owner: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
    ready: CancellationToken,
    result: RwLock<Option<AppResult<()>>>,
    active: Mutex<Option<Arc<QueryTask>>>,
    last_operation: Mutex<Option<(String, String)>>,
    transaction: RwLock<DatabaseTransactionStatus>,
    sender: mpsc::Sender<QueryWork>,
}

pub(super) struct QueryRuntime {
    sessions: RwLock<HashMap<String, Arc<Session>>>,
    sqlite_sessions: RwLock<HashMap<String, Arc<sqlite_execution::SqliteSession>>>,
    tasks: RwLock<HashMap<String, Arc<QueryTask>>>,
    schema_changes: Mutex<HashSet<(String, String)>>,
    slots: Arc<Semaphore>,
    frames: Arc<Semaphore>,
    failed_stops: Mutex<VecDeque<FailedStop>>,
}
impl Default for QueryRuntime {
    fn default() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            sqlite_sessions: RwLock::new(HashMap::new()),
            tasks: RwLock::new(HashMap::new()),
            schema_changes: Mutex::new(HashSet::new()),
            slots: Arc::new(Semaphore::new(MAX_QUERIES)),
            frames: Arc::new(Semaphore::new(8)),
            failed_stops: Mutex::new(VecDeque::with_capacity(8)),
        }
    }
}

pub(super) struct DatabaseSchemaChangeGuard {
    service: ManagedDatabaseService,
    key: (String, String),
}

impl Drop for DatabaseSchemaChangeGuard {
    fn drop(&mut self) {
        self.service
            .0
            .queries
            .schema_changes
            .lock()
            .remove(&self.key);
    }
}

fn stale() -> AppErrorDto {
    AppErrorDto::new(
        "database.stale_session",
        "查询会话已关闭，请重新运行以建立新会话",
    )
}
fn owner_error() -> AppErrorDto {
    AppErrorDto::new("database.owner_mismatch", "会话或任务属于其他窗口")
}
fn limit(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.limit_exceeded", message)
}
fn timeout(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.timeout", message).retryable()
}
fn consumer() -> AppErrorDto {
    AppErrorDto::new(
        "database.consumer_disconnected",
        "查询结果未在 5 秒内被消费，会话已关闭",
    )
}

pub(super) fn query_error(error: sqlx::Error) -> AppErrorDto {
    if matches!(
        &error,
        sqlx::Error::ColumnDecode { .. }
            | sqlx::Error::ColumnNotFound(_)
            | sqlx::Error::ColumnIndexOutOfBounds { .. }
            | sqlx::Error::Decode(_)
            | sqlx::Error::TypeNotFound { .. }
    ) {
        return AppErrorDto::new(
            "database.unsupported_operation",
            "服务器返回的字段或类型与预期不一致，无法保真读取",
        );
    }
    let number = error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
        .map(|error| error.number());
    match number {
        Some(1064 | 1149) => invalid("sql", "SQL 语法无效，请检查服务器语法与标识符"),
        Some(1304) => AppErrorDto::new(
            "database.conflict",
            "同名函数已存在，请修改名称或先删除原函数",
        ),
        Some(1305) => AppErrorDto::new("database.not_found", "目标函数不存在或不可见"),
        Some(1418 | 1419) => AppErrorDto::new(
            "database.function_creation_restricted",
            "服务器的二进制日志策略限制创建函数，请检查函数声明与账号权限，或联系管理员确认服务器策略",
        ),
        Some(1370) => {
            AppErrorDto::new("database.permission_denied", "当前账号没有操作该函数的权限")
        }
        Some(1054) => invalid("sql", "查询引用的字段不存在"),
        Some(1049 | 1146) => AppErrorDto::new("database.not_found", "查询目标数据库或表不存在"),
        Some(1062 | 1451 | 1452 | 3819) => AppErrorDto::new(
            "database.conflict",
            "写入违反唯一键、外键或检查约束；请检查数据，失败会话已关闭",
        ),
        Some(1213) => AppErrorDto::new(
            "database.deadlock",
            "服务器检测到死锁并回滚事务，会话已关闭；未自动重试写入",
        ),
        Some(1205) => timeout("服务器锁等待超时"),
        Some(1792) => AppErrorDto::new(
            "database.unsupported_operation",
            "服务器拒绝在只读事务中执行该操作",
        ),
        Some(1044 | 1045 | 1142 | 1227 | 1698) => driver_error(error),
        None => {
            let error = driver_error(error);
            if error.code == "database.connection_failed" {
                AppErrorDto::new(
                    "database.execution_unknown",
                    "连接中断，无法确认当前语句是否已提交；请核对服务器数据，勿直接重放写入",
                )
            } else {
                error
            }
        }
        Some(_) => AppErrorDto::new(
            "database.query_failed",
            "服务器无法执行该查询，请检查 SQL 与账号权限",
        ),
    }
}

impl ManagedDatabaseService {
    pub(super) fn connected(&self, owner: &str, id: &str) -> AppResult<Arc<Connection>> {
        validate_id(id)?;
        let connection = self
            .0
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(stale)?;
        if connection.owner != owner {
            return Err(owner_error());
        }
        if connection.cancellation.is_cancelled()
            || !connection.ready.is_cancelled()
            || !matches!(*connection.result.read(), Some(Ok(SqlOpen::Session)))
        {
            return Err(stale());
        }
        Ok(connection)
    }

    pub(super) fn active_database_sessions(&self, connection_id: &str, database: &str) -> u32 {
        let mysql = self
            .0
            .queries
            .sessions
            .read()
            .values()
            .filter(|session| {
                session.view.connection_id == connection_id
                    && session.view.database.as_deref() == Some(database)
            })
            .count();
        let sqlite = self
            .0
            .queries
            .sqlite_sessions
            .read()
            .values()
            .filter(|session| {
                session.view.connection_id == connection_id
                    && session.view.database.as_deref() == Some(database)
            })
            .count();
        mysql.saturating_add(sqlite).min(u32::MAX as usize) as u32
    }

    pub(super) fn reserve_database_schema_change(
        &self,
        connection_id: &str,
        database: &str,
    ) -> AppResult<DatabaseSchemaChangeGuard> {
        validate_id(connection_id)?;
        validate_database_name(database)?;
        let key = (connection_id.to_owned(), database.to_owned());
        let mut changes = self.0.queries.schema_changes.lock();
        if !changes.insert(key.clone()) {
            return Err(busy());
        }
        drop(changes);
        Ok(DatabaseSchemaChangeGuard {
            service: self.clone(),
            key,
        })
    }

    pub async fn open_session(
        &self,
        owner: &str,
        request: OpenDatabaseSessionRequest,
    ) -> AppResult<DatabaseSessionView> {
        self.accepting()?;
        validate_id(&request.tab_id)?;
        if let Some(database) = &request.database {
            validate_database_name(database)?;
        }
        if self
            .0
            .sqlite
            .connections
            .read()
            .contains_key(&request.connection_id)
        {
            return sqlite_execution::open_session(self, owner, request).await;
        }
        if self
            .0
            .postgres
            .connections
            .read()
            .contains_key(&request.connection_id)
        {
            return postgres_execution::open_session(self, owner, request).await;
        }
        let parent = self.connected(owner, &request.connection_id)?;
        let read = self.0.read_slots.try_acquire().map_err(|_| busy())?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        drop(read);
        let session = {
            let schema_changes = self.0.queries.schema_changes.lock();
            if request.database.as_ref().is_some_and(|database| {
                schema_changes.contains(&(request.connection_id.clone(), database.clone()))
            }) {
                return Err(AppErrorDto::new(
                    "database.busy",
                    "该数据库正在执行结构操作，请稍后重试",
                )
                .retryable());
            }
            let mut sessions = self.0.queries.sessions.write();
            self.accepting()?;
            if parent.cancellation.is_cancelled() {
                return Err(stale());
            }
            if let Some(existing) = sessions
                .values()
                .find(|session| session.owner == owner && session.view.tab_id == request.tab_id)
            {
                if existing.view.connection_id != request.connection_id
                    || existing.view.database != request.database
                    || existing.cancellation.is_cancelled()
                {
                    return Err(stale());
                }
                existing.clone()
            } else {
                if sessions.len() >= MAX_QUERY_SESSIONS {
                    return Err(limit("查询 Tab 已达到全应用 8 个上限"));
                }
                let physical = self
                    .0
                    .physical_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| limit("数据库物理连接已达到 16 个上限"))?;
                let operation = self
                    .0
                    .operation_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| busy())?;
                let (sender, receiver) = mpsc::channel(1);
                let session = Arc::new(Session {
                    view: DatabaseSessionView {
                        id: uuid::Uuid::new_v4().to_string(),
                        connection_id: request.connection_id,
                        tab_id: request.tab_id,
                        database: request.database,
                    },
                    owner: owner.into(),
                    cancellation: parent.cancellation.child_token(),
                    finished: CancellationToken::new(),
                    ready: CancellationToken::new(),
                    result: RwLock::new(None),
                    active: Mutex::new(None),
                    last_operation: Mutex::new(None),
                    transaction: RwLock::new(DatabaseTransactionStatus {
                        mode: DatabaseTransactionMode::AutoCommit,
                        state: DatabaseTransactionState::Connecting,
                    }),
                    sender,
                });
                sessions.insert(session.view.id.clone(), session.clone());
                let worker = session.clone();
                let inner = self.0.clone();
                self.0.tracker.spawn(async move {
                    session_worker(inner, worker, config, receiver, physical, operation).await;
                });
                session
            }
        };
        // Return the registered identity immediately: the caller can close a
        // connecting session. The bounded worker delivers startup failures to
        // its queued query and closes before its task barrier completes.
        Ok(session.view.clone())
    }

    fn session(&self, owner: &str, id: &str) -> AppResult<Arc<Session>> {
        validate_id(id)?;
        let session = self
            .0
            .queries
            .sessions
            .read()
            .get(id)
            .cloned()
            .ok_or_else(stale)?;
        if session.owner != owner {
            return Err(owner_error());
        }
        if session.cancellation.is_cancelled() {
            return Err(stale());
        }
        Ok(session)
    }

    pub fn start_query(
        &self,
        owner: &str,
        request: StartDatabaseQueryRequest,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        self.accepting()?;
        validate_id(&request.operation_id)?;
        if request.sql.trim().is_empty()
            || request.sql.len() > 1024 * 1024
            || request.sql.contains('\0')
        {
            return Err(invalid("sql", "SQL 应为 1 字节至 1 MiB，且不能包含空字符"));
        }
        if !(1..=300).contains(&request.timeout_seconds) {
            return Err(invalid("timeoutSeconds", "执行超时应为 1—300 秒"));
        }
        if self
            .0
            .postgres
            .sessions
            .read()
            .contains_key(&request.session_id)
        {
            return postgres_execution::start_query(self, owner, request, sink);
        }
        if self
            .0
            .queries
            .sqlite_sessions
            .read()
            .contains_key(&request.session_id)
        {
            return sqlite_execution::start_query(self, owner, request, sink);
        }
        self.enqueue(owner, request, None, None, sink)
    }

    pub fn session_status(&self, owner: &str, id: &str) -> AppResult<DatabaseTransactionStatus> {
        if self.0.postgres.sessions.read().contains_key(id) {
            return postgres_execution::session_status(self, owner, id);
        }
        if self.0.queries.sqlite_sessions.read().contains_key(id) {
            return sqlite_execution::session_status(self, owner, id);
        }
        Ok(*self.session(owner, id)?.transaction.read())
    }

    pub fn control_transaction(
        &self,
        owner: &str,
        request: ControlDatabaseTransactionRequest,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        self.accepting()?;
        validate_id(&request.operation_id)?;
        if self
            .0
            .postgres
            .sessions
            .read()
            .contains_key(&request.session_id)
        {
            return postgres_execution::control_transaction(self, owner, request, sink);
        }
        if self
            .0
            .queries
            .sqlite_sessions
            .read()
            .contains_key(&request.session_id)
        {
            return sqlite_execution::control_transaction(self, owner, request, sink);
        }
        self.enqueue(
            owner,
            StartDatabaseQueryRequest {
                session_id: request.session_id,
                operation_id: request.operation_id,
                sql: String::new(),
                timeout_seconds: 5,
                allow_implicit_commit: false,
            },
            Some(request.action),
            None,
            sink,
        )
    }

    pub fn browse_table(
        &self,
        owner: &str,
        request: BrowseDatabaseTableRequest,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        if self
            .0
            .postgres
            .sessions
            .read()
            .contains_key(&request.session_id)
        {
            return postgres_execution::browse_table(self, owner, request, sink);
        }
        if self
            .0
            .queries
            .sqlite_sessions
            .read()
            .contains_key(&request.session_id)
        {
            return sqlite_execution::browse_table(self, owner, request, sink);
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 表请求不能指定 Schema"));
        }
        super::table_edit::validate_source(&request.database, &request.table)?;
        if request
            .page_size
            .is_some_and(|size| !(1..=200).contains(&size))
        {
            return Err(invalid("pageSize", "每页行数必须在 1 到 200 之间"));
        }
        self.enqueue_table(
            owner,
            request.session_id.clone(),
            request.operation_id.clone(),
            TableWork::Browse(request),
            sink,
        )
    }
    pub fn save_table(
        &self,
        owner: &str,
        request: SaveDatabaseTableRequest,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        if self
            .0
            .postgres
            .sessions
            .read()
            .contains_key(&request.session_id)
        {
            return postgres_execution::save_table(self, owner, request, sink);
        }
        if self
            .0
            .queries
            .sqlite_sessions
            .read()
            .contains_key(&request.session_id)
        {
            return sqlite_execution::save_table(self, owner, request, sink);
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 表请求不能指定 Schema"));
        }
        super::table_edit::validate_source(&request.database, &request.table)?;
        if request.changes.is_empty() || request.changes.len() > MAX_TABLE_CHANGES {
            return Err(invalid("changes", "每次保存应为 1—100 行变更"));
        }
        self.enqueue_table(
            owner,
            request.session_id.clone(),
            request.operation_id.clone(),
            TableWork::Save(request),
            sink,
        )
    }
    pub fn preview_cell(
        &self,
        owner: &str,
        request: PreviewDatabaseCellRequest,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        if self
            .0
            .postgres
            .sessions
            .read()
            .contains_key(&request.session_id)
        {
            return postgres_execution::preview_cell(self, owner, request, sink);
        }
        if self
            .0
            .queries
            .sqlite_sessions
            .read()
            .contains_key(&request.session_id)
        {
            return sqlite_execution::preview_cell(self, owner, request, sink);
        }
        if request.schema.is_some() {
            return Err(invalid("schema", "MySQL 单元格请求不能指定 Schema"));
        }
        super::table_edit::validate_source(&request.database, &request.table)?;
        validate_database_name(&request.column)?;
        if request.original_key.len() > 16 {
            return Err(invalid("originalKey", "定位键超过预算"));
        }
        self.enqueue_table(
            owner,
            request.session_id.clone(),
            request.operation_id.clone(),
            TableWork::Preview(request),
            sink,
        )
    }
    fn enqueue_table(
        &self,
        owner: &str,
        session_id: String,
        operation_id: String,
        table: TableWork,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        self.accepting()?;
        validate_id(&operation_id)?;
        self.enqueue(
            owner,
            StartDatabaseQueryRequest {
                session_id,
                operation_id,
                sql: String::new(),
                timeout_seconds: 30,
                allow_implicit_commit: false,
            },
            None,
            Some(Arc::new(table)),
            sink,
        )
    }

    fn enqueue(
        &self,
        owner: &str,
        request: StartDatabaseQueryRequest,
        transaction: Option<DatabaseTransactionAction>,
        table: Option<Arc<TableWork>>,
        sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        let session = self.session(owner, &request.session_id)?;
        let mut active = session.active.lock();
        if let Some(task) = &*active {
            return if task.operation_id == request.operation_id {
                Ok(task.id.clone())
            } else {
                Err(busy())
            };
        }
        if let Some((operation, task)) = &*session.last_operation.lock()
            && operation == &request.operation_id
        {
            return Ok(task.clone());
        }
        let slot = self
            .0
            .queries
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let registration = self.0.tasks.register(
            format!("database:{}:{}", owner, session.view.id),
            "database_query",
        );
        let task = Arc::new(QueryTask {
            id: registration.id.clone(),
            owner: owner.into(),
            session_id: request.session_id.clone(),
            operation_id: request.operation_id.clone(),
            session_cancellation: session.cancellation.clone(),
            execution_ended: AtomicBool::new(false),
            cancellation: registration.cancellation,
            finished: CancellationToken::new(),
            pending: Mutex::new(VecDeque::with_capacity(2)),
            acknowledged: Notify::new(),
            blocking: tokio::sync::Mutex::new(None),
        });
        *session.last_operation.lock() = Some((request.operation_id.clone(), task.id.clone()));
        *active = Some(task.clone());
        self.0
            .queries
            .tasks
            .write()
            .insert(task.id.clone(), task.clone());
        if session
            .sender
            .try_send(QueryWork {
                task: task.clone(),
                request,
                transaction,
                table,
                sink: Arc::new(sink),
                _slot: slot,
            })
            .is_err()
        {
            *active = None;
            *session.last_operation.lock() = None;
            self.0.queries.tasks.write().remove(&task.id);
            self.0.tasks.remove(&task.id);
            task.finished.cancel();
            return Err(stale());
        }
        Ok(task.id.clone())
    }

    pub fn ack_query(&self, owner: &str, task_id: &str, sequence: u32) -> AppResult<()> {
        validate_id(task_id)?;
        let Some(task) = self.0.queries.tasks.read().get(task_id).cloned() else {
            return Ok(());
        };
        if task.owner != owner {
            return Err(owner_error());
        }
        let mut pending = task.pending.lock();
        if pending
            .back()
            .is_some_and(|frame| sequence > frame.sequence)
        {
            return Err(invalid("sequence", "结果确认序号超出已发送范围"));
        }
        while pending
            .front()
            .is_some_and(|frame| frame.sequence <= sequence)
        {
            pending.pop_front();
        }
        task.acknowledged.notify_waiters();
        Ok(())
    }

    pub async fn cancel_query(&self, owner: &str, task_id: &str) -> AppResult<()> {
        validate_id(task_id)?;
        let candidate = self.0.queries.tasks.read().get(task_id).cloned();
        if let Some(task) = &candidate
            && self
                .0
                .postgres
                .sessions
                .read()
                .contains_key(&task.session_id)
        {
            return postgres_execution::cancel_query(self, owner, task_id).await;
        }
        if let Some(task) = &candidate
            && self
                .0
                .queries
                .sqlite_sessions
                .read()
                .contains_key(&task.session_id)
        {
            return sqlite_execution::cancel_query(self, owner, task_id).await;
        }
        let task = self.0.queries.tasks.read().get(task_id).cloned();
        if let Some(task) = task {
            if task.owner != owner {
                return Err(owner_error());
            }
            if !task.finished.is_cancelled() && !task.execution_ended.load(Ordering::Acquire) {
                task.cancellation.cancel();
                task.session_cancellation.cancel();
            }
            tokio::time::timeout(Duration::from_secs(2), task.finished.cancelled())
                .await
                .map_err(|_| timeout("查询仍在释放，尚未停止完成"))?;
        }
        let failed = self.0.queries.failed_stops.lock();
        if let Some(stop) = failed.iter().find(|stop| stop.id == task_id) {
            if stop.owner != owner {
                return Err(owner_error());
            }
            return Err(stop.error.clone());
        }
        Ok(())
    }

    pub async fn close_session(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
        if self.0.postgres.sessions.read().contains_key(id) {
            return postgres_execution::close_session(self, owner, id).await;
        }
        if self.0.queries.sqlite_sessions.read().contains_key(id) {
            return sqlite_execution::close_session(self, owner, id).await;
        }
        let session = self.0.queries.sessions.read().get(id).cloned();
        if let Some(session) = session {
            if session.owner != owner {
                return Err(owner_error());
            }
            session.cancellation.cancel();
            tokio::time::timeout(Duration::from_secs(2), session.finished.cancelled())
                .await
                .map_err(|_| timeout("会话仍在释放，尚未关闭完成"))?;
        }
        if let Some(stop) = self
            .0
            .queries
            .failed_stops
            .lock()
            .iter()
            .find(|stop| stop.session_id == id)
        {
            if stop.owner != owner {
                return Err(owner_error());
            }
            return Err(stop.error.clone());
        }
        Ok(())
    }
}

pub(super) async fn wait_connection_sessions(inner: &Inner, id: &str) {
    let sessions: Vec<_> = inner
        .queries
        .sessions
        .read()
        .values()
        .filter(|session| session.view.connection_id == id)
        .cloned()
        .collect();
    for session in &sessions {
        session.cancellation.cancel();
    }
    for session in sessions {
        session.finished.cancelled().await;
    }
    postgres_execution::wait_connection_sessions(inner, id).await;
    sqlite_execution::wait_connection_sessions(inner, id).await;
}

async fn stop_owned(
    inner: &Inner,
    session: &Session,
    identity: &ServerIdentity,
    task_id: &str,
) -> AppResult<()> {
    let result = termination::terminate_remote(inner, session, identity).await;
    if let Err(error) = &result {
        let mut failed = inner.queries.failed_stops.lock();
        if failed.len() == 8 {
            failed.pop_front();
        }
        failed.push_back(FailedStop {
            id: task_id.into(),
            session_id: session.view.id.clone(),
            owner: session.owner.clone(),
            error: error.clone(),
        });
        inner
            .errors
            .write()
            .insert(session.view.connection_id.clone(), error.code.clone());
        if let Some(parent) = inner.connections.read().get(&session.view.connection_id) {
            parent.cancellation.cancel();
        }
    }
    result
}

async fn establish(
    inner: &Inner,
    session: &Session,
    config: &DatabaseConnectionConfig,
) -> AppResult<OwnedConnection> {
    // Drain DPAPI even after cancellation. Its bounded blocking job cannot be
    // aborted by dropping the future; session release must wait for it.
    let password = inner
        .repository
        .password(
            Some(&session.view.connection_id),
            &DatabasePasswordChange::Keep,
        )
        .await?;
    if session.cancellation.is_cancelled() {
        return Err(cancelled());
    }
    let mut options = MySqlConnectOptions::new()
        .host(&config.host)
        .port(config.port)
        .username(&config.username)
        .ssl_mode(MySqlSslMode::Disabled)
        .statement_cache_capacity(0)
        .pipes_as_concat(false)
        .no_engine_substitution(false)
        .disable_statement_logging();
    if let Some(database) = &session.view.database {
        options = options.database(database);
    }
    if !password.is_empty() {
        options = options.password(password.as_str());
    }
    let connect = async {
        let mut mysql = options.connect().await.map_err(query_error)?;
        let lock_name = zeroize::Zeroizing::new(format!("toolbox-db:{}", uuid::Uuid::new_v4()));
        let identity = sqlx::query("SELECT CAST(CONNECTION_ID() AS UNSIGNED) AS thread_id, @@server_uuid AS server_uuid, GET_LOCK(?, 0) AS lifecycle_lock")
            .bind(lock_name.as_str()).fetch_one(&mut mysql).await.map_err(query_error)?;
        let locked: Option<i64> = identity.try_get("lifecycle_lock").map_err(query_error)?;
        if locked != Some(1) {
            return Err(busy());
        }
        let thread_id: u64 = identity.try_get("thread_id").map_err(query_error)?;
        let server_uuid: String = identity.try_get("server_uuid").map_err(query_error)?;
        let thread_id = u32::try_from(thread_id)
            .ok()
            .filter(|id| *id != 0)
            .ok_or_else(|| AppErrorDto::new("database.connection_failed", "服务器会话标识无效"))?;
        let server_uuid = uuid::Uuid::parse_str(&server_uuid)
            .map_err(|_| AppErrorDto::new("database.connection_failed", "服务器身份无效"))?;
        mysql
            .execute("SET SESSION autocommit=1")
            .await
            .map_err(query_error)?;
        *session.transaction.write() = DatabaseTransactionStatus {
            mode: DatabaseTransactionMode::AutoCommit,
            state: DatabaseTransactionState::Idle,
        };
        Ok(OwnedConnection {
            mysql,
            identity: ServerIdentity {
                thread_id,
                server_uuid,
                lock_name,
            },
        })
    };
    tokio::select! { biased;
        _ = session.cancellation.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(Duration::from_secs(u64::from(config.connect_timeout_seconds)), connect) => result.map_err(|_| timeout("查询会话连接超时"))?,
    }
}

async fn session_worker(
    inner: Arc<Inner>,
    session: Arc<Session>,
    config: DatabaseConnectionConfig,
    mut receiver: mpsc::Receiver<QueryWork>,
    physical: OwnedSemaphorePermit,
    operation: OwnedSemaphorePermit,
) {
    let registration = inner.tasks.register(
        format!("database_session:{}", session.view.id),
        "database_session",
    );
    inner.tasks.set_state(&registration.id, TaskState::Running);
    let result = establish(&inner, &session, &config).await;
    drop(operation);
    *session.result.write() = Some(result.as_ref().map(|_| ()).map_err(Clone::clone));
    session.ready.cancel();
    let mut connection = result.ok();
    while connection.is_some() && !session.cancellation.is_cancelled() {
        let work = tokio::select! { biased;
            _ = session.cancellation.cancelled() => None,
            _ = registration.cancellation.cancelled() => None,
            _ = tokio::time::sleep(Duration::from_secs(300)) => None,
            work = receiver.recv() => work,
        };
        let Some(work) = work else {
            break;
        };
        let Some(mut owned) = connection.take() else {
            break;
        };
        let started = Instant::now();
        inner.tasks.set_state(&work.task.id, TaskState::Running);
        let mut stream = QueryStream {
            inner: &inner,
            work: &work,
            sequence: 0,
            result_set: 0,
            bytes: 0,
            rows: 0,
            delivered_rows: 0,
            reusable: true,
            statements_completed: 0,
            implicit_commit: false,
            table_save: None,
            commit_sent: false,
            deadline: tokio::time::Instant::now()
                + Duration::from_secs(u64::from(work.request.timeout_seconds)),
        };
        let execute = async {
            // Parser input and recursion are bounded. Keep the join owned and
            // drain it before releasing the session, including cancellation.
            if work.transaction.is_some() || work.table.is_some() {
                return stream.execute(&mut owned.mysql, None).await;
            }
            let slot = inner
                .repository
                .blocking_slots()
                .try_acquire_owned()
                .map_err(|_| busy())?;
            let sql = work.request.sql.clone();
            let allow_implicit_commit = work.request.allow_implicit_commit;
            let plans = tokio::task::spawn_blocking(move || {
                let _slot = slot;
                query_plan::plan_query(&sql, allow_implicit_commit)
            })
            .await
            .map_err(|_| AppErrorDto::new("database.invalid_input", "SQL 解析失败"))??;
            stream.execute(&mut owned.mysql, Some(plans)).await
        };
        // Parsing is joined before network cancellation; no detached blocking
        // jobs. A bounded parser can delay cancellation, which returns timeout
        // rather than falsely reporting released resources.
        let mut result = execute.await;
        // A cancelled network/select future cannot abort spawn_blocking. Its
        // handle remains on this task until the session worker drains it.
        if let Err(error) = drain_blocking(&work.task).await
            && result.is_ok()
        {
            result = Err(error);
        }
        if result.is_err() && stream.commit_sent && stream.table_save.is_none() {
            result = Err(AppErrorDto::new(
                "database.execution_unknown",
                "保存提交响应未确认，无法确定是否已保存；请刷新核对，勿直接重放变更",
            ));
        }
        work.task.execution_ended.store(true, Ordering::Release);
        let closed = !stream.reusable
            || result.as_ref().err().is_some_and(|error| {
                matches!(
                    error.code.as_str(),
                    "database.consumer_disconnected" | "database.timeout"
                )
            })
            || session.cancellation.is_cancelled()
            || work.task.cancellation.is_cancelled();
        if closed {
            if let Err(error) = stop_owned(&inner, &session, &owned.identity, &work.task.id).await {
                result = Err(error);
            }
            session.transaction.write().state = if result
                .as_ref()
                .err()
                .is_some_and(|error| error.code == "database.cancel_unconfirmed")
            {
                DatabaseTransactionState::Unknown
            } else {
                DatabaseTransactionState::Closed
            };
            drop(owned);
            session.cancellation.cancel();
        } else {
            owned.mysql.shrink_buffers();
            connection = Some(owned);
        }
        // Network connection and query permit are released BEFORE finished.
        let outcome = match &result {
            Ok(()) => DatabaseQueryOutcome::Completed,
            Err(error) if error.code == "database.cancelled" => DatabaseQueryOutcome::Cancelled,
            Err(error) if error.code == "database.result_too_large" => {
                DatabaseQueryOutcome::Truncated
            }
            Err(_) => DatabaseQueryOutcome::Failed,
        };
        work.task.pending.lock().clear();
        (work.sink)(DatabaseQueryFrame {
            task_id: work.task.id.clone(),
            sequence: stream.sequence + 1,
            result_set_index: stream.result_set,
            payload: DatabaseQueryPayload::Terminal {
                outcome,
                rows: stream.delivered_rows as u32,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                truncated: outcome == DatabaseQueryOutcome::Truncated,
                error: result.err(),
                session_closed: closed,
                transaction: *session.transaction.read(),
                statements_completed: stream.statements_completed,
                implicit_commit: stream.implicit_commit,
                table_save: stream.table_save.clone(),
            },
        });
        let task = work.task.clone();
        inner.tasks.set_state(
            &task.id,
            match outcome {
                DatabaseQueryOutcome::Completed => TaskState::Completed,
                DatabaseQueryOutcome::Cancelled => TaskState::Cancelled,
                _ => TaskState::Failed,
            },
        );
        *session.active.lock() = None;
        drop(work);
        if !closed {
            inner.tasks.remove(&task.id);
            inner.queries.tasks.write().remove(&task.id);
            task.finished.cancel();
        } else {
            drop(connection.take());
            // Absence from lookup maps must never mean "released" while a
            // physical/query permit is still owned by this worker.
            drop(physical);
            inner.tasks.remove(&task.id);
            inner.tasks.remove(&registration.id);
            inner.queries.sessions.write().remove(&session.view.id);
            inner.queries.tasks.write().remove(&task.id);
            session.finished.cancel();
            task.finished.cancel();
            return;
        }
    }
    session.cancellation.cancel();
    if let Some(owned) = connection.take() {
        let stopped = stop_owned(&inner, &session, &owned.identity, &session.view.id).await;
        session.transaction.write().state = if stopped.is_ok() {
            DatabaseTransactionState::Closed
        } else {
            DatabaseTransactionState::Unknown
        };
        drop(owned);
    }
    // A task can be queued concurrently with cancellation. Terminate it too.
    let startup_error = session
        .result
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().err())
        .cloned()
        .unwrap_or_else(cancelled);
    let startup_cancelled = startup_error.code == "database.cancelled";
    let mut queued_tasks = Vec::with_capacity(1);
    while let Ok(work) = receiver.try_recv() {
        let task = work.task.clone();
        (work.sink)(DatabaseQueryFrame {
            task_id: task.id.clone(),
            sequence: 1,
            result_set_index: 0,
            payload: DatabaseQueryPayload::Terminal {
                outcome: if startup_cancelled {
                    DatabaseQueryOutcome::Cancelled
                } else {
                    DatabaseQueryOutcome::Failed
                },
                rows: 0,
                elapsed_ms: 0,
                truncated: false,
                error: Some(startup_error.clone()),
                session_closed: true,
                transaction: DatabaseTransactionStatus {
                    mode: session.transaction.read().mode,
                    state: DatabaseTransactionState::Closed,
                },
                statements_completed: 0,
                implicit_commit: false,
                table_save: None,
            },
        });
        drop(work);
        queued_tasks.push(task);
    }
    drop(physical);
    inner.tasks.remove(&registration.id);
    for task in &queued_tasks {
        inner.tasks.set_state(
            &task.id,
            if startup_cancelled {
                TaskState::Cancelled
            } else {
                TaskState::Failed
            },
        );
        inner.tasks.remove(&task.id);
    }
    inner.queries.sessions.write().remove(&session.view.id);
    for task in queued_tasks {
        inner.queries.tasks.write().remove(&task.id);
        task.finished.cancel();
    }
    session.finished.cancel();
}

struct QueryStream<'a> {
    inner: &'a Inner,
    work: &'a QueryWork,
    sequence: u32,
    result_set: u32,
    bytes: usize,
    rows: usize,
    delivered_rows: usize,
    reusable: bool,
    statements_completed: u32,
    implicit_commit: bool,
    table_save: Option<DatabaseTableSaveResult>,
    commit_sent: bool,
    deadline: tokio::time::Instant,
}
impl QueryStream<'_> {
    async fn window(&self, empty: bool) -> AppResult<()> {
        loop {
            let notified = self.work.task.acknowledged.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let deadline = {
                let pending = self.work.task.pending.lock();
                if pending.len() < if empty { 1 } else { 2 } {
                    return Ok(());
                }
                pending
                    .front()
                    .map(|frame| frame.sent + Duration::from_secs(5))
                    .ok_or_else(consumer)?
            };
            tokio::select! { biased;
                _ = self.work.task.cancellation.cancelled() => return Err(cancelled()),
                _ = tokio::time::sleep_until(deadline.into()) => return Err(consumer()),
                _ = notified => {},
            }
        }
    }
    async fn send(&mut self, payload: DatabaseQueryPayload) -> AppResult<()> {
        self.window(false).await?;
        let next_sequence = self.sequence + 1;
        let delivered = match &payload {
            DatabaseQueryPayload::Rows { rows } => rows.len(),
            _ => 0,
        };
        let frame = DatabaseQueryFrame {
            task_id: self.work.task.id.clone(),
            sequence: next_sequence,
            result_set_index: self.result_set,
            payload,
        };
        let size = serde_json::to_vec(&frame)
            .map_err(|_| limit("无法编码查询结果"))?
            .len();
        if size > MAX_FRAME_BYTES || self.bytes + size > MAX_RESULT_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "查询结果超过批次或累计字节预算，会话已关闭",
            ));
        }
        let slot = self
            .inner
            .queries
            .frames
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        self.sequence = next_sequence;
        self.work.task.pending.lock().push_back(Pending {
            sequence: next_sequence,
            sent: Instant::now(),
            _slot: slot,
        });
        self.work.task.acknowledged.notify_waiters();
        self.bytes += size;
        if !(self.work.sink)(frame) {
            return Err(consumer());
        }
        self.delivered_rows += delivered;
        Ok(())
    }
    async fn execute(
        &mut self,
        connection: &mut MySqlConnection,
        plans: Option<query_plan::QueryPlan>,
    ) -> AppResult<()> {
        let parent = self
            .inner
            .queries
            .sessions
            .read()
            .get(&self.work.request.session_id)
            .map(|session| session.cancellation.clone())
            .ok_or_else(stale)?;
        let task_cancel = self.work.task.cancellation.clone();
        let deadline = self.deadline;
        let consumer_task = self.work.task.clone();
        let network = async {
            self.send(DatabaseQueryPayload::Started).await?;
            let session = self
                .inner
                .queries
                .sessions
                .read()
                .get(&self.work.request.session_id)
                .cloned()
                .ok_or_else(stale)?;
            if let Some(action) = self.work.transaction {
                let sql = super::transaction::command(action, *session.transaction.read())?;
                self.reusable = false;
                connection.execute(sql).await.map_err(query_error)?;
                let mut status = session.transaction.write();
                match action {
                    DatabaseTransactionAction::SetAutoCommit => {
                        status.mode = DatabaseTransactionMode::AutoCommit
                    }
                    DatabaseTransactionAction::SetManual => {
                        status.mode = DatabaseTransactionMode::Manual
                    }
                    _ => {}
                }
                status.state = if connection.in_transaction() {
                    DatabaseTransactionState::Active
                } else {
                    DatabaseTransactionState::Idle
                };
                self.statements_completed = 1;
            }
            if let Some(table) = self.work.table.clone() {
                self.execute_table(connection, &session, table).await?;
            }
            let plans = plans.unwrap_or(query_plan::QueryPlan {
                text_protocol: Vec::new(),
                statements: Vec::new(),
                implicit_commit: false,
            });
            self.implicit_commit = plans.implicit_commit;
            for (index, sql) in plans.statements.into_iter().enumerate() {
                self.result_set = index as u32;
                self.planned_statement(
                    connection,
                    &session,
                    sql,
                    plans.text_protocol.get(index).copied().unwrap_or(false),
                )
                .await?;
            }
            self.window(true).await?;
            self.reusable = true;
            Ok(())
        };
        tokio::select! { biased;
            _ = parent.cancelled() => Err(cancelled()),
            _ = task_cancel.cancelled() => Err(cancelled()),
            error = watch_consumer(consumer_task) => Err(error),
            result = tokio::time::timeout_at(deadline, network) => result.map_err(|_| timeout("查询执行超时，会话已关闭"))?,
        }
    }
}

// The consumer deadline must run while a server row is pending too; only
// checking it on the next send lets a slow query retain unacknowledged frames.
async fn watch_consumer(task: Arc<QueryTask>) -> AppErrorDto {
    loop {
        let notified = task.acknowledged.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let deadline = task
            .pending
            .lock()
            .front()
            .map(|frame| frame.sent + Duration::from_secs(5));
        if let Some(deadline) = deadline {
            tokio::select! {
                _ = &mut notified => {},
                _ = tokio::time::sleep_until(deadline.into()) => {
                    if task.pending.lock().front().is_some_and(|frame| frame.sent + Duration::from_secs(5) <= Instant::now()) { return consumer(); }
                },
            }
        } else {
            notified.await;
        }
    }
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
