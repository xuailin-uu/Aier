use super::super::{
    domain::*,
    query::{
        Pending, QueryTask, QueryWork, Sink, TableWork, busy, cancelled, consumer, limit,
        owner_error, stale,
    },
    service::{Inner, ManagedDatabaseService},
    sqlite::{SqliteConnection as ManagedSqliteConnection, driver_error},
};
use crate::{
    error::{AppErrorDto, AppResult},
    tasks::TaskState,
};
use base64::Engine;
use futures::TryStreamExt;
use parking_lot::{Mutex, RwLock};
use sha2::{Digest, Sha256};
use sqlx::{
    Arguments, Column, ConnectOptions, Connection as _, Either, Executor, Row, SqlSafeStr,
    Statement, TypeInfo, ValueRef,
    sqlite::{SqliteConnectOptions, SqliteConnection as SqlxSqliteConnection},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio_util::sync::CancellationToken;

pub(super) struct SqliteSession {
    pub(super) view: DatabaseSessionView,
    owner: String,
    parent: Arc<ManagedSqliteConnection>,
    cancellation: CancellationToken,
    finished: CancellationToken,
    ready: CancellationToken,
    result: RwLock<Option<AppResult<()>>>,
    active: Mutex<Option<Arc<QueryTask>>>,
    last_operation: Mutex<Option<(String, String)>>,
    transaction: RwLock<DatabaseTransactionStatus>,
    sender: mpsc::Sender<QueryWork>,
}

pub(super) async fn open_session(
    service: &ManagedDatabaseService,
    owner: &str,
    request: OpenDatabaseSessionRequest,
) -> AppResult<DatabaseSessionView> {
    service.accepting()?;
    validate_id(&request.tab_id)?;
    let parent = service.connected_sqlite(owner, &request.connection_id)?;
    let database = match request.database.as_deref() {
        None => parent.file_name.clone(),
        Some(database) if database == parent.file_name => database.to_owned(),
        Some(_) => return Err(invalid("database", "SQLite 查询会话必须使用当前文件")),
    };
    let mut sessions = service.0.queries.sqlite_sessions.write();
    service.accepting()?;
    if parent.cancellation.is_cancelled() {
        return Err(stale());
    }
    if let Some(existing) = sessions
        .values()
        .find(|session| session.owner == owner && session.view.tab_id == request.tab_id)
    {
        if existing.view.connection_id != request.connection_id
            || existing.view.database.as_deref() != Some(&database)
            || existing.cancellation.is_cancelled()
        {
            return Err(stale());
        }
        return Ok(existing.view.clone());
    }
    let mysql_count = service.0.queries.sessions.read().len();
    let postgres_count = service.0.postgres.sessions.read().len();
    if sessions.len() + mysql_count + postgres_count >= MAX_QUERY_SESSIONS {
        return Err(limit("查询 Tab 已达到全应用 8 个上限"));
    }
    let physical = service
        .0
        .physical_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| limit("数据库物理连接已达到 16 个上限"))?;
    let operation = service
        .0
        .operation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let (sender, receiver) = mpsc::channel(1);
    let session = Arc::new(SqliteSession {
        view: DatabaseSessionView {
            id: uuid::Uuid::new_v4().to_string(),
            connection_id: request.connection_id,
            tab_id: request.tab_id,
            database: Some(database),
        },
        owner: owner.to_owned(),
        cancellation: parent.cancellation.child_token(),
        parent,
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
    drop(sessions);
    let inner = service.0.clone();
    let worker = session.clone();
    let tracker = inner.tracker.clone();
    tracker.spawn(async move {
        session_worker(inner, worker, receiver, physical, operation).await;
    });
    Ok(session.view.clone())
}

pub(super) fn session_status(
    service: &ManagedDatabaseService,
    owner: &str,
    id: &str,
) -> AppResult<DatabaseTransactionStatus> {
    let session = service
        .0
        .queries
        .sqlite_sessions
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
    Ok(*session.transaction.read())
}

pub(super) fn start_query(
    service: &ManagedDatabaseService,
    owner: &str,
    request: StartDatabaseQueryRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    enqueue(service, owner, request, None, None, Arc::new(sink))
}

pub(super) fn control_transaction(
    service: &ManagedDatabaseService,
    owner: &str,
    request: ControlDatabaseTransactionRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    enqueue(
        service,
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
        Arc::new(sink),
    )
}

pub(super) fn browse_table(
    service: &ManagedDatabaseService,
    owner: &str,
    request: BrowseDatabaseTableRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    validate_id(&request.operation_id)?;
    validate_database_name(&request.table)?;
    if request.schema.is_some() {
        return Err(invalid("schema", "SQLite 表请求不能指定 Schema"));
    }
    if request
        .page_size
        .is_some_and(|size| !(1..=200).contains(&size))
    {
        return Err(invalid("pageSize", "每页行数必须在 1 到 200 之间"));
    }
    enqueue_table(service, owner, TableWork::Browse(request), Arc::new(sink))
}

pub(super) fn save_table(
    service: &ManagedDatabaseService,
    owner: &str,
    request: SaveDatabaseTableRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    super::super::postgres_table::validate_save_request_sqlite(&request)?;
    enqueue_table(service, owner, TableWork::Save(request), Arc::new(sink))
}

pub(super) fn preview_cell(
    service: &ManagedDatabaseService,
    owner: &str,
    request: PreviewDatabaseCellRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    super::super::postgres_table::validate_preview_request_sqlite(&request)?;
    enqueue_table(service, owner, TableWork::Preview(request), Arc::new(sink))
}

fn enqueue_table(
    service: &ManagedDatabaseService,
    owner: &str,
    work: TableWork,
    sink: Sink,
) -> AppResult<String> {
    let (session_id, operation_id) = match &work {
        TableWork::Browse(request) => (request.session_id.clone(), request.operation_id.clone()),
        TableWork::Save(request) => (request.session_id.clone(), request.operation_id.clone()),
        TableWork::Preview(request) => (request.session_id.clone(), request.operation_id.clone()),
    };
    validate_id(&operation_id)?;
    enqueue(
        service,
        owner,
        StartDatabaseQueryRequest {
            session_id,
            operation_id,
            sql: String::new(),
            timeout_seconds: 30,
            allow_implicit_commit: false,
        },
        None,
        Some(Arc::new(work)),
        sink,
    )
}

fn enqueue(
    service: &ManagedDatabaseService,
    owner: &str,
    request: StartDatabaseQueryRequest,
    transaction: Option<DatabaseTransactionAction>,
    table: Option<Arc<TableWork>>,
    sink: Sink,
) -> AppResult<String> {
    let session = service
        .0
        .queries
        .sqlite_sessions
        .read()
        .get(&request.session_id)
        .cloned()
        .ok_or_else(stale)?;
    if session.owner != owner {
        return Err(owner_error());
    }
    if session.cancellation.is_cancelled() {
        return Err(stale());
    }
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
    let slot = service
        .0
        .queries
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let registration = service.0.tasks.register(
        format!("database:{}:{}", owner, session.view.id),
        "database_query",
    );
    let task = Arc::new(QueryTask {
        id: registration.id.clone(),
        owner: owner.to_owned(),
        session_id: request.session_id.clone(),
        operation_id: request.operation_id.clone(),
        session_cancellation: session.cancellation.clone(),
        execution_ended: AtomicBool::new(false),
        cancellation: registration.cancellation,
        finished: CancellationToken::new(),
        pending: Mutex::new(VecDeque::with_capacity(2)),
        acknowledged: tokio::sync::Notify::new(),
        blocking: tokio::sync::Mutex::new(None),
    });
    *session.last_operation.lock() = Some((request.operation_id.clone(), task.id.clone()));
    *active = Some(task.clone());
    service
        .0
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
            sink,
            _slot: slot,
        })
        .is_err()
    {
        *active = None;
        *session.last_operation.lock() = None;
        service.0.queries.tasks.write().remove(&task.id);
        service.0.tasks.remove(&task.id);
        task.finished.cancel();
        return Err(stale());
    }
    Ok(task.id.clone())
}

