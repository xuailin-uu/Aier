use super::*;
use crate::infrastructure::{
    database::Persistence, managed_database_repository::ManagedDatabaseRepository,
    protection::TestDataProtector,
};
use crate::tasks::TaskRegistry;

async fn setup() -> (
    tempfile::TempDir,
    Persistence,
    ManagedDatabaseService,
    String,
) {
    setup_as("toolbox_reader").await
}
async fn setup_as(
    username: &str,
) -> (
    tempfile::TempDir,
    Persistence,
    ManagedDatabaseService,
    String,
) {
    let port: u16 = std::env::var("MYSQL_TEST_PORT")
        .expect("isolated port")
        .parse()
        .expect("port");
    let directory = tempfile::tempdir().expect("temp");
    let persistence =
        Persistence::for_test(&directory.path().join("p2.db"), Arc::new(TestDataProtector)).await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let mut config = super::super::domain::config();
    config.port = port;
    config.username = username.into();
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
    service
        .connect("main", &view.id)
        .await
        .expect("real mysql connect");
    (directory, persistence, service, view.id)
}
async fn session(
    service: &ManagedDatabaseService,
    id: &str,
    database: Option<&str>,
) -> DatabaseSessionView {
    let view = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: id.into(),
                tab_id: uuid::Uuid::new_v4().to_string(),
                database: database.map(str::to_owned),
            },
        )
        .await
        .expect("open");
    let owned = service
        .0
        .queries
        .sessions
        .read()
        .get(&view.id)
        .cloned()
        .expect("registered");
    owned.ready.cancelled().await;
    owned
        .result
        .read()
        .as_ref()
        .expect("ready result")
        .as_ref()
        .expect("connected");
    view
}
fn request(id: &str, sql: &str, timeout_seconds: u32) -> StartDatabaseQueryRequest {
    StartDatabaseQueryRequest {
        session_id: id.into(),
        operation_id: uuid::Uuid::new_v4().to_string(),
        sql: sql.into(),
        timeout_seconds,
        allow_implicit_commit: false,
    }
}
async fn query(
    service: &ManagedDatabaseService,
    session: &DatabaseSessionView,
    sql: &str,
    ack: bool,
    seconds: u32,
) -> Vec<DatabaseQueryFrame> {
    let frames = Arc::new(Mutex::new(Vec::new()));
    let output = frames.clone();
    let terminal = Arc::new(Notify::new());
    let done = terminal.clone();
    let client = service.clone();
    service
        .start_query("main", request(&session.id, sql, seconds), move |frame| {
            let is_terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            if ack && !is_terminal {
                client
                    .ack_query("main", &frame.task_id, frame.sequence)
                    .expect("ack");
            }
            output.lock().push(frame);
            if is_terminal {
                done.notify_one();
            }
            true
        })
        .expect("start");
    tokio::time::timeout(
        Duration::from_secs(u64::from(seconds) + 2),
        terminal.notified(),
    )
    .await
    .expect("terminal");
    let output = std::mem::take(&mut *frames.lock());
    // Also prove the worker released its task, not only emitted terminal.
    if let Some(frame) = output.last() {
        service
            .cancel_query("main", &frame.task_id)
            .await
            .expect("terminal barrier");
    }
    output
}
fn outcome(frames: &[DatabaseQueryFrame]) -> DatabaseQueryOutcome {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal { outcome, .. } => *outcome,
        _ => panic!("missing terminal"),
    }
}
async fn cleanup(persistence: Persistence, service: &ManagedDatabaseService) {
    service.shutdown();
    service.wait_for_shutdown().await;
    assert!(service.0.queries.sessions.read().is_empty());
    assert!(service.0.queries.tasks.read().is_empty());
    assert_eq!(service.0.physical_slots.available_permits(), 16);
    assert_eq!(service.0.queries.frames.available_permits(), 8);
    assert_eq!(service.0.queries.slots.available_permits(), 4);
    persistence.close().await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_readonly_types_multi_results_and_empty_columns() {
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, Some("toolbox_p2")).await;
    let frames = query(&service, &tab, "SELECT * FROM value_types; SELECT 1 AS empty_column WHERE FALSE; SELECT 'a;b' AS semi, 'O''Reilly' AS quote", true, 10).await;
    assert_eq!(
        outcome(&frames),
        DatabaseQueryOutcome::Completed,
        "{frames:?}"
    );
    let values = frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => rows.first(),
            _ => None,
        })
        .expect("row");
    assert!(
        matches!(&values[0], DatabaseValue::Integer { value } if value == "18446744073709551615")
    );
    assert!(
        matches!(&values[1], DatabaseValue::Integer { value } if value == "-9223372036854775808")
    );
    assert!(
        matches!(&values[2], DatabaseValue::Decimal { value } if value == "12345678901234567890123456789012345.123456789012345678901234567890")
    );
    assert!(matches!(&values[3], DatabaseValue::Null));
    assert!(matches!(&values[4], DatabaseValue::Temporal { value, .. } if value == "0000-00-00"));
    assert!(
        matches!(&values[5], DatabaseValue::Temporal { value, .. } if value == "2024-02-29 12:30:45.123456")
    );
    assert!(
        matches!(&values[6], DatabaseValue::Temporal { value, .. } if value == "-51:04:05.123456")
    );
    assert!(
        matches!(&values[7], DatabaseValue::Temporal { zone: Some(zone), .. } if zone == "UTC")
    );
    assert!(
        matches!(&values[8], DatabaseValue::Binary { base64, bytes:3, truncated:false } if base64 == "AAH/")
    );
    assert!(matches!(&values[9], DatabaseValue::Text { value, .. } if value == "中文 O'Reilly"));
    assert!(
        matches!(&values[10], DatabaseValue::Json { value, .. } if value.contains("18446744073709551615"))
    );
    assert!(matches!(
        &values[11],
        DatabaseValue::Binary { bytes: 8, .. }
    ));
    assert!(frames.iter().any(|frame| frame.result_set_index == 1 && matches!(&frame.payload, DatabaseQueryPayload::Columns { columns } if columns.len()==1 && columns[0].name == "empty_column")));
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.sequence as usize, index + 1);
    }
    assert_eq!(
        frames
            .iter()
            .filter(|frame| matches!(frame.payload, DatabaseQueryPayload::ResultEnd { .. }))
            .count(),
        3
    );
    let semantics = query(
        &service,
        &tab,
        r"SELECT 'a\n' AS escaped_value, 'a' || 'b' AS original_or, 'a_b' LIKE 'a\_b' AS original_like",
        true,
        10,
    )
    .await;
    assert_eq!(
        outcome(&semantics),
        DatabaseQueryOutcome::Completed,
        "{semantics:?}"
    );
    let values = semantics
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => rows.first(),
            _ => None,
        })
        .expect("semantics");
    assert!(matches!(&values[0], DatabaseValue::Text {value,..} if value == "a\n"));
    assert!(matches!(&values[1], DatabaseValue::Integer {value} if value == "0"));
    assert!(matches!(&values[2], DatabaseValue::Integer {value} if value == "1"));
    // No selected database is valid for expressions and fully qualified names.
    let no_database = session(&service, &id, None).await;
    let frames = query(
        &service,
        &no_database,
        "SELECT DATABASE(), 1; SELECT n FROM toolbox_p2.numbers LIMIT 1",
        true,
        10,
    )
    .await;
    assert_eq!(outcome(&frames), DatabaseQueryOutcome::Completed);
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_metadata_and_readonly_rejection() {
    let (_dir, persistence, service, id) = setup().await;
    for (kind, table, expected) in [
        (DatabaseObjectKind::Tables, None, "child"),
        (
            DatabaseObjectKind::Columns,
            Some("value_types"),
            "exact_value",
        ),
        (DatabaseObjectKind::Indexes, Some("value_types"), "PRIMARY"),
        (
            DatabaseObjectKind::ForeignKeys,
            Some("child"),
            "child_parent_fk",
        ),
    ] {
        let page = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: id.clone(),
                    database: "toolbox_p2".into(),
                    schema: None,
                    table: table.map(str::to_owned),
                    kind,
                    offset: 0,
                },
            )
            .await
            .expect("metadata");
        assert!(
            page.objects.iter().any(|object| object.name == expected),
            "{page:?}"
        );
    }
    let page = service
        .load_objects(
            "main",
            LoadDatabaseObjectsRequest {
                connection_id: id.clone(),
                database: "toolbox_p2".into(),
                schema: None,
                table: None,
                kind: DatabaseObjectKind::Tables,
                offset: 0,
            },
        )
        .await
        .expect("first page");
    assert_eq!(page.objects.len(), 200);
    assert!(page.has_more);
    let next = service
        .load_objects(
            "main",
            LoadDatabaseObjectsRequest {
                connection_id: id.clone(),
                database: "toolbox_p2".into(),
                schema: None,
                table: None,
                kind: DatabaseObjectKind::Tables,
                offset: 200,
            },
        )
        .await
        .expect("next page");
    assert!(
        next.objects
            .iter()
            .any(|object| object.name == "value_types")
    );
    assert!(!next.has_more);
    for sql in [
        "SELECT 1; COMMIT; DELETE FROM numbers",
        "SELECT 1 INTO @escaped",
        "CREATE TABLE write_attempt(id INT)",
    ] {
        let tab = session(&service, &id, Some("toolbox_p2")).await;
        let frames = query(&service, &tab, sql, true, 10).await;
        assert_eq!(outcome(&frames), DatabaseQueryOutcome::Failed);
        assert!(matches!(
            &frames.last().expect("terminal").payload,
            DatabaseQueryPayload::Terminal {
                session_closed: false,
                ..
            }
        ));
        service
            .close_session("main", &tab.id)
            .await
            .expect("release rejected query session");
    }
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_limits_truncation_and_large_packet() {
    let (_dir, persistence, service, id) = setup().await;
    for sql in [
        "SELECT n FROM numbers",
        "SELECT REPEAT('x',2097153) AS too_large",
        "SELECT REPEAT('x',16000) FROM numbers LIMIT 1500",
        &format!(
            "SELECT {}",
            (0..257)
                .map(|n| format!("{n} AS c{n}"))
                .collect::<Vec<_>>()
                .join(",")
        ),
    ] {
        let tab = session(&service, &id, Some("toolbox_p2")).await;
        let frames = query(&service, &tab, sql, true, 10).await;
        assert_eq!(
            outcome(&frames),
            DatabaseQueryOutcome::Truncated,
            "{frames:?}"
        );
        for (index, frame) in frames.iter().enumerate() {
            assert_eq!(frame.sequence as usize, index + 1);
            assert!(serde_json::to_vec(frame).expect("frame").len() <= MAX_FRAME_BYTES);
        }
        let rows: usize = frames
            .iter()
            .map(|frame| match &frame.payload {
                DatabaseQueryPayload::Rows { rows } => rows.len(),
                _ => 0,
            })
            .sum();
        assert!(rows <= MAX_QUERY_ROWS);
        assert!(
            matches!(&frames.last().expect("terminal").payload, DatabaseQueryPayload::Terminal {rows: reported,..} if *reported as usize == rows)
        );
        assert_eq!(service.0.physical_slots.available_permits(), 15);
    }
    let tab = session(&service, &id, Some("toolbox_p2")).await;
    let frames = query(
        &service,
        &tab,
        "SELECT REPEAT('中',10000) AS preview",
        true,
        10,
    )
    .await;
    assert_eq!(outcome(&frames), DatabaseQueryOutcome::Completed);
    assert!(frames.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::Rows {rows} if matches!(&rows[0][0], DatabaseValue::Text {value,truncated:true} if value.len() <= MAX_CELL_BYTES))));
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_backpressure_disconnect_timeout_and_cancel() {
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, Some("toolbox_p2")).await;
    let frames = query(&service, &tab, "SELECT n FROM numbers", false, 10).await;
    assert_eq!(
        frames.len(),
        3,
        "only two unacknowledged data frames plus terminal"
    );
    assert!(
        matches!(&frames.last().expect("terminal").payload, DatabaseQueryPayload::Terminal {error:Some(error),..} if error.code=="database.consumer_disconnected")
    );
    let slow = session(&service, &id, None).await;
    let start = Instant::now();
    let slow_frames = query(&service, &slow, "SELECT SLEEP(20)", false, 30).await;
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "consumer deadline must interrupt a pending server row"
    );
    assert!(
        matches!(&slow_frames.last().expect("terminal").payload, DatabaseQueryPayload::Terminal {error:Some(error),..} if error.code=="database.consumer_disconnected")
    );
    let tab = session(&service, &id, None).await;
    let frames = query(&service, &tab, "SELECT SLEEP(3)", true, 1).await;
    assert!(
        matches!(&frames.last().expect("terminal").payload, DatabaseQueryPayload::Terminal {error:Some(error),..} if error.code=="database.timeout")
    );
    let tab = session(&service, &id, None).await;
    let task = service
        .start_query("main", request(&tab.id, "SELECT SLEEP(10)", 20), |_| true)
        .expect("start");
    assert_eq!(
        service
            .cancel_query("other", &task)
            .await
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    assert_eq!(
        service
            .ack_query("other", &task, 1)
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    service
        .cancel_query("main", &task)
        .await
        .expect("cancel barrier");
    assert!(service.0.queries.tasks.read().is_empty());
    assert!(service.0.queries.sessions.read().is_empty());
    assert_eq!(service.0.physical_slots.available_permits(), 15);
    let tab = session(&service, &id, None).await;
    let task = service
        .start_query("main", request(&tab.id, "SELECT 1", 10), |_| false)
        .expect("start disconnected sink");
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if !service.0.queries.tasks.read().contains_key(&task) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("disconnect releases");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_session_budget_owner_idempotence_and_close() {
    let (_dir, persistence, service, id) = setup().await;
    let first = session(&service, &id, None).await;
    let duplicate = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: id.clone(),
                tab_id: first.tab_id.clone(),
                database: None,
            },
        )
        .await
        .expect("idempotent");
    assert_eq!(first.id, duplicate.id);
    assert_eq!(
        service
            .close_session("other", &first.id)
            .await
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    let _second = session(&service, &id, None).await;
    let _third = session(&service, &id, None).await;
    assert_eq!(
        service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: None
                }
            )
            .await
            .expect_err("limit")
            .code,
        "database.limit_exceeded"
    );
    let operation = uuid::Uuid::new_v4().to_string();
    let task = service
        .start_query(
            "main",
            StartDatabaseQueryRequest {
                operation_id: operation.clone(),
                ..request(&first.id, "SELECT SLEEP(10)", 20)
            },
            |_| true,
        )
        .expect("start");
    let duplicate = service
        .start_query(
            "main",
            StartDatabaseQueryRequest {
                operation_id: operation,
                ..request(&first.id, "SELECT SLEEP(10)", 20)
            },
            |_| true,
        )
        .expect("same operation");
    assert_eq!(task, duplicate);
    assert_eq!(
        service
            .start_query("main", request(&first.id, "SELECT 1", 20), |_| true)
            .expect_err("busy")
            .code,
        "database.busy"
    );
    service
        .close("main", &id)
        .await
        .expect("close waits every child");
    assert!(service.0.queries.sessions.read().is_empty());
    assert!(service.0.queries.tasks.read().is_empty());
    assert_eq!(service.0.physical_slots.available_permits(), 16);
    service
        .close_session("main", &first.id)
        .await
        .expect("idempotent close");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_global_eight_sessions_four_queries_and_release() {
    let (_dir, persistence, service, first_id) = setup().await;
    let mut tabs = Vec::new();
    for _ in 0..8 {
        tabs.push(session(&service, &first_id, None).await);
    }
    assert_eq!(
        service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: first_id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: None
                }
            )
            .await
            .expect_err("global session cap")
            .code,
        "database.limit_exceeded"
    );
    assert_eq!(service.0.physical_slots.available_permits(), 7);
    let mut tasks = Vec::new();
    for tab in tabs.iter().take(4) {
        let client = service.clone();
        tasks.push(
            service
                .start_query(
                    "main",
                    request(&tab.id, "SELECT SLEEP(20)", 25),
                    move |frame| {
                        if !matches!(frame.payload, DatabaseQueryPayload::Terminal { .. }) {
                            client
                                .ack_query("main", &frame.task_id, frame.sequence)
                                .expect("ack");
                        }
                        true
                    },
                )
                .expect("query slot"),
        );
    }
    assert_eq!(
        service
            .start_query("main", request(&tabs[4].id, "SELECT 1", 10), |_| true)
            .expect_err("global query cap")
            .code,
        "database.busy"
    );
    for result in
        futures::future::join_all(tasks.iter().map(|task| service.cancel_query("main", task))).await
    {
        result.expect("parallel cancellation");
    }
    assert_eq!(service.0.queries.slots.available_permits(), 4);
    assert_eq!(service.0.physical_slots.available_permits(), 11);
    assert_eq!(service.0.queries.sessions.read().len(), 4);
    let frames = query(&service, &tabs[4], "SELECT 1", true, 10).await;
    assert_eq!(outcome(&frames), DatabaseQueryOutcome::Completed);
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_stop_ends_server_execution_before_success() {
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, None).await;
    let frames = query(&service, &tab, "SELECT CONNECTION_ID()", true, 10).await;
    let server_id: u64 = frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => match rows.first()?.first()? {
                DatabaseValue::Integer { value } => value.parse().ok(),
                _ => None,
            },
            _ => None,
        })
        .expect("server id");
    let client = service.clone();
    let task = service
        .start_query(
            "main",
            request(&tab.id, "SELECT SLEEP(20)", 25),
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
    let metadata = service
        .0
        .connections
        .read()
        .get(&id)
        .cloned()
        .expect("metadata");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let running: i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=? AND INFO LIKE 'SELECT SLEEP%'").bind(server_id).fetch_one(&metadata.pool).await.expect("processlist");
        if running == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "server query did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    service
        .cancel_query("main", &task)
        .await
        .expect("stop barrier");
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=?")
            .bind(server_id)
            .fetch_one(&metadata.pool)
            .await
            .expect("server barrier");
    assert_eq!(
        remaining, 0,
        "client socket release must also terminate remote execution"
    );
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT"]
async fn managed_database_real_identity_guard_and_unconfirmed_stop_are_failures() {
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, None).await;
    let frames = query(&service, &tab, "SELECT CONNECTION_ID()", true, 10).await;
    let server_id: u32 = frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => match rows.first()?.first()? {
                DatabaseValue::Integer { value } => value.parse().ok(),
                _ => None,
            },
            _ => None,
        })
        .expect("server id");
    let owned = service
        .0
        .queries
        .sessions
        .read()
        .get(&tab.id)
        .cloned()
        .expect("session");
    let parent = service
        .0
        .connections
        .read()
        .get(&id)
        .cloned()
        .expect("parent");
    let actual_uuid: String = sqlx::query_scalar("SELECT @@server_uuid")
        .fetch_one(&parent.pool)
        .await
        .expect("identity");
    for server_uuid in [
        uuid::Uuid::nil(),
        uuid::Uuid::parse_str(&actual_uuid).expect("uuid"),
    ] {
        let wrong = ServerIdentity {
            thread_id: server_id,
            server_uuid,
            lock_name: zeroize::Zeroizing::new(format!("unowned:{}", uuid::Uuid::new_v4())),
        };
        assert_eq!(
            termination::terminate_remote(&service.0, &owned, &wrong)
                .await
                .expect_err("no foreign kill")
                .code,
            "database.cancel_unconfirmed"
        );
    }
    let frames = query(&service, &tab, "SELECT CONNECTION_ID()", true, 10).await;
    assert_eq!(
        outcome(&frames),
        DatabaseQueryOutcome::Completed,
        "identity guard must leave the live session alone"
    );
    let gate = parent
        .metadata_slot
        .acquire()
        .await
        .expect("block control path");
    let client = service.clone();
    let task = service
        .start_query(
            "main",
            request(&tab.id, "SELECT SLEEP(20)", 25),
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
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let running:i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=? AND INFO LIKE 'SELECT SLEEP%'").bind(server_id).fetch_one(&parent.pool).await.expect("running");
        if running == 1 {
            break;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        service
            .cancel_query("main", &task)
            .await
            .expect_err("no false stop success")
            .code,
        "database.cancel_unconfirmed"
    );
    assert_eq!(
        service
            .cancel_query("main", &task)
            .await
            .expect_err("completed error retained")
            .code,
        "database.cancel_unconfirmed"
    );
    assert_eq!(
        service
            .close_session("main", &tab.id)
            .await
            .expect_err("unknown server status retained")
            .code,
        "database.cancel_unconfirmed"
    );
    drop(gate);
    parent.finished.cancelled().await;
    assert!(service.0.queries.tasks.read().is_empty());
    assert_eq!(service.0.physical_slots.available_permits(), 16);
    assert_eq!(service.0.queries.failed_stops.lock().len(), 1);
    // Test-only independent cleanup, explicitly restricted to this disposable
    // instance and the exact thread created above. The failure must not orphan it.
    let port = std::env::var("MYSQL_TEST_PORT")
        .expect("port")
        .parse()
        .expect("port");
    let mut control = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("toolbox_reader")
        .ssl_mode(MySqlSslMode::Disabled)
        .disable_statement_logging()
        .connect()
        .await
        .expect("fixture cleanup");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("KILL CONNECTION {server_id}")))
        .execute(&mut control)
        .await
        .expect("cleanup owned server query");
    control.close_hard().await.expect("close cleanup socket");
    cleanup(persistence, &service).await;
}

