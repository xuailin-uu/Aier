use super::super::postgres::{PostgresSession, db_error};
use super::*;
use futures::TryStreamExt;
use sqlx::{Column, Executor, SqlSafeStr, TypeInfo, postgres::PgConnection};

fn pg_limit(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.limit_exceeded", message)
}

pub(super) async fn open_session(
    service: &ManagedDatabaseService,
    owner: &str,
    request: OpenDatabaseSessionRequest,
) -> AppResult<DatabaseSessionView> {
    let parent = service.connected_postgres(owner, &request.connection_id)?;
    let read = service.0.read_slots.try_acquire().map_err(|_| busy())?;
    let config = service
        .0
        .repository
        .get(&request.connection_id)
        .await?
        .config;
    drop(read);
    let database = request.database.unwrap_or_else(|| {
        config
            .postgres_database
            .clone()
            .unwrap_or_else(|| "postgres".into())
    });
    validate_database_name(&database)?;
    if service
        .0
        .queries
        .schema_changes
        .lock()
        .contains(&(request.connection_id.clone(), database.clone()))
    {
        return Err(
            AppErrorDto::new("database.busy", "该数据库正在执行结构操作，请稍后重试").retryable(),
        );
    }

    let mut sessions = service.0.postgres.sessions.write();
    service.accepting()?;
    if parent.cancellation.is_cancelled() {
        return Err(stale());
    }
    if let Some(existing) = sessions
        .values()
        .find(|session| session.owner == owner && session.tab_id == request.tab_id)
    {
        if existing.connection_id != request.connection_id
            || existing.database != database
            || existing.cancellation.is_cancelled()
        {
            return Err(stale());
        }
        return Ok(DatabaseSessionView {
            id: existing.id.clone(),
            connection_id: existing.connection_id.clone(),
            tab_id: request.tab_id,
            database: Some(existing.database.clone()),
        });
    }
    let mysql_count = service.0.queries.sessions.read().len();
    if sessions.len() >= super::super::postgres::MAX_POSTGRES_SESSIONS
        || sessions.len() + mysql_count >= MAX_QUERY_SESSIONS
    {
        return Err(pg_limit("查询 Tab 已达到全应用 8 个上限"));
    }
    let physical = service
        .0
        .physical_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| pg_limit("数据库物理连接已达到 16 个上限"))?;
    let operation = service
        .0
        .operation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let (sender, receiver) = mpsc::channel(1);
    let session = Arc::new(PostgresSession {
        owner: owner.into(),
        connection_id: request.connection_id.clone(),
        database: database.clone(),
        id: uuid::Uuid::new_v4().to_string(),
        tab_id: request.tab_id.clone(),
        cancellation: parent.cancellation.child_token(),
        finished: CancellationToken::new(),
        ready: CancellationToken::new(),
        result: RwLock::new(None),
        transaction: RwLock::new(DatabaseTransactionStatus {
            mode: DatabaseTransactionMode::AutoCommit,
            state: DatabaseTransactionState::Connecting,
        }),
        active: Mutex::new(None),
        last_operation: Mutex::new(None),
        backend_pid: RwLock::new(None),
        sender,
    });
    sessions.insert(session.id.clone(), session.clone());
    drop(sessions);

    let inner = service.0.clone();
    let worker = session.clone();
    let connect_timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
    service.0.tracker.spawn(async move {
        session_worker(
            inner,
            worker,
            database,
            connect_timeout,
            receiver,
            physical,
            operation,
        )
        .await;
    });
    Ok(DatabaseSessionView {
        id: session.id.clone(),
        connection_id: request.connection_id,
        tab_id: request.tab_id,
        database: Some(session.database.clone()),
    })
}