pub(super) async fn cancel_query(
    service: &ManagedDatabaseService,
    owner: &str,
    task_id: &str,
) -> AppResult<()> {
    validate_id(task_id)?;
    let Some(task) = service.0.queries.tasks.read().get(task_id).cloned() else {
        return Ok(());
    };
    if task.owner != owner {
        return Err(owner_error());
    }
    if let Some(session) = service
        .0
        .queries
        .sqlite_sessions
        .read()
        .get(&task.session_id)
        .cloned()
    {
        session.cancellation.cancel();
    }
    tokio::time::timeout(Duration::from_secs(2), task.finished.cancelled())
        .await
        .map_err(|_| {
            AppErrorDto::new("database.timeout", "SQLite 查询仍在释放，尚未停止完成").retryable()
        })
}

pub(super) async fn close_session(
    service: &ManagedDatabaseService,
    owner: &str,
    id: &str,
) -> AppResult<()> {
    validate_id(id)?;
    let session = service.0.queries.sqlite_sessions.read().get(id).cloned();
    if let Some(session) = session {
        if session.owner != owner {
            return Err(owner_error());
        }
        session.cancellation.cancel();
        tokio::time::timeout(Duration::from_secs(2), session.finished.cancelled())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "SQLite 会话仍在释放，请稍后重试").retryable()
            })?;
    }
    Ok(())
}

pub(super) async fn wait_connection_sessions(inner: &Inner, connection_id: &str) {
    let sessions: Vec<_> = inner
        .queries
        .sqlite_sessions
        .read()
        .values()
        .filter(|session| session.view.connection_id == connection_id)
        .cloned()
        .collect();
    for session in &sessions {
        session.cancellation.cancel();
    }
    for session in sessions {
        session.finished.cancelled().await;
    }
}

async fn session_worker(
    inner: Arc<Inner>,
    session: Arc<SqliteSession>,
    receiver: mpsc::Receiver<QueryWork>,
    physical: OwnedSemaphorePermit,
    operation: OwnedSemaphorePermit,
) {
    let registration = inner.tasks.register(
        format!("database_session:{}", session.view.id),
        "database_session",
    );
    inner.tasks.set_state(&registration.id, TaskState::Running);
    let result = connect_session(&session).await;
    drop(operation);
    *session.result.write() = Some(result.as_ref().map(|_| ()).map_err(Clone::clone));
    session.ready.cancel();
    let mut receiver = receiver;
    let mut connection = result.ok();
    while connection.is_some() && !session.cancellation.is_cancelled() {
        let work = tokio::select! { biased;
            _ = session.cancellation.cancelled() => None,
            _ = registration.cancellation.cancelled() => None,
            _ = tokio::time::sleep(Duration::from_secs(300)) => None,
            work = receiver.recv() => work,
        };
        let Some(work) = work else { break };
        let Some(mut owned) = connection.take() else {
            break;
        };
        inner.tasks.set_state(&work.task.id, TaskState::Running);
        let started = Instant::now();
        let mut stream = SqliteQueryStream {
            inner: &inner,
            work: &work,
            sequence: 0,
            result_set: 0,
            bytes: 0,
            rows: 0,
            delivered_rows: 0,
            statements_completed: 0,
            table_save: None,
        };
        let execution = tokio::time::timeout(
            Duration::from_secs(u64::from(work.request.timeout_seconds)),
            stream.execute(&mut owned, &session),
        )
        .await
        .map_err(|_| {
            AppErrorDto::new("database.timeout", "SQLite 查询超时，会话已关闭").retryable()
        })
        .and_then(|result| result);
        work.task.execution_ended.store(true, Ordering::Release);
        let closed = execution.as_ref().err().is_some_and(|error| {
            matches!(
                error.code.as_str(),
                "database.timeout" | "database.result_too_large" | "database.consumer_disconnected"
            )
        }) || session.cancellation.is_cancelled()
            || work.task.cancellation.is_cancelled();
        if closed {
            if session.transaction.read().state == DatabaseTransactionState::Active {
                let _ = tokio::time::timeout(
                    Duration::from_millis(500),
                    sqlx::query("ROLLBACK").execute(&mut owned),
                )
                .await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), owned.close()).await;
            session.transaction.write().state = DatabaseTransactionState::Closed;
        } else {
            let status = *session.transaction.read();
            session.transaction.write().state = if status.mode == DatabaseTransactionMode::Manual
                && status.state == DatabaseTransactionState::Active
            {
                DatabaseTransactionState::Active
            } else {
                DatabaseTransactionState::Idle
            };
            connection = Some(owned);
        }
        let outcome = match &execution {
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
                rows: stream.delivered_rows.min(u32::MAX as usize) as u32,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                truncated: outcome == DatabaseQueryOutcome::Truncated,
                error: execution.err(),
                session_closed: closed,
                transaction: *session.transaction.read(),
                statements_completed: stream.statements_completed,
                implicit_commit: false,
                table_save: stream.table_save,
            },
        });
        *session.active.lock() = None;
        inner.queries.tasks.write().remove(&work.task.id);
        inner.tasks.set_state(
            &work.task.id,
            if outcome == DatabaseQueryOutcome::Completed {
                TaskState::Completed
            } else if outcome == DatabaseQueryOutcome::Cancelled {
                TaskState::Cancelled
            } else {
                TaskState::Failed
            },
        );
        inner.tasks.remove(&work.task.id);
        work.task.finished.cancel();
        drop(work);
        if closed {
            break;
        }
    }
    session.cancellation.cancel();
    if let Some(mut owned) = connection {
        if session.transaction.read().state == DatabaseTransactionState::Active {
            let _ = tokio::time::timeout(
                Duration::from_millis(500),
                sqlx::query("ROLLBACK").execute(&mut owned),
            )
            .await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), owned.close()).await;
    }
    let startup_error = session
        .result
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().err())
        .cloned()
        .unwrap_or_else(cancelled);
    while let Ok(work) = receiver.try_recv() {
        finish_start_failure(&inner, &session, work, startup_error.clone());
    }
    session.transaction.write().state = DatabaseTransactionState::Closed;
    inner
        .queries
        .sqlite_sessions
        .write()
        .remove(&session.view.id);
    inner.tasks.remove(&registration.id);
    drop(physical);
    session.finished.cancel();
}

