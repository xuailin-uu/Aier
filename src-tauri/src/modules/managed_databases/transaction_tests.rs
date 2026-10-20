use super::*;

async fn control(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    action: DatabaseTransactionAction,
) -> Vec<DatabaseQueryFrame> {
    let output = Arc::new(Mutex::new(Vec::new()));
    let frames = output.clone();
    let done = Arc::new(Notify::new());
    let terminal = done.clone();
    let client = service.clone();
    service
        .control_transaction(
            "main",
            ControlDatabaseTransactionRequest {
                session_id: tab.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                action,
            },
            move |frame| {
                let ended = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
                if !ended {
                    client
                        .ack_query("main", &frame.task_id, frame.sequence)
                        .expect("ack");
                }
                frames.lock().push(frame);
                if ended {
                    terminal.notify_one();
                }
                true
            },
        )
        .expect("control start");
    tokio::time::timeout(Duration::from_secs(8), done.notified())
        .await
        .expect("control terminal");
    let frames = std::mem::take(&mut *output.lock());
    service
        .cancel_query("main", &frames.last().expect("terminal").task_id)
        .await
        .expect("control barrier");
    frames
}
fn status(frames: &[DatabaseQueryFrame]) -> DatabaseTransactionStatus {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal { transaction, .. } => *transaction,
        _ => panic!("missing terminal"),
    }
}
fn error(frames: &[DatabaseQueryFrame]) -> &str {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal {
            error: Some(error), ..
        } => &error.code,
        _ => panic!("missing error {frames:?}"),
    }
}
fn integer(frames: &[DatabaseQueryFrame]) -> String {
    frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => rows
                .first()
                .and_then(|row| row.first())
                .and_then(|value| match value {
                    DatabaseValue::Integer { value } => Some(value.clone()),
                    _ => None,
                }),
            _ => None,
        })
        .expect("integer")
}
async fn count(service: &ManagedDatabaseService, tab: &DatabaseSessionView, id: i32) -> String {
    integer(
        &query(
            service,
            tab,
            &format!("SELECT COUNT(*) FROM toolbox_p3.transaction_values WHERE id={id}"),
            true,
            10,
        )
        .await,
    )
}
async fn ddl(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    sql: &str,
) -> Vec<DatabaseQueryFrame> {
    let output = Arc::new(Mutex::new(Vec::new()));
    let frames = output.clone();
    let done = Arc::new(Notify::new());
    let terminal = done.clone();
    let client = service.clone();
    let mut input = request(&tab.id, sql, 10);
    input.allow_implicit_commit = true;
    service
        .start_query("main", input, move |frame| {
            let ended = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            if !ended {
                client
                    .ack_query("main", &frame.task_id, frame.sequence)
                    .expect("ack");
            }
            frames.lock().push(frame);
            if ended {
                terminal.notify_one();
            }
            true
        })
        .expect("ddl start");
    tokio::time::timeout(Duration::from_secs(13), done.notified())
        .await
        .expect("ddl terminal");
    let frames = std::mem::take(&mut *output.lock());
    service
        .cancel_query("main", &frames.last().expect("terminal").task_id)
        .await
        .expect("ddl barrier");
    frames
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_manual_commit_rollback_and_independent_tabs() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let writer = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &writer,
        "DELETE FROM transaction_values WHERE id=3001",
        true,
        10,
    )
    .await;
    let before = integer(&query(&service, &writer, "SELECT CONNECTION_ID()", true, 10).await);
    let mode = control(&service, &writer, DatabaseTransactionAction::SetManual).await;
    assert_eq!(outcome(&mode), DatabaseQueryOutcome::Completed);
    assert_eq!(status(&mode).mode, DatabaseTransactionMode::Manual);
    let insert = query(
        &service,
        &writer,
        "INSERT INTO transaction_values VALUES(3001,7)",
        true,
        10,
    )
    .await;
    assert_eq!(
        outcome(&insert),
        DatabaseQueryOutcome::Completed,
        "{insert:?}"
    );
    assert_eq!(status(&insert).state, DatabaseTransactionState::Active);
    assert!(insert.iter().any(|f|matches!(&f.payload,DatabaseQueryPayload::ResultEnd{affected_rows,..} if affected_rows=="1")));
    assert_eq!(count(&service, &observer, 3001).await, "0");
    assert_eq!(count(&service, &writer, 3001).await, "1");
    assert_eq!(
        before,
        integer(&query(&service, &writer, "SELECT CONNECTION_ID()", true, 10).await)
    );
    let rolled = control(&service, &writer, DatabaseTransactionAction::Rollback).await;
    assert_eq!(status(&rolled).state, DatabaseTransactionState::Idle);
    assert_eq!(count(&service, &observer, 3001).await, "0");
    query(
        &service,
        &writer,
        "INSERT INTO transaction_values VALUES(3001,8)",
        true,
        10,
    )
    .await;
    let committed = control(&service, &writer, DatabaseTransactionAction::Commit).await;
    assert_eq!(status(&committed).mode, DatabaseTransactionMode::Manual);
    assert_eq!(status(&committed).state, DatabaseTransactionState::Idle);
    assert_eq!(count(&service, &observer, 3001).await, "1");
    assert_eq!(
        before,
        integer(&query(&service, &writer, "SELECT CONNECTION_ID()", true, 10).await)
    );
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_explicit_begin_and_mode_guards_preserve_changes() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id=3002",
        true,
        10,
    )
    .await;
    let begin = control(&service, &tab, DatabaseTransactionAction::Begin).await;
    assert_eq!(status(&begin).mode, DatabaseTransactionMode::AutoCommit);
    assert_eq!(status(&begin).state, DatabaseTransactionState::Active);
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3002,7)",
        true,
        10,
    )
    .await;
    for action in [
        DatabaseTransactionAction::Begin,
        DatabaseTransactionAction::SetAutoCommit,
        DatabaseTransactionAction::SetManual,
    ] {
        let rejected = control(&service, &tab, action).await;
        assert_eq!(error(&rejected), "database.transaction_active");
        assert_eq!(status(&rejected).state, DatabaseTransactionState::Active);
        assert_eq!(count(&service, &tab, 3002).await, "1");
    }
    assert_eq!(
        outcome(&control(&service, &tab, DatabaseTransactionAction::Commit).await),
        DatabaseQueryOutcome::Completed
    );
    assert_eq!(
        error(&control(&service, &tab, DatabaseTransactionAction::Rollback).await),
        "database.no_transaction"
    );
    assert_eq!(count(&service, &tab, 3002).await, "1");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_error_closes_and_rolls_back_uncommitted_only() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id IN(3003,3004)",
        true,
        10,
    )
    .await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3003,1)",
        true,
        10,
    )
    .await;
    control(&service, &tab, DatabaseTransactionAction::SetManual).await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3004,1)",
        true,
        10,
    )
    .await;
    let failed = query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3003,9)",
        true,
        10,
    )
    .await;
    assert_eq!(outcome(&failed), DatabaseQueryOutcome::Failed);
    assert_eq!(status(&failed).state, DatabaseTransactionState::Closed);
    assert_eq!(count(&service, &observer, 3003).await, "1");
    assert_eq!(count(&service, &observer, 3004).await, "0");
    assert!(service.session_status("main", &tab.id).is_err());
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_auto_commit_partial_batch_is_reported() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id IN(3005,3006)",
        true,
        10,
    )
    .await;
    let failed=query(&service,&tab,"INSERT INTO transaction_values VALUES(3005,1); INSERT INTO transaction_values VALUES(3005,2); INSERT INTO transaction_values VALUES(3006,3)",true,10).await;
    assert_eq!(outcome(&failed), DatabaseQueryOutcome::Failed);
    assert!(matches!(
        &failed.last().expect("terminal").payload,
        DatabaseQueryPayload::Terminal {
            statements_completed: 1,
            session_closed: true,
            ..
        }
    ));
    assert_eq!(count(&service, &observer, 3005).await, "1");
    assert_eq!(count(&service, &observer, 3006).await, "0");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_ddl_confirmation_and_actual_implicit_commit() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id=3007",
        true,
        10,
    )
    .await;
    control(&service, &tab, DatabaseTransactionAction::SetManual).await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3007,1)",
        true,
        10,
    )
    .await;
    let table = format!("ddl_{}", uuid::Uuid::new_v4().simple());
    let sql = format!("CREATE TABLE {table}(id INT PRIMARY KEY) ENGINE=InnoDB");
    let denied = query(&service, &tab, &sql, true, 10).await;
    assert_eq!(error(&denied), "database.implicit_commit_confirmation");
    assert_eq!(status(&denied).state, DatabaseTransactionState::Active);
    assert_eq!(count(&service, &observer, 3007).await, "0");
    let allowed = ddl(&service, &tab, &sql).await;
    assert_eq!(
        outcome(&allowed),
        DatabaseQueryOutcome::Completed,
        "{allowed:?}"
    );
    assert_eq!(status(&allowed).state, DatabaseTransactionState::Idle);
    assert!(matches!(
        &allowed.last().expect("terminal").payload,
        DatabaseQueryPayload::Terminal {
            implicit_commit: true,
            ..
        }
    ));
    assert_eq!(count(&service, &observer, 3007).await, "1");
    assert_eq!(
        error(&control(&service, &tab, DatabaseTransactionAction::Rollback).await),
        "database.no_transaction"
    );
    assert_eq!(
        outcome(&ddl(&service, &tab, &format!("DROP TABLE {table}")).await),
        DatabaseQueryOutcome::Completed
    );
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_close_idle_and_connection_shutdown_rollback() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id=3008",
        true,
        10,
    )
    .await;
    control(&service, &tab, DatabaseTransactionAction::Begin).await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3008,1)",
        true,
        10,
    )
    .await;
    service
        .close_session("main", &tab.id)
        .await
        .expect("idle rollback barrier");
    service
        .close_session("main", &tab.id)
        .await
        .expect("idempotent close");
    let next = session(&service, &id, Some("toolbox_p3")).await;
    assert_eq!(count(&service, &next, 3008).await, "0");
    control(&service, &next, DatabaseTransactionAction::Begin).await;
    query(
        &service,
        &next,
        "INSERT INTO transaction_values VALUES(3008,2)",
        true,
        10,
    )
    .await;
    service
        .close("main", &id)
        .await
        .expect("connection close rollback");
    service.connect("main", &id).await.expect("reconnect");
    let last = session(&service, &id, Some("toolbox_p3")).await;
    assert_eq!(count(&service, &last, 3008).await, "0");
    assert_eq!(
        service
            .session_status("main", &last.id)
            .expect("new session")
            .mode,
        DatabaseTransactionMode::AutoCommit
    );
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_cancel_running_query_rolls_back_and_respects_owner() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id=3009",
        true,
        10,
    )
    .await;
    control(&service, &tab, DatabaseTransactionAction::Begin).await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3009,1)",
        true,
        10,
    )
    .await;
    assert_eq!(
        service
            .session_status("other", &tab.id)
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    assert_eq!(
        service
            .control_transaction(
                "other",
                ControlDatabaseTransactionRequest {
                    session_id: tab.id.clone(),
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    action: DatabaseTransactionAction::Commit
                },
                |_| true
            )
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    let client = service.clone();
    let task = service
        .start_query(
            "main",
            request(&tab.id, "SELECT SLEEP(20)", 30),
            move |frame| {
                if !matches!(frame.payload, DatabaseQueryPayload::Terminal { .. }) {
                    client
                        .ack_query("main", &frame.task_id, frame.sequence)
                        .expect("ack");
                }
                true
            },
        )
        .expect("start");
    tokio::time::sleep(Duration::from_millis(100)).await;
    service
        .cancel_query("main", &task)
        .await
        .expect("cancel barrier");
    assert_eq!(count(&service, &observer, 3009).await, "0");
    assert_eq!(service.0.queries.slots.available_permits(), 4);
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_server_disconnect_does_not_replay_or_reuse() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    let observer = session(&service, &id, Some("toolbox_p3")).await;
    query(
        &service,
        &tab,
        "DELETE FROM transaction_values WHERE id=3010",
        true,
        10,
    )
    .await;
    control(&service, &tab, DatabaseTransactionAction::Begin).await;
    query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3010,1)",
        true,
        10,
    )
    .await;
    let thread_id: u32 = integer(&query(&service, &tab, "SELECT CONNECTION_ID()", true, 10).await)
        .parse()
        .expect("server id");
    let mut control = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(
            std::env::var("MYSQL_TEST_PORT")
                .expect("port")
                .parse()
                .expect("port"),
        )
        .username("toolbox_writer")
        .ssl_mode(MySqlSslMode::Disabled)
        .disable_statement_logging()
        .connect()
        .await
        .expect("isolated control");
    control
        .execute(sqlx::AssertSqlSafe(format!("KILL CONNECTION {thread_id}")).into_sql_str())
        .await
        .expect("disconnect own fixture session");
    let failed = query(
        &service,
        &tab,
        "INSERT INTO transaction_values VALUES(3010,2)",
        true,
        10,
    )
    .await;
    assert_eq!(outcome(&failed), DatabaseQueryOutcome::Failed, "{failed:?}");
    assert_eq!(status(&failed).state, DatabaseTransactionState::Closed);
    assert_eq!(error(&failed), "database.execution_unknown");
    assert!(service.session_status("main", &tab.id).is_err());
    assert_eq!(count(&service, &observer, 3010).await, "0");
    control.close().await.expect("control closed");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p3 writer"]
async fn managed_database_transactions_readonly_account_cannot_write_and_control_sql_cannot_escape()
{
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, Some("toolbox_p2")).await;
    let denied = query(
        &service,
        &tab,
        "INSERT INTO numbers VALUES(20000)",
        true,
        10,
    )
    .await;
    assert_eq!(error(&denied), "database.permission_denied");
    assert_eq!(status(&denied).state, DatabaseTransactionState::Closed);
    cleanup(persistence, &service).await;
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    control(&service, &tab, DatabaseTransactionAction::Begin).await;
    for sql in [
        "COMMIT",
        "SET autocommit=1",
        "START TRANSACTION",
        "SELECT RELEASE_ALL_LOCKS()",
        "SELECT 1 INTO @escaped",
        "DROP USER nobody",
    ] {
        let frames = query(&service, &tab, sql, true, 10).await;
        assert_eq!(
            outcome(&frames),
            DatabaseQueryOutcome::Failed,
            "{sql}: {frames:?}"
        );
        assert_eq!(status(&frames).state, DatabaseTransactionState::Active);
    }
    control(&service, &tab, DatabaseTransactionAction::Rollback).await;
    cleanup(persistence, &service).await;
}