pub(super) fn session_status(
    service: &ManagedDatabaseService,
    owner: &str,
    id: &str,
) -> AppResult<DatabaseTransactionStatus> {
    let session = service
        .0
        .postgres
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

pub(super) fn browse_table(
    service: &ManagedDatabaseService,
    owner: &str,
    request: BrowseDatabaseTableRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    validate_id(&request.operation_id)?;
    validate_database_name(&request.database)?;
    let schema = request
        .schema
        .as_deref()
        .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
    validate_database_name(schema)?;
    validate_database_name(&request.table)?;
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
    super::super::postgres_table::validate_save_request(&request)?;
    enqueue_table(service, owner, TableWork::Save(request), Arc::new(sink))
}

pub(super) fn preview_cell(
    service: &ManagedDatabaseService,
    owner: &str,
    request: PreviewDatabaseCellRequest,
    sink: impl Fn(DatabaseQueryFrame) -> bool + Send + Sync + 'static,
) -> AppResult<String> {
    super::super::postgres_table::validate_preview_request(&request)?;
    enqueue_table(service, owner, TableWork::Preview(request), Arc::new(sink))
}

fn enqueue_table(
    service: &ManagedDatabaseService,
    owner: &str,
    work: TableWork,
    sink: Sink,
) -> AppResult<String> {
    let (session_id, operation_id, database, schema, table) = match &work {
        TableWork::Browse(request) => (
            request.session_id.clone(),
            request.operation_id.clone(),
            request.database.clone(),
            request.schema.clone(),
            request.table.clone(),
        ),
        TableWork::Save(request) => (
            request.session_id.clone(),
            request.operation_id.clone(),
            request.database.clone(),
            request.schema.clone(),
            request.table.clone(),
        ),
        TableWork::Preview(request) => (
            request.session_id.clone(),
            request.operation_id.clone(),
            request.database.clone(),
            request.schema.clone(),
            request.table.clone(),
        ),
    };
    validate_id(&operation_id)?;
    validate_database_name(&database)?;
    validate_database_name(
        schema
            .as_deref()
            .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?,
    )?;
    validate_database_name(&table)?;
    let session = service
        .0
        .postgres
        .sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(stale)?;
    if session.owner != owner {
        return Err(owner_error());
    }
    if session.database != database {
        return Err(invalid("database", "表请求数据库与查询会话不匹配"));
    }
    enqueue(
        service,
        owner,
        StartDatabaseQueryRequest {
            session_id,
            operation_id,
            sql: "SELECT 1".into(),
            timeout_seconds: 30,
            allow_implicit_commit: false,
        },
        None,
        Some(Arc::new(work)),
        sink,
    )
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
        .postgres
        .sessions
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
        format!("database:{}:{}", owner, session.id),
        "database_query",
    );
    let task = Arc::new(QueryTask {
        id: registration.id.clone(),
        owner: owner.into(),
        session_id: session.id.clone(),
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
    let task = service
        .0
        .queries
        .tasks
        .read()
        .get(task_id)
        .cloned()
        .ok_or_else(stale)?;
    if task.owner != owner {
        return Err(owner_error());
    }
    if !task.finished.is_cancelled() && !task.execution_ended.load(Ordering::Acquire) {
        let session = service
            .0
            .postgres
            .sessions
            .read()
            .get(&task.session_id)
            .cloned();
        if let Some(session) = session {
            let _ = cancel_backend(&service.0, &session).await;
            task.cancellation.cancel();
            session.cancellation.cancel();
        }
    }
    tokio::time::timeout(Duration::from_secs(3), task.finished.cancelled())
        .await
        .map_err(|_| timeout("PostgreSQL 查询仍在释放，尚未停止完成"))?;
    Ok(())
}

pub(super) async fn close_session(
    service: &ManagedDatabaseService,
    owner: &str,
    id: &str,
) -> AppResult<()> {
    let session = service.0.postgres.sessions.read().get(id).cloned();
    if let Some(session) = session {
        if session.owner != owner {
            return Err(owner_error());
        }
        let _ = cancel_backend(&service.0, &session).await;
        session.cancellation.cancel();
        tokio::time::timeout(Duration::from_secs(3), session.finished.cancelled())
            .await
            .map_err(|_| timeout("PostgreSQL 会话仍在释放，尚未关闭完成"))?;
    }
    Ok(())
}

pub(super) async fn wait_connection_sessions(inner: &Inner, connection_id: &str) {
    let sessions: Vec<_> = inner
        .postgres
        .sessions
        .read()
        .values()
        .filter(|session| session.connection_id == connection_id)
        .cloned()
        .collect();
    for session in &sessions {
        let _ = cancel_backend(inner, session).await;
        session.cancellation.cancel();
    }
    for session in sessions {
        session.finished.cancelled().await;
    }
}

async fn cancel_backend(inner: &Inner, session: &PostgresSession) -> AppResult<()> {
    let Some(pid) = *session.backend_pid.read() else {
        return Ok(());
    };
    let connection = inner
        .postgres
        .connections
        .read()
        .get(&session.connection_id)
        .cloned()
        .ok_or_else(stale)?;
    let cancel = async {
        let _operation = inner
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let canceled: bool = sqlx::query_scalar("SELECT pg_catalog.pg_cancel_backend($1)")
            .bind(pid)
            .fetch_one(&connection.pool)
            .await
            .map_err(db_error)?;
        let _ = canceled;
        Ok::<(), AppErrorDto>(())
    };
    tokio::time::timeout(Duration::from_secs(1), cancel)
        .await
        .map_err(|_| timeout("PostgreSQL 取消请求超时"))?
}

async fn session_worker(
    inner: Arc<Inner>,
    session: Arc<PostgresSession>,
    database: String,
    connect_timeout: Duration,
    mut receiver: mpsc::Receiver<QueryWork>,
    physical: OwnedSemaphorePermit,
    operation: OwnedSemaphorePermit,
) {
    let registration = inner.tasks.register(
        format!("database_session:{}", session.id),
        "database_session",
    );
    inner.tasks.set_state(&registration.id, TaskState::Running);
    let result = connect_session(&inner, &session, &database, connect_timeout).await;
    drop(operation);
    *session.result.write() = Some(result.as_ref().map(|_| ()).map_err(Clone::clone));
    session.ready.cancel();
    let mut connection = result.ok();
    if connection.is_none() {
        receiver.close();
        while let Ok(work) = receiver.try_recv() {
            let error = session
                .result
                .read()
                .as_ref()
                .and_then(|result| result.as_ref().err())
                .cloned()
                .unwrap_or_else(cancelled);
            finish_start_failure(&inner, &session, work, error);
        }
    }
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
        let Some(mut postgres) = connection.take() else {
            break;
        };
        let started = Instant::now();
        inner.tasks.set_state(&work.task.id, TaskState::Running);
        let mut stream = PostgresQueryStream {
            inner: &inner,
            work: &work,
            sequence: 0,
            result_set: 0,
            bytes: 0,
            rows: 0,
            delivered_rows: 0,
            statements_completed: 0,
            requires_confirmation: false,
            table_save: None,
            deadline: tokio::time::Instant::now()
                + Duration::from_secs(u64::from(work.request.timeout_seconds)),
        };
        let deadline = stream.deadline;
        let execute = async {
            if let Some(action) = work.transaction {
                stream.send(DatabaseQueryPayload::Started).await?;
                stream.transaction(&mut postgres, &session, action).await?;
            } else if let Some(table) = work.table.as_ref() {
                stream
                    .table_operation(&mut postgres, &session, table)
                    .await?;
            } else {
                let slot = inner
                    .repository
                    .blocking_slots()
                    .try_acquire_owned()
                    .map_err(|_| busy())?;
                let sql = work.request.sql.clone();
                let allow = work.request.allow_implicit_commit;
                let plans = tokio::task::spawn_blocking(move || {
                    let _slot = slot;
                    query_plan::postgres_plan_query(&sql, allow)
                })
                .await
                .map_err(|_| invalid("sql", "PostgreSQL SQL 解析失败"))??;
                stream.execute(&mut postgres, &session, plans).await?;
            }
            stream.window(true).await
        };
        let consumer_task = work.task.clone();
        let execution = tokio::select! { biased;
            _ = session.cancellation.cancelled() => Err(cancelled()),
            _ = work.task.cancellation.cancelled() => Err(cancelled()),
            error = watch_consumer(consumer_task) => Err(error),
            result = tokio::time::timeout_at(deadline, execute) => result.unwrap_or_else(|_| Err(timeout("PostgreSQL 查询执行超时，会话已关闭"))),
        };
        work.task.execution_ended.store(true, Ordering::Release);
        let in_transaction = session.transaction.read().state == DatabaseTransactionState::Active;
        let closed = execution.is_err()
            && (session.cancellation.is_cancelled()
                || work.task.cancellation.is_cancelled()
                || in_transaction
                || execution.as_ref().err().is_some_and(|error| {
                    matches!(
                        error.code.as_str(),
                        "database.timeout"
                            | "database.consumer_disconnected"
                            | "database.result_too_large"
                    )
                }));
        let mut execution = execution;
        if closed {
            session.transaction.write().state = DatabaseTransactionState::Closed;
            if let Err(error) = tokio::time::timeout(Duration::from_secs(1), postgres.close())
                .await
                .unwrap_or_else(|_| Err(sqlx::Error::PoolTimedOut))
            {
                execution = Err(db_error(error));
            }
            session.cancellation.cancel();
        } else {
            let mut status = session.transaction.write();
            if status.state != DatabaseTransactionState::Closed {
                status.state = if status.mode == DatabaseTransactionMode::Manual
                    && status.state == DatabaseTransactionState::Active
                {
                    DatabaseTransactionState::Active
                } else {
                    DatabaseTransactionState::Idle
                };
            }
            connection = Some(postgres);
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
                rows: stream.delivered_rows as u32,
                elapsed_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                truncated: outcome == DatabaseQueryOutcome::Truncated,
                error: execution.err(),
                session_closed: closed,
                transaction: *session.transaction.read(),
                statements_completed: stream.statements_completed,
                implicit_commit: stream.requires_confirmation,
                table_save: stream.table_save,
            },
        });
        *session.active.lock() = None;
        work.task.finished.cancel();
        inner.queries.tasks.write().remove(&work.task.id);
        inner.tasks.set_state(
            &work.task.id,
            if closed {
                TaskState::Failed
            } else {
                TaskState::Completed
            },
        );
        inner.tasks.remove(&work.task.id);
        if closed {
            break;
        }
    }

    session.cancellation.cancel();
    if let Some(mut postgres) = connection {
        if session.transaction.read().state == DatabaseTransactionState::Active {
            let _ = tokio::time::timeout(
                Duration::from_millis(500),
                sqlx::query("ROLLBACK").execute(&mut postgres),
            )
            .await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
    }
    session.transaction.write().state = DatabaseTransactionState::Closed;
    inner.postgres.sessions.write().remove(&session.id);
    inner
        .tasks
        .set_state(&registration.id, TaskState::Completed);
    inner.tasks.remove(&registration.id);
    drop(physical);
    session.finished.cancel();
}