async fn connect_session(session: &SqliteSession) -> AppResult<SqlxSqliteConnection> {
    let options = SqliteConnectOptions::new()
        .filename(&session.parent.path)
        .create_if_missing(false)
        .read_only(session.parent.read_only)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .disable_statement_logging();
    tokio::select! { biased;
        _ = session.cancellation.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(Duration::from_secs(10), async {
            let mut connection = SqlxSqliteConnection::connect_with(&options).await.map_err(driver_error)?;
            sqlx::query_scalar::<_, i64>("PRAGMA schema_version").fetch_one(&mut connection).await.map_err(driver_error)?;
            Ok(connection)
        }) => result.map_err(|_| AppErrorDto::new("database.timeout", "SQLite 查询会话连接超时").retryable())?,
    }
}

fn finish_start_failure(
    inner: &Inner,
    session: &SqliteSession,
    work: QueryWork,
    error: AppErrorDto,
) {
    work.task.execution_ended.store(true, Ordering::Release);
    work.task.pending.lock().clear();
    (work.sink)(DatabaseQueryFrame {
        task_id: work.task.id.clone(),
        sequence: 1,
        result_set_index: 0,
        payload: DatabaseQueryPayload::Terminal {
            outcome: if error.code == "database.cancelled" {
                DatabaseQueryOutcome::Cancelled
            } else {
                DatabaseQueryOutcome::Failed
            },
            rows: 0,
            elapsed_ms: 0,
            truncated: false,
            error: Some(error),
            session_closed: true,
            transaction: *session.transaction.read(),
            statements_completed: 0,
            implicit_commit: false,
            table_save: None,
        },
    });
    *session.active.lock() = None;
    inner.queries.tasks.write().remove(&work.task.id);
    inner.tasks.set_state(&work.task.id, TaskState::Failed);
    inner.tasks.remove(&work.task.id);
    work.task.finished.cancel();
}

struct SqliteQueryStream<'a> {
    inner: &'a Inner,
    work: &'a QueryWork,
    sequence: u32,
    result_set: u32,
    bytes: usize,
    rows: usize,
    delivered_rows: usize,
    statements_completed: u32,
    table_save: Option<DatabaseTableSaveResult>,
}