#[path = "transaction_tests.rs"]
mod transactions;

#[path = "table_tests.rs"]
mod tables;

#[tokio::test]
#[ignore = "requires task-owned MySQL fixture on 23481"]
async fn managed_database_object_views_and_functions_round_trip() {
    assert_eq!(std::env::var("MYSQL_TEST_PORT").expect("fixture"), "23481");
    let (_directory, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p3")).await;
    for sql in [
        "CREATE VIEW toolbox_p3.object_view AS SELECT 1 AS value;",
        "CREATE FUNCTION toolbox_p3.object_function(a INT) RETURNS INT DETERMINISTIC RETURN a + 1;",
    ] {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut request = request(&tab.id, sql, 10);
        request.allow_implicit_commit = true;
        let task = service
            .start_query("main", request, move |frame| sender.send(frame).is_ok())
            .expect("start object DDL");
        let mut frames = Vec::new();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(12), receiver.recv())
                .await
                .expect("frame timeout")
                .expect("frame");
            let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
            if !terminal {
                service
                    .ack_query("main", &task, frame.sequence)
                    .expect("ack");
            }
            frames.push(frame);
            if terminal {
                break;
            }
        }
        service
            .cancel_query("main", &task)
            .await
            .expect("release query");
        assert_eq!(
            outcome(&frames),
            DatabaseQueryOutcome::Completed,
            "{frames:?}"
        );
    }
    for (kind, expected, table) in [
        (DatabaseObjectKind::Views, "object_view", None),
        (DatabaseObjectKind::Functions, "object_function", None),
        (
            DatabaseObjectKind::Functions,
            "object_function",
            Some("object_function".to_owned()),
        ),
    ] {
        let page = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: id.clone(),
                    database: "toolbox_p3".into(),
                    schema: None,
                    table: table.clone(),
                    kind,
                    offset: 0,
                },
            )
            .await
            .expect("metadata");
        let object = page
            .objects
            .iter()
            .find(|object| object.name == expected)
            .expect("created object");
        if table.is_some() {
            assert!(object.details[0].contains("RETURNS int"));
        }
    }
    let tables = service
        .load_objects(
            "main",
            LoadDatabaseObjectsRequest {
                connection_id: id.clone(),
                database: "toolbox_p3".into(),
                schema: None,
                table: None,
                kind: DatabaseObjectKind::Tables,
                offset: 0,
            },
        )
        .await
        .expect("tables");
    assert!(
        !tables
            .objects
            .iter()
            .any(|object| object.name == "object_view")
    );
    let result = query(
        &service,
        &tab,
        "SELECT toolbox_p3.object_function(value) FROM toolbox_p3.object_view",
        true,
        10,
    )
    .await;
    assert_eq!(outcome(&result), DatabaseQueryOutcome::Completed);
    assert!(result.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::Rows { rows } if matches!(&rows[0][0], DatabaseValue::Integer { value } if value == "2"))));
    // Run DROP through the same confirmed query path used by the object menu.
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut request = request(
        &tab.id,
        "DROP FUNCTION toolbox_p3.object_function; DROP VIEW toolbox_p3.object_view;",
        10,
    );
    request.allow_implicit_commit = true;
    let task = service
        .start_query("main", request, move |frame| sender.send(frame).is_ok())
        .expect("drop objects");
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(12), receiver.recv())
            .await
            .expect("frame timeout")
            .expect("frame");
        if let DatabaseQueryPayload::Terminal { outcome, error, .. } = frame.payload {
            assert_eq!(outcome, DatabaseQueryOutcome::Completed, "{error:?}");
            break;
        }
        service
            .ack_query("main", &task, frame.sequence)
            .expect("ack");
    }
    service
        .cancel_query("main", &task)
        .await
        .expect("release drop");
    cleanup(persistence, &service).await;
}