fn finish_start_failure(
    inner: &Inner,
    session: &PostgresSession,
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
            outcome: DatabaseQueryOutcome::Failed,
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
    work.task.finished.cancel();
    inner.queries.tasks.write().remove(&work.task.id);
    inner.tasks.set_state(&work.task.id, TaskState::Failed);
    inner.tasks.remove(&work.task.id);
}

async fn connect_session(
    inner: &Inner,
    session: &PostgresSession,
    database: &str,
    timeout: Duration,
) -> AppResult<PgConnection> {
    let parent = inner
        .postgres
        .connections
        .read()
        .get(&session.connection_id)
        .cloned()
        .ok_or_else(stale)?;
    let mut options = parent
        .pool
        .connect_options()
        .as_ref()
        .clone()
        .database(database);
    options = options
        .application_name("DeveloperToolbox query")
        .disable_statement_logging();
    let connect = async {
        let mut connection = PgConnection::connect_with(&options)
            .await
            .map_err(db_error)?;
        let pid: i32 = sqlx::query_scalar("SELECT pg_catalog.pg_backend_pid()")
            .fetch_one(&mut connection)
            .await
            .map_err(db_error)?;
        *session.backend_pid.write() = Some(pid);
        session.transaction.write().state = DatabaseTransactionState::Idle;
        Ok(connection)
    };
    tokio::select! { biased;
        _ = session.cancellation.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(timeout, connect) => result.map_err(|_| super::timeout("PostgreSQL 查询会话连接超时"))?,
    }
}