impl SqliteQueryStream<'_> {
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
        let sequence = self.sequence + 1;
        let delivered = match &payload {
            DatabaseQueryPayload::Rows { rows } => rows.len(),
            _ => 0,
        };
        let frame = DatabaseQueryFrame {
            task_id: self.work.task.id.clone(),
            sequence,
            result_set_index: self.result_set,
            payload,
        };
        let size = serde_json::to_vec(&frame)
            .map_err(|_| limit("无法编码查询结果"))?
            .len();
        if size > MAX_FRAME_BYTES || self.bytes.saturating_add(size) > MAX_RESULT_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "SQLite 查询结果超过批次或累计字节预算，会话已关闭",
            ));
        }
        let slot = self
            .inner
            .queries
            .frames
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        self.sequence = sequence;
        self.work.task.pending.lock().push_back(Pending {
            sequence,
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
        connection: &mut SqlxSqliteConnection,
        session: &SqliteSession,
    ) -> AppResult<()> {
        self.send(DatabaseQueryPayload::Started).await?;
        if let Some(action) = self.work.transaction {
            return self.transaction(connection, session, action).await;
        }
        if let Some(table) = &self.work.table {
            return self.table_operation(connection, session, table).await;
        }
        let sql = self.work.request.sql.clone();
        let read_only = session.parent.read_only;
        let blocking = self
            .inner
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let plans = tokio::task::spawn_blocking(move || {
            let _blocking = blocking;
            super::query_plan::sqlite_plan_query(&sql, read_only)
        })
        .await
        .map_err(|_| invalid("sql", "SQLite SQL 解析失败"))??;
        if read_only && plans.writes {
            return Err(AppErrorDto::new(
                "database.permission_denied",
                "SQLite 连接处于只读模式，不能执行数据或结构变更",
            ));
        }
        for (index, sql) in plans.statements.into_iter().enumerate() {
            self.result_set = index.min(u32::MAX as usize) as u32;
            if session.transaction.read().mode == DatabaseTransactionMode::Manual
                && session.transaction.read().state != DatabaseTransactionState::Active
            {
                sqlx::query("BEGIN")
                    .execute(&mut *connection)
                    .await
                    .map_err(driver_error)?;
                session.transaction.write().state = DatabaseTransactionState::Active;
            }
            self.statement(connection, session, sql).await?;
        }
        self.window(true).await
    }

    async fn transaction(
        &mut self,
        connection: &mut SqlxSqliteConnection,
        session: &SqliteSession,
        action: DatabaseTransactionAction,
    ) -> AppResult<()> {
        let active = session.transaction.read().state == DatabaseTransactionState::Active;
        match action {
            DatabaseTransactionAction::Begin if active => {
                return Err(AppErrorDto::new(
                    "database.transaction_active",
                    "当前事务尚未结束，请先提交或回滚",
                ));
            }
            DatabaseTransactionAction::Commit | DatabaseTransactionAction::Rollback if !active => {
                return Err(AppErrorDto::new(
                    "database.no_transaction",
                    "当前没有活动事务",
                ));
            }
            DatabaseTransactionAction::SetAutoCommit | DatabaseTransactionAction::SetManual
                if active =>
            {
                return Err(AppErrorDto::new(
                    "database.transaction_active",
                    "切换模式前必须先提交或回滚",
                ));
            }
            DatabaseTransactionAction::Begin => {
                sqlx::query("BEGIN")
                    .execute(&mut *connection)
                    .await
                    .map_err(driver_error)?;
            }
            DatabaseTransactionAction::Commit => {
                sqlx::query("COMMIT")
                    .execute(&mut *connection)
                    .await
                    .map_err(driver_error)?;
            }
            DatabaseTransactionAction::Rollback => {
                sqlx::query("ROLLBACK")
                    .execute(&mut *connection)
                    .await
                    .map_err(driver_error)?;
            }
            DatabaseTransactionAction::SetAutoCommit | DatabaseTransactionAction::SetManual => {}
        }
        let mut status = session.transaction.write();
        status.mode = match action {
            DatabaseTransactionAction::SetManual => DatabaseTransactionMode::Manual,
            DatabaseTransactionAction::SetAutoCommit => DatabaseTransactionMode::AutoCommit,
            _ => status.mode,
        };
        status.state = if action == DatabaseTransactionAction::Begin {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        self.statements_completed = 1;
        Ok(())
    }

    async fn statement(
        &mut self,
        connection: &mut SqlxSqliteConnection,
        session: &SqliteSession,
        sql: String,
    ) -> AppResult<()> {
        let statement = connection
            .prepare(sqlx::AssertSqlSafe(sql).into_sql_str())
            .await
            .map_err(driver_error)?;
        let columns = statement
            .columns()
            .iter()
            .map(|column| DatabaseResultColumn {
                name: column.name().to_owned(),
                native_type: column.type_info().name().to_owned(),
            })
            .collect();
        self.send(DatabaseQueryPayload::Columns { columns }).await?;
        let mut rows = connection.fetch_many(statement.query());
        let mut affected = 0u64;
        let mut count = 0u32;
        let mut batch = Vec::new();
        let mut batch_bytes = 0usize;
        while let Some(item) = rows.try_next().await.map_err(driver_error)? {
            let row = match item {
                Either::Left(result) => {
                    affected = affected.saturating_add(result.rows_affected());
                    continue;
                }
                Either::Right(row) => row,
            };
            if self.rows >= MAX_QUERY_ROWS {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "结果已达到 10000 行上限，会话已关闭",
                ));
            }
            let values = sqlite_row(&row)?;
            let size = serde_json::to_vec(&values)
                .map_err(|_| limit("无法编码结果行"))?
                .len();
            if size > MAX_FRAME_BYTES - 2048 {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "单行结果超过 254 KiB 上限，会话已关闭",
                ));
            }
            if !batch.is_empty()
                && (batch.len() >= 200 || batch_bytes + size > MAX_FRAME_BYTES - 2048)
            {
                self.send(DatabaseQueryPayload::Rows {
                    rows: std::mem::take(&mut batch),
                })
                .await?;
                batch_bytes = 0;
            }
            batch_bytes += size + 1;
            self.rows += 1;
            count = count.saturating_add(1);
            batch.push(values);
            if batch.len() == 200 {
                self.send(DatabaseQueryPayload::Rows {
                    rows: std::mem::take(&mut batch),
                })
                .await?;
                batch_bytes = 0;
            }
        }
        drop(rows);
        self.statements_completed = self.statements_completed.saturating_add(1);
        let status = *session.transaction.read();
        if status.mode == DatabaseTransactionMode::AutoCommit
            || status.state != DatabaseTransactionState::Active
        {
            session.transaction.write().state = DatabaseTransactionState::Idle;
        }
        if !batch.is_empty() {
            self.send(DatabaseQueryPayload::Rows { rows: batch })
                .await?;
        }
        self.send(DatabaseQueryPayload::ResultEnd {
            rows: count,
            affected_rows: affected.to_string(),
        })
        .await
    }

    async fn table_operation(
        &mut self,
        connection: &mut SqlxSqliteConnection,
        session: &SqliteSession,
        operation: &TableWork,
    ) -> AppResult<()> {
        let (database, table) = match operation {
            TableWork::Browse(request) => (&request.database, &request.table),
            TableWork::Save(request) => (&request.database, &request.table),
            TableWork::Preview(request) => (&request.database, &request.table),
        };
        if session.view.database.as_deref() != Some(database)
            || database != &session.parent.file_name
        {
            return Err(invalid("database", "SQLite 表请求必须匹配当前文件"));
        }
        let mut definition = load_table_definition(connection, database, table).await?;
        match operation {
            TableWork::Browse(request) => {
                let count_sql = format!("SELECT COUNT(*) FROM {}", sqlite_quote(table));
                let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count_sql))
                    .fetch_one(&mut *connection)
                    .await
                    .map_err(driver_error)?;
                definition.total_rows = Some(total.to_string());
                let quoted = definition
                    .columns
                    .iter()
                    .map(|column| sqlite_quote(&column.name))
                    .collect::<Vec<_>>();
                let order = if definition.key_columns.is_empty() {
                    String::new()
                } else {
                    format!(
                        " ORDER BY {}",
                        definition
                            .key_columns
                            .iter()
                            .map(|name| sqlite_quote(name))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                };
                let sql = format!(
                    "SELECT {} FROM {}{order} LIMIT {} OFFSET {}",
                    quoted.join(","),
                    sqlite_quote(table),
                    request.page_size.unwrap_or(200),
                    request.offset
                );
                let mut result_columns = definition
                    .columns
                    .iter()
                    .map(|column| DatabaseResultColumn {
                        name: column.name.clone(),
                        native_type: column.native_type.clone(),
                    })
                    .collect::<Vec<_>>();
                if definition.editable {
                    result_columns.push(DatabaseResultColumn {
                        name: "__toolbox_row_hash".into(),
                        native_type: "TEXT".into(),
                    });
                }
                self.send(DatabaseQueryPayload::TableInfo {
                    definition: definition.clone(),
                })
                .await?;
                self.send(DatabaseQueryPayload::Columns {
                    columns: result_columns,
                })
                .await?;
                let mut rows =
                    sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).fetch(&mut *connection);
                let mut batch = Vec::new();
                let mut batch_bytes = 0usize;
                let mut count = 0u32;
                while let Some(row) = rows.try_next().await.map_err(driver_error)? {
                    if self.rows >= MAX_QUERY_ROWS {
                        return Err(AppErrorDto::new(
                            "database.result_too_large",
                            "结果已达到 10000 行上限，会话已关闭",
                        ));
                    }
                    let mut values = sqlite_row(&row)?;
                    if definition.editable {
                        let hash = sqlite_row_hash(&row).unwrap_or_default();
                        values.push(DatabaseValue::Text {
                            value: hash,
                            truncated: false,
                        });
                    }
                    let size = serde_json::to_vec(&values)
                        .map_err(|_| limit("无法编码结果行"))?
                        .len();
                    if size > MAX_FRAME_BYTES - 2048 {
                        return Err(AppErrorDto::new(
                            "database.result_too_large",
                            "单行结果超过 254 KiB 上限，会话已关闭",
                        ));
                    }
                    if !batch.is_empty()
                        && (batch.len() >= 200 || batch_bytes + size > MAX_FRAME_BYTES - 2048)
                    {
                        self.send(DatabaseQueryPayload::Rows {
                            rows: std::mem::take(&mut batch),
                        })
                        .await?;
                        batch_bytes = 0;
                    }
                    batch_bytes += size + 1;
                    self.rows += 1;
                    count = count.saturating_add(1);
                    batch.push(values);
                    if batch.len() == 200 {
                        self.send(DatabaseQueryPayload::Rows {
                            rows: std::mem::take(&mut batch),
                        })
                        .await?;
                        batch_bytes = 0;
                    }
                }
                drop(rows);
                if !batch.is_empty() {
                    self.send(DatabaseQueryPayload::Rows { rows: batch })
                        .await?;
                }
                self.send(DatabaseQueryPayload::ResultEnd {
                    rows: count,
                    affected_rows: "0".into(),
                })
                .await?;
                self.statements_completed = 1;
                Ok(())
            }
            TableWork::Save(request) => {
                if session.parent.read_only {
                    return Err(AppErrorDto::new(
                        "database.permission_denied",
                        "SQLite 连接处于只读模式，不能修改表数据",
                    ));
                }
                if !definition.editable {
                    return Err(AppErrorDto::new(
                        "database.unsupported_operation",
                        definition
                            .read_only_reason
                            .clone()
                            .unwrap_or_else(|| "表没有可用于安全编辑的主键".into()),
                    ));
                }
                ensure_schema_hash(&definition, &request.schema_hash)?;
                if session.transaction.read().state == DatabaseTransactionState::Active
                    || session.transaction.read().mode == DatabaseTransactionMode::Manual
                {
                    return Err(AppErrorDto::new(
                        "database.transaction_active",
                        "SQLite 表格批量保存需要自动提交模式且没有活动事务",
                    ));
                }
                let save = save_table_rows(connection, &definition, request).await;
                match save {
                    Ok(result) => {
                        self.table_save = Some(result);
                        self.statements_completed = request.changes.len() as u32;
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            TableWork::Preview(request) => {
                ensure_schema_hash(&definition, &request.schema_hash)?;
                if !definition.editable {
                    return Err(AppErrorDto::new(
                        "database.unsupported_operation",
                        "没有可靠定位键，不能加载完整单元格",
                    ));
                }
                let column = definition
                    .columns
                    .iter()
                    .find(|column| column.name == request.column)
                    .ok_or_else(|| invalid("column", "预览字段不存在"))?;
                if column.data_type != "text" {
                    return Err(AppErrorDto::new(
                        "database.unsupported_operation",
                        "SQLite 完整预览仅支持文本字段",
                    ));
                }
                let (predicate, arguments) = sqlite_key(&definition, &request.original_key)?;
                let sql = format!(
                    "SELECT * FROM {} WHERE {predicate} LIMIT 2",
                    sqlite_quote(table)
                );
                let rows = sqlx::query_with(sqlx::AssertSqlSafe(sql.as_str()), arguments)
                    .fetch_all(&mut *connection)
                    .await
                    .map_err(driver_error)?;
                if rows.len() != 1
                    || sqlite_row_hash(&rows[0]).as_deref() != Some(request.original_hash.as_str())
                {
                    return Err(AppErrorDto::new(
                        "database.conflict",
                        "预览目标已变化，请刷新后重试",
                    ));
                }
                let index = definition
                    .columns
                    .iter()
                    .position(|candidate| candidate.name == request.column)
                    .ok_or_else(|| invalid("column", "预览字段不存在"))?;
                let text = rows[0]
                    .try_get::<Option<String>, _>(index)
                    .map_err(driver_error)?;
                let is_null = text.is_none();
                let text = text.unwrap_or_default();
                let mut end = text.len().min(MAX_TABLE_PREVIEW_BYTES);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                let truncated = text.len() > end;
                self.send(DatabaseQueryPayload::CellPreview {
                    column: request.column.clone(),
                    original_hash: request.original_hash.clone(),
                    total_bytes: text.len().to_string(),
                    truncated,
                    is_null,
                })
                .await?;
                let preview = &text[..end];
                let mut offset = 0;
                while offset < preview.len() {
                    let mut next = (offset + 16 * 1024).min(preview.len());
                    while !preview.is_char_boundary(next) {
                        next -= 1;
                    }
                    self.send(DatabaseQueryPayload::CellPreviewChunk {
                        text: preview[offset..next].into(),
                    })
                    .await?;
                    offset = next;
                }
                self.statements_completed = 1;
                Ok(())
            }
        }
    }
}