struct PostgresQueryStream<'a> {
    inner: &'a Inner,
    work: &'a QueryWork,
    sequence: u32,
    result_set: u32,
    bytes: usize,
    rows: usize,
    delivered_rows: usize,
    statements_completed: u32,
    requires_confirmation: bool,
    table_save: Option<DatabaseTableSaveResult>,
    deadline: tokio::time::Instant,
}

impl PostgresQueryStream<'_> {
    async fn table_operation(
        &mut self,
        connection: &mut PgConnection,
        session: &PostgresSession,
        operation: &TableWork,
    ) -> AppResult<()> {
        self.send(DatabaseQueryPayload::Started).await?;
        match operation {
            TableWork::Browse(request) => {
                let schema = request
                    .schema
                    .as_deref()
                    .ok_or_else(|| invalid("schema", "请选择 PostgreSQL Schema"))?;
                let mut definition = super::super::postgres_table::read(
                    connection,
                    &request.database,
                    schema,
                    &request.table,
                )
                .await?;
                let mut columns = definition
                    .columns
                    .iter()
                    .map(|column| super::super::postgres_table::quote(&column.name))
                    .collect::<AppResult<Vec<_>>>()?;
                if !definition.key_columns.is_empty() {
                    columns.push(format!(
                        "{} AS \"__toolbox_row_hash\"",
                        super::super::postgres_table::fingerprint(&definition)?
                    ));
                }
                let schema_name = super::super::postgres_table::quote(schema)?;
                let table_name = super::super::postgres_table::quote(&request.table)?;
                let count_sql = format!("SELECT COUNT(*) FROM {schema_name}.{table_name}");
                let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count_sql))
                    .fetch_one(&mut *connection)
                    .await
                    .map_err(super::super::postgres::db_error)?;
                definition.total_rows = Some(total.to_string());
                let order = definition
                    .key_columns
                    .iter()
                    .map(|name| super::super::postgres_table::quote(name))
                    .collect::<AppResult<Vec<_>>>()?;
                let order = if order.is_empty() {
                    String::new()
                } else {
                    format!(" ORDER BY {}", order.join(","))
                };
                let sql = format!(
                    "SELECT {} FROM {schema_name}.{table_name}{order} LIMIT {} OFFSET {}",
                    columns.join(","),
                    request.page_size.unwrap_or(200),
                    request.offset
                );
                self.send(DatabaseQueryPayload::TableInfo { definition })
                    .await?;
                self.statement(connection, session, sql).await?;
            }
            TableWork::Save(request) => {
                self.table_save =
                    Some(super::super::postgres_table::save(connection, session, request).await?);
                self.statements_completed = request.changes.len().min(u32::MAX as usize) as u32;
            }
            TableWork::Preview(request) => {
                let preview = super::super::postgres_table::preview(connection, request).await?;
                self.send(DatabaseQueryPayload::CellPreview {
                    column: request.column.clone(),
                    original_hash: request.original_hash.clone(),
                    total_bytes: preview.total_bytes,
                    truncated: preview.truncated,
                    is_null: preview.is_null,
                })
                .await?;
                let mut offset = 0;
                while offset < preview.text.len() {
                    let mut end = (offset + 16 * 1024).min(preview.text.len());
                    while !preview.text.is_char_boundary(end) {
                        end -= 1;
                    }
                    self.send(DatabaseQueryPayload::CellPreviewChunk {
                        text: preview.text[offset..end].into(),
                    })
                    .await?;
                    offset = end;
                }
                self.statements_completed = 1;
            }
        }
        Ok(())
    }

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
            .map_err(|_| pg_limit("无法编码查询结果"))?
            .len();
        if size > MAX_FRAME_BYTES || self.bytes + size > MAX_RESULT_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "PostgreSQL 查询结果超过批次或累计字节预算，会话已关闭",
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

    async fn transaction(
        &mut self,
        connection: &mut PgConnection,
        session: &PostgresSession,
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
                    .map_err(db_error)?;
            }
            DatabaseTransactionAction::Commit => {
                sqlx::query("COMMIT")
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?;
            }
            DatabaseTransactionAction::Rollback => {
                sqlx::query("ROLLBACK")
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?;
            }
            DatabaseTransactionAction::SetAutoCommit | DatabaseTransactionAction::SetManual => {}
        };
        let mut status = session.transaction.write();
        status.mode = match action {
            DatabaseTransactionAction::SetManual => DatabaseTransactionMode::Manual,
            DatabaseTransactionAction::SetAutoCommit => DatabaseTransactionMode::AutoCommit,
            _ => status.mode,
        };
        status.state = match action {
            DatabaseTransactionAction::Begin => DatabaseTransactionState::Active,
            DatabaseTransactionAction::Commit
            | DatabaseTransactionAction::Rollback
            | DatabaseTransactionAction::SetAutoCommit
            | DatabaseTransactionAction::SetManual => DatabaseTransactionState::Idle,
        };
        self.statements_completed = 1;
        Ok(())
    }

    async fn execute(
        &mut self,
        connection: &mut PgConnection,
        session: &PostgresSession,
        plan: query_plan::QueryPlan,
    ) -> AppResult<()> {
        self.requires_confirmation = plan.implicit_commit;
        self.send(DatabaseQueryPayload::Started).await?;
        for (index, sql) in plan.statements.into_iter().enumerate() {
            self.result_set = index as u32;
            if session.transaction.read().mode == DatabaseTransactionMode::Manual
                && session.transaction.read().state != DatabaseTransactionState::Active
            {
                sqlx::query("BEGIN")
                    .execute(&mut *connection)
                    .await
                    .map_err(db_error)?;
                session.transaction.write().state = DatabaseTransactionState::Active;
            }
            self.statement(connection, session, sql).await?;
        }
        self.window(true).await
    }

    async fn statement(
        &mut self,
        connection: &mut PgConnection,
        session: &PostgresSession,
        sql: String,
    ) -> AppResult<()> {
        let statement = connection
            .prepare(sqlx::AssertSqlSafe(sql).into_sql_str())
            .await
            .map_err(db_error)?;
        let columns: Vec<_> = statement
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
        let mut batch = Vec::new();
        let mut batch_bytes = 0usize;
        let mut count = 0u32;
        while let Some(item) = rows.try_next().await.map_err(db_error)? {
            let row = match item {
                sqlx::Either::Left(result) => {
                    affected = affected.saturating_add(result.rows_affected());
                    continue;
                }
                sqlx::Either::Right(row) => row,
            };
            if self.rows >= MAX_QUERY_ROWS {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "结果已达到 10000 行上限，会话已关闭",
                ));
            }
            let values = query_values::postgres_row(&row)?;
            let size = serde_json::to_vec(&values)
                .map_err(|_| pg_limit("无法编码结果行"))?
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
            count += 1;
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
        let status = *session.transaction.read();
        session.transaction.write().state = if status.mode == DatabaseTransactionMode::Manual
            && status.state == DatabaseTransactionState::Active
        {
            DatabaseTransactionState::Active
        } else {
            DatabaseTransactionState::Idle
        };
        self.statements_completed += 1;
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
}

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