fn sqlite_quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn ensure_schema_hash(definition: &DatabaseTableDefinition, expected: &str) -> AppResult<()> {
    if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid("schemaHash", "表定义版本无效"));
    }
    if definition.schema_hash != expected {
        return Err(AppErrorDto::new(
            "database.schema_changed",
            "表结构已变化，请刷新并重新编辑",
        ));
    }
    Ok(())
}

async fn load_table_definition(
    connection: &mut SqlxSqliteConnection,
    database: &str,
    table: &str,
) -> AppResult<DatabaseTableDefinition> {
    validate_database_name(database)?;
    validate_database_name(table)?;
    let table_sql = sqlx::query_scalar::<_, Option<String>>(
        "SELECT sql FROM sqlite_schema WHERE type IN ('table','view') AND name=? COLLATE BINARY LIMIT 1",
    )
    .bind(table)
    .fetch_optional(&mut *connection)
    .await
    .map_err(driver_error)?
    .flatten()
    .ok_or_else(|| AppErrorDto::new("database.not_found", "目标 SQLite 表不存在或不可见"))?;
    if table_sql.len() > 1024 * 1024 {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "SQLite 表定义超过 1 MiB 上限",
        ));
    }
    let rows = sqlx::query(r#"SELECT name,type,"notnull" AS is_not_null,dflt_value,pk,hidden FROM pragma_table_xinfo(?) ORDER BY cid LIMIT 257"#)
        .bind(table).fetch_all(&mut *connection).await.map_err(driver_error)?;
    if rows.is_empty() || rows.len() > MAX_TABLE_SCHEMA_COLUMNS {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "SQLite 表字段数量超过 256 项上限",
        ));
    }
    let mut primary_metadata = Vec::new();
    for row in &rows {
        let order: i64 = row.try_get("pk").map_err(driver_error)?;
        if order > 0 {
            let declared: String = row.try_get("type").map_err(driver_error)?;
            primary_metadata.push((order, declared.trim().eq_ignore_ascii_case("INTEGER")));
        }
    }
    let table_sql_upper = table_sql.to_ascii_uppercase();
    let rowid_alias = primary_metadata.len() == 1
        && primary_metadata[0].0 == 1
        && primary_metadata[0].1
        && !table_sql_upper.contains("WITHOUT ROWID")
        && !table_sql_upper.contains("PRIMARY KEY DESC");
    let mut columns = Vec::with_capacity(rows.len());
    let mut keys = Vec::new();
    let mut key_parts = Vec::new();
    let mut all_editable = true;
    for row in rows {
        let name: String = row.try_get("name").map_err(driver_error)?;
        let native: String = row.try_get("type").map_err(driver_error)?;
        let native = if native.is_empty() {
            "BLOB".to_owned()
        } else {
            native
        };
        if native.len() > 256 {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "SQLite 列类型声明超过预算",
            ));
        }
        let affinity = sqlite_affinity(&native);
        let pk: i64 = row.try_get("pk").map_err(driver_error)?;
        let hidden: i64 = row.try_get("hidden").map_err(driver_error)?;
        let is_not_null: i64 = row.try_get("is_not_null").map_err(driver_error)?;
        let generated = hidden == 2 || hidden == 3;
        let supported = matches!(affinity, "integer" | "real" | "text" | "numeric" | "blob");
        all_editable &= supported && !generated;
        let nullable = is_not_null == 0 && !(rowid_alias && pk == 1);
        let default: Option<String> = row.try_get("dflt_value").map_err(driver_error)?;
        if pk > 0 {
            key_parts.push((pk, name.clone(), nullable, supported && !generated));
        }
        let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        columns.push(DatabaseTableColumn {
            name,
            data_type: affinity.to_owned(),
            native_type: native.clone(),
            type_hash: hash(native.as_bytes()),
            expression_hash: hash(hidden.to_string().as_bytes()),
            nullable,
            generated,
            auto_increment: rowid_alias && pk == 1,
            has_default: default.is_some() || nullable || pk > 0,
            default_hash: hash(default.as_deref().unwrap_or("").as_bytes()),
            collation: None,
            numeric_precision: None,
            numeric_scale: None,
            max_characters: None,
            editable: supported && !generated,
        });
    }
    key_parts.sort_by_key(|(order, _, _, _)| *order);
    let stable_key = !key_parts.is_empty()
        && key_parts
            .iter()
            .all(|(_, _, nullable, supported)| (!nullable || rowid_alias) && *supported);
    if stable_key {
        keys = key_parts.into_iter().map(|(_, name, _, _)| name).collect();
    }
    let is_view: bool = sqlx::query_scalar(
        "SELECT type='view' FROM sqlite_schema WHERE name=? COLLATE BINARY LIMIT 1",
    )
    .bind(table)
    .fetch_one(&mut *connection)
    .await
    .map_err(driver_error)?;
    let editable = !is_view && stable_key && all_editable;
    let read_only_reason = if is_view {
        Some("视图仅支持浏览".into())
    } else if editable {
        None
    } else if !stable_key {
        Some("表没有非空且稳定的主键，无法安全定位编辑行".into())
    } else {
        Some("表含有生成列或当前不支持的字段类型".into())
    };
    let schema_hash = {
        let serialized = serde_json::to_vec(&(&table_sql, &columns, &keys))
            .map_err(|_| AppErrorDto::new("database.invalid_input", "无法编码 SQLite 表结构"))?;
        format!("{:x}", Sha256::digest(serialized))
    };
    Ok(DatabaseTableDefinition {
        total_rows: None,
        database: database.into(),
        schema: None,
        table: table.into(),
        engine: Some("SQLite".into()),
        schema_hash,
        columns,
        key_columns: keys,
        editable,
        read_only_reason,
    })
}

fn sqlite_affinity(declared: &str) -> &'static str {
    let upper = declared.to_ascii_uppercase();
    if upper.contains("INT") {
        "integer"
    } else if upper.contains("CHAR") || upper.contains("CLOB") || upper.contains("TEXT") {
        "text"
    } else if upper.contains("BLOB") || upper.is_empty() {
        "blob"
    } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
        "real"
    } else if upper.contains("NUM")
        || upper.contains("DEC")
        || upper.contains("BOOL")
        || upper.contains("DATE")
    {
        "numeric"
    } else {
        "other"
    }
}

fn sqlite_row_hash(row: &sqlx::sqlite::SqliteRow) -> Option<String> {
    let mut hash = Sha256::new();
    for index in 0..row.columns().len() {
        let raw = row.try_get_raw(index).ok()?;
        if raw.is_null() {
            hash.update([0]);
            hash.update(0_u64.to_be_bytes());
            continue;
        }
        let kind = raw.type_info().name().to_ascii_uppercase();
        hash.update(kind.as_bytes());
        hash.update([0]);
        match kind.as_str() {
            "INTEGER" => {
                let bytes = row.try_get::<i64, _>(index).ok()?.to_be_bytes();
                hash.update((bytes.len() as u64).to_be_bytes());
                hash.update(bytes);
            }
            "REAL" => {
                let bytes = row.try_get::<f64, _>(index).ok()?.to_bits().to_be_bytes();
                hash.update((bytes.len() as u64).to_be_bytes());
                hash.update(bytes);
            }
            "TEXT" => {
                let bytes = row.try_get::<&str, _>(index).ok()?.as_bytes();
                hash.update((bytes.len() as u64).to_be_bytes());
                hash.update(bytes);
            }
            "BLOB" => {
                let bytes = row.try_get::<&[u8], _>(index).ok()?;
                hash.update((bytes.len() as u64).to_be_bytes());
                hash.update(bytes);
            }
            _ => return None,
        }
        hash.update([255]);
    }
    Some(format!("{:x}", hash.finalize()))
}

fn sqlite_key(
    definition: &DatabaseTableDefinition,
    keys: &[DatabaseColumnEdit],
) -> AppResult<(String, sqlx::sqlite::SqliteArguments)> {
    if keys.len() != definition.key_columns.len() || keys.is_empty() {
        return Err(invalid("originalKey", "缺少可靠定位键"));
    }
    let mut arguments = sqlx::sqlite::SqliteArguments::default();
    let mut predicates = Vec::new();
    for key in &definition.key_columns {
        let input = keys
            .iter()
            .find(|value| &value.column == key)
            .ok_or_else(|| invalid("originalKey", "定位键字段不完整"))?;
        let column = definition
            .columns
            .iter()
            .find(|value| &value.name == key)
            .ok_or_else(|| invalid("originalKey", "定位键定义无效"))?;
        if matches!(
            input.value,
            DatabaseEditValue::Null | DatabaseEditValue::Default
        ) {
            return Err(invalid("originalKey", "定位键不能为 NULL 或 DEFAULT"));
        }
        sqlite_bind(&mut arguments, &input.value, column, true)?;
        predicates.push(format!("{} IS ?", sqlite_quote(key)));
    }
    if keys
        .iter()
        .any(|value| !definition.key_columns.contains(&value.column))
    {
        return Err(invalid("originalKey", "定位键包含非主键字段"));
    }
    Ok((predicates.join(" AND "), arguments))
}

fn sqlite_bind(
    arguments: &mut sqlx::sqlite::SqliteArguments,
    value: &DatabaseEditValue,
    column: &DatabaseTableColumn,
    key: bool,
) -> AppResult<()> {
    let result = match value {
        DatabaseEditValue::Null if column.nullable && !key => arguments.add(Option::<String>::None),
        DatabaseEditValue::Scalar { value } if value.len() <= MAX_EDIT_VALUE_BYTES => {
            arguments.add(value.clone())
        }
        DatabaseEditValue::Binary { base64 }
            if base64.len() <= MAX_EDIT_VALUE_BYTES * 4 / 3 + 4 =>
        {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(base64)
                .map_err(|_| invalid("value", "二进制值编码无效"))?;
            if bytes.len() > MAX_EDIT_VALUE_BYTES {
                return Err(invalid("value", "单个编辑值最多 256 KiB"));
            }
            arguments.add(bytes)
        }
        DatabaseEditValue::Default if !key => {
            return Err(invalid(
                "value",
                "SQLite 更新不支持 DEFAULT；新增行可省略具有默认值的字段",
            ));
        }
        _ => return Err(invalid("value", "字段值与 SQLite 字段定义不兼容")),
    };
    result.map_err(|_| invalid("value", "字段值无法编码"))
}

async fn save_table_rows(
    connection: &mut SqlxSqliteConnection,
    definition: &DatabaseTableDefinition,
    request: &SaveDatabaseTableRequest,
) -> AppResult<DatabaseTableSaveResult> {
    let table = sqlite_quote(&definition.table);
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await
        .map_err(driver_error)?;
    let result = async {
        let locked =
            load_table_definition(connection, &definition.database, &definition.table).await?;
        ensure_schema_hash(&locked, &request.schema_hash)?;
        let mut result = DatabaseTableSaveResult {
            inserted: 0,
            updated: 0,
            deleted: 0,
            committed: false,
        };
        for change in &request.changes {
            match change {
                DatabaseRowChange::Insert { values } => {
                    let mut columns = Vec::new();
                    let mut placeholders = Vec::new();
                    let mut arguments = sqlx::sqlite::SqliteArguments::default();
                    let mut seen = std::collections::HashSet::new();
                    for edit in values {
                        if !seen.insert(edit.column.as_str()) {
                            return Err(invalid("values", "新增字段重复"));
                        }
                        let column = definition
                            .columns
                            .iter()
                            .find(|column| column.name == edit.column)
                            .ok_or_else(|| invalid("values", "新增字段不存在"))?;
                        if !column.editable
                            || (matches!(edit.value, DatabaseEditValue::Default)
                                && !column.has_default)
                        {
                            return Err(invalid("values", "新增字段类型或默认值无效"));
                        }
                        if matches!(edit.value, DatabaseEditValue::Default) {
                            continue;
                        }
                        sqlite_bind(&mut arguments, &edit.value, column, false)?;
                        columns.push(sqlite_quote(&column.name));
                        placeholders.push("?");
                    }
                    let sql = if columns.is_empty() {
                        format!("INSERT INTO {table} DEFAULT VALUES")
                    } else {
                        format!(
                            "INSERT INTO {table} ({}) VALUES ({})",
                            columns.join(","),
                            placeholders.join(",")
                        )
                    };
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql.as_str()), arguments)
                        .execute(&mut *connection)
                        .await
                        .map_err(driver_error)?
                        .rows_affected();
                    if affected != 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "新增结果不符合单行预算",
                        ));
                    }
                    result.inserted = result.inserted.saturating_add(1);
                }
                DatabaseRowChange::Update {
                    original_key,
                    original_hash,
                    values,
                } => {
                    let (predicate, key_arguments) = sqlite_key(definition, original_key)?;
                    let lookup = format!("SELECT * FROM {table} WHERE {predicate} LIMIT 2");
                    let rows = sqlx::query_with(
                        sqlx::AssertSqlSafe(lookup.as_str()),
                        key_arguments.clone(),
                    )
                    .fetch_all(&mut *connection)
                    .await
                    .map_err(driver_error)?;
                    if rows.len() != 1
                        || sqlite_row_hash(&rows[0]).as_deref() != Some(original_hash.as_str())
                    {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "目标行已被修改、删除或无法唯一定位；请刷新后重试",
                        ));
                    }
                    let mut assignments = Vec::new();
                    let mut seen = std::collections::HashSet::new();
                    for edit in values {
                        if !seen.insert(edit.column.as_str()) {
                            return Err(invalid("values", "修改字段重复"));
                        }
                        let column = definition
                            .columns
                            .iter()
                            .find(|column| column.name == edit.column)
                            .ok_or_else(|| invalid("values", "修改字段不存在"))?;
                        if !column.editable {
                            return Err(invalid("values", "生成列或不支持的类型不能修改"));
                        }
                        assignments.push(format!("{} = ?", sqlite_quote(&column.name)));
                    }
                    if assignments.is_empty() {
                        return Err(invalid("values", "更新至少需要一个字段"));
                    }
                    // Rebuild arguments in SQL placeholder order (SET values, then row key).
                    let mut args = sqlx::sqlite::SqliteArguments::default();
                    for edit in values {
                        let column = definition
                            .columns
                            .iter()
                            .find(|column| column.name == edit.column)
                            .ok_or_else(|| invalid("values", "修改字段不存在"))?;
                        sqlite_bind(&mut args, &edit.value, column, false)?;
                    }
                    for key in original_key {
                        let column = definition
                            .columns
                            .iter()
                            .find(|column| column.name == key.column)
                            .ok_or_else(|| invalid("originalKey", "定位键定义无效"))?;
                        sqlite_bind(&mut args, &key.value, column, true)?;
                    }
                    let sql = format!(
                        "UPDATE {table} SET {} WHERE {predicate}",
                        assignments.join(",")
                    );
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql.as_str()), args)
                        .execute(&mut *connection)
                        .await
                        .map_err(driver_error)?
                        .rows_affected();
                    if affected != 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "更新影响范围不是单行，变更已停止",
                        ));
                    }
                    result.updated = result.updated.saturating_add(1);
                }
                DatabaseRowChange::Delete {
                    original_key,
                    original_hash,
                } => {
                    let (predicate, arguments) = sqlite_key(definition, original_key)?;
                    let lookup = format!("SELECT * FROM {table} WHERE {predicate} LIMIT 2");
                    let rows =
                        sqlx::query_with(sqlx::AssertSqlSafe(lookup.as_str()), arguments.clone())
                            .fetch_all(&mut *connection)
                            .await
                            .map_err(driver_error)?;
                    if rows.len() != 1
                        || sqlite_row_hash(&rows[0]).as_deref() != Some(original_hash.as_str())
                    {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "目标行已被修改、删除或无法唯一定位；请刷新后重试",
                        ));
                    }
                    let sql = format!("DELETE FROM {table} WHERE {predicate}");
                    let affected = sqlx::query_with(sqlx::AssertSqlSafe(sql.as_str()), arguments)
                        .execute(&mut *connection)
                        .await
                        .map_err(driver_error)?
                        .rows_affected();
                    if affected != 1 {
                        return Err(AppErrorDto::new(
                            "database.conflict",
                            "删除影响范围不是单行，变更已停止",
                        ));
                    }
                    result.deleted = result.deleted.saturating_add(1);
                }
            }
        }
        Ok(result)
    }
    .await;
    match result {
        Ok(mut result) => {
            if let Err(error) = sqlx::query("COMMIT")
                .execute(&mut *connection)
                .await
                .map_err(driver_error)
            {
                let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
                return Err(error);
            }
            result.committed = true;
            Ok(result)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
            Err(error)
        }
    }
}

fn sqlite_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<Vec<DatabaseValue>> {
    let mut inline = 0usize;
    row.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let raw = row.try_get_raw(index).map_err(|_| {
                AppErrorDto::new("database.unsupported_operation", "SQLite 查询结果无法解码")
            })?;
            if raw.is_null() {
                return Ok(DatabaseValue::Null);
            }
            let native = raw.type_info().name().to_ascii_uppercase();
            let value = match native.as_str() {
                "INTEGER" => DatabaseValue::Integer {
                    value: row
                        .try_get::<i64, _>(index)
                        .map_err(driver_error)?
                        .to_string(),
                },
                "REAL" => {
                    let value = row.try_get::<f64, _>(index).map_err(driver_error)?;
                    if !value.is_finite() {
                        return Err(AppErrorDto::new(
                            "database.unsupported_operation",
                            "SQLite 浮点值不是有限数",
                        ));
                    }
                    DatabaseValue::Float {
                        value: value.to_string(),
                    }
                }
                "BLOB" => {
                    let bytes = row.try_get::<&[u8], _>(index).map_err(driver_error)?;
                    let head = &bytes[..bytes.len().min(MAX_CELL_BYTES)];
                    inline = inline.saturating_add(head.len());
                    if inline > 128 * 1024 {
                        return Err(AppErrorDto::new(
                            "database.result_too_large",
                            "单行内联预览超过 128 KiB 预算，会话已关闭",
                        ));
                    }
                    DatabaseValue::Binary {
                        base64: base64::engine::general_purpose::STANDARD.encode(head),
                        bytes: bytes.len().min(u32::MAX as usize) as u32,
                        truncated: bytes.len() > head.len(),
                    }
                }
                "TEXT" => {
                    let text = row.try_get::<&str, _>(index).map_err(|_| {
                        AppErrorDto::new(
                            "database.unsupported_operation",
                            "SQLite 文本字段不是有效 UTF-8，无法保真显示",
                        )
                    })?;
                    let mut end = text.len().min(MAX_CELL_BYTES);
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    inline = inline.saturating_add(end);
                    if inline > 128 * 1024 {
                        return Err(AppErrorDto::new(
                            "database.result_too_large",
                            "单行内联预览超过 128 KiB 预算，会话已关闭",
                        ));
                    }
                    DatabaseValue::Text {
                        value: text[..end].to_owned(),
                        truncated: text.len() > end,
                    }
                }
                _ => DatabaseValue::Unsupported {
                    native_type: column.type_info().name().to_owned(),
                    base64: String::new(),
                    truncated: false,
                },
            };
            Ok(value)
        })
        .collect()
}
