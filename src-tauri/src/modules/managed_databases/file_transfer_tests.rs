use super::*;
use crate::infrastructure::{
    database::Persistence, managed_database_repository::ManagedDatabaseRepository,
    protection::TestDataProtector,
};
use crate::tasks::TaskRegistry;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{Semaphore, oneshot};

#[test]
fn file_progress_transfers_only_the_matching_subscription_and_preserves_terminal_state() {
    let id = uuid::Uuid::new_v4().to_string();
    let state = Arc::new(Mutex::new(FileProgress {
        owner: "main".into(),
        task_id: id.clone(),
        subscription_id: id.clone(),
        sink: Some(Arc::new(|_| false)),
        latest: None,
    }));
    let sink = state.clone();
    let cancellation = CancellationToken::new();
    let reporter = Reporter::new(
        id.clone(),
        cancellation.clone(),
        Arc::new(move |frame| FileProgress::publish(&sink, frame)),
    );
    let token = uuid::Uuid::new_v4().to_string();
    assert!(state.lock().detach("other", &id, &id).is_err());
    assert!(state.lock().detach("main", &token, &id).is_err());
    assert!(
        state
            .lock()
            .attach("main", &id, token.clone(), Arc::new(|_| true))
            .is_err()
    );
    state.lock().detach("main", &id, &id).unwrap();
    reporter.report(
        DatabaseFileTaskPhase::Executing,
        |p| p.statements_completed = 1000,
        None,
        None,
        false,
    );
    assert!(!cancellation.is_cancelled());
    let delivered = Arc::new(AtomicU32::new(0));
    let count = delivered.clone();
    let frame = state
        .lock()
        .attach(
            "main",
            &id,
            token.clone(),
            Arc::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                true
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(frame.statements_completed, 1000);
    assert!(state.lock().detach("main", &id, &id).is_err());
    reporter.report(
        DatabaseFileTaskPhase::Completed,
        |p| p.statements_completed += 1,
        Some(DatabaseFileTaskOutcome::Completed),
        None,
        true,
    );
    assert!(FileProgress::publish(&state, frame));
    let latest = state
        .lock()
        .attach(
            "main",
            &id,
            uuid::Uuid::new_v4().to_string(),
            Arc::new(|_| false),
        )
        .unwrap()
        .unwrap();
    assert!(latest.terminal);
    assert_eq!(latest.statements_completed, 1001);
    assert_eq!(delivered.load(Ordering::SeqCst), 1);
    assert!(state.lock().sink.is_none());
    assert!(!cancellation.is_cancelled());
}

#[test]
fn failed_file_receiver_still_cancels_unless_it_detached_during_send() {
    for detach in [false, true] {
        let id = uuid::Uuid::new_v4().to_string();
        let state = Arc::new(Mutex::new(FileProgress {
            owner: "main".into(),
            task_id: id.clone(),
            subscription_id: id.clone(),
            ..FileProgress::default()
        }));
        let receiver = Arc::downgrade(&state);
        state.lock().sink = Some(Arc::new(move |frame| {
            if detach {
                receiver
                    .upgrade()
                    .unwrap()
                    .lock()
                    .detach("main", &frame.task_id, &frame.task_id)
                    .unwrap();
            }
            false
        }));
        let cancellation = CancellationToken::new();
        let reporter = Reporter::new(
            id,
            cancellation.clone(),
            Arc::new(move |frame| FileProgress::publish(&state, frame)),
        );
        reporter.report(
            DatabaseFileTaskPhase::Executing,
            |p| p.statements_completed = 1000,
            None,
            None,
            false,
        );
        assert_eq!(cancellation.is_cancelled(), !detach);
    }
}

#[test]
fn text_decoder_preserves_split_utf8_and_utf16_code_points() {
    let mut utf8 = TextDecoder::new(TextEncoding::Utf8);
    assert_eq!(utf8.feed(&[0xe4, 0xb8], false).expect("partial UTF-8"), "");
    assert_eq!(utf8.feed(&[0xad], false).expect("complete UTF-8"), "中");
    assert_eq!(utf8.feed(&[], true).expect("UTF-8 eof"), "");

    let mut utf16 = TextDecoder::new(TextEncoding::Utf16Le);
    assert_eq!(
        utf16
            .feed(&[0x41, 0x00, 0x3d], false)
            .expect("partial UTF-16"),
        "A"
    );
    assert_eq!(
        utf16
            .feed(&[0xd8, 0x00, 0xde], false)
            .expect("surrogate pair"),
        "😀"
    );
    assert_eq!(utf16.feed(&[], true).expect("UTF-16 eof"), "");

    let mut invalid = TextDecoder::new(TextEncoding::Utf16Be);
    assert!(invalid.feed(&[0xdc, 0x00], false).is_err());
}

#[tokio::test]
async fn sqlite_export_import_roundtrips_native_values_and_import_failure_rolls_back() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source_path = directory.path().join("source.sqlite");
    let source_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&source_path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .expect("create SQLite export source");
    sqlx::raw_sql("CREATE TABLE parent(id INTEGER PRIMARY KEY, title TEXT NOT NULL); CREATE TABLE payloads(id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent(id), text_value TEXT, real_value REAL, blob_value BLOB); CREATE UNIQUE INDEX payload_text_unique ON payloads(text_value); CREATE VIEW payload_view AS SELECT id,text_value FROM payloads; INSERT INTO parent VALUES (7,'parent'); INSERT INTO payloads VALUES (11,7,'中文; $1',12.5,X'0001FF');")
        .execute(&source_pool).await.expect("seed SQLite source");
    source_pool.close().await;
    let target_path = directory.path().join("target.sqlite");
    let target_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&target_path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .expect("create SQLite import target");
    target_pool.close().await;

    let persistence = Persistence::for_test(
        &directory.path().join("app.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let mut connection_ids = Vec::new();
    for (name, path) in [
        ("SQLite export source", source_path.clone()),
        ("SQLite import target", target_path.clone()),
    ] {
        let selection = service
            .0
            .sqlite
            .authorize_path("main", path)
            .expect("authorize selected file");
        let mut config = super::super::domain::config();
        config.name = name.into();
        config.engine = DatabaseEngine::Sqlite;
        config.host.clear();
        config.port = 0;
        config.username.clear();
        config.sqlite_file_token = Some(selection.token);
        config.sqlite_file_name = Some(selection.file_name);
        let connection = service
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
            .expect("save SQLite file connection");
        service
            .connect("main", &connection.id)
            .await
            .expect("connect SQLite file");
        connection_ids.push((
            connection.id,
            connection
                .config
                .sqlite_file_name
                .expect("SQLite file name"),
        ));
    }

    let export_path = directory.path().join("roundtrip.sql");
    let (sink, receiver) = terminal_sink();
    let export_id = service
        .start_export_path(
            "main",
            &connection_ids[0].0,
            StartDatabaseExportRequest {
                connection_id: connection_ids[0].0.clone(),
                database: connection_ids[0].1.clone(),
                schema: None,
                table: None,
                include_structure: true,
                include_data: true,
            },
            export_path.clone(),
            sink,
        )
        .await
        .expect("start SQLite export");
    let exported = tokio::time::timeout(Duration::from_secs(20), receiver)
        .await
        .expect("SQLite export timeout")
        .expect("SQLite export terminal");
    assert_eq!(exported.task_id, export_id);
    assert_eq!(
        exported.outcome,
        Some(DatabaseFileTaskOutcome::Completed),
        "SQLite export failed: {:?}",
        exported.error
    );

    let (sink, receiver) = terminal_sink();
    let import_id = service
        .start_script_path(
            "main",
            &connection_ids[1].0,
            &connection_ids[1].1,
            export_path,
            sink,
        )
        .await
        .expect("start SQLite import");
    let imported = tokio::time::timeout(Duration::from_secs(20), receiver)
        .await
        .expect("SQLite import timeout")
        .expect("SQLite import terminal");
    assert_eq!(imported.task_id, import_id);
    assert_eq!(
        imported.outcome,
        Some(DatabaseFileTaskOutcome::Completed),
        "SQLite import failed: {:?}",
        imported.error
    );
    assert!(!imported.partial);
    let token = uuid::Uuid::new_v4().to_string();
    assert!(
        service
            .resume_file_progress("other", &import_id, token.clone(), |_| true)
            .is_err()
    );
    assert!(
        service
            .resume_file_progress("main", &export_id, token.clone(), |_| true)
            .is_err()
    );
    let recovered = service
        .resume_file_progress("main", &import_id, token, |_| true)
        .unwrap()
        .unwrap();
    assert_eq!(recovered.task_id, imported.task_id);
    assert_eq!(recovered.sequence, imported.sequence);
    assert_eq!(
        recovered.statements_completed,
        imported.statements_completed
    );
    assert!(recovered.terminal);

    let verify = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&target_path)
                .create_if_missing(false)
                .foreign_keys(true),
        )
        .await
        .expect("open imported database");
    let row = sqlx::query("SELECT id,parent_id,text_value,real_value,blob_value FROM payloads")
        .fetch_one(&verify)
        .await
        .expect("read imported row");
    assert_eq!(row.try_get::<i64, _>("id").expect("id"), 11);
    assert_eq!(row.try_get::<i64, _>("parent_id").expect("parent id"), 7);
    assert_eq!(
        row.try_get::<String, _>("text_value").expect("text"),
        "中文; $1"
    );
    assert_eq!(row.try_get::<f64, _>("real_value").expect("real"), 12.5);
    assert_eq!(
        row.try_get::<Vec<u8>, _>("blob_value").expect("blob"),
        [0, 1, 255]
    );
    let view_text: String = sqlx::query_scalar("SELECT text_value FROM payload_view WHERE id=11")
        .fetch_one(&verify)
        .await
        .expect("imported view");
    assert_eq!(view_text, "中文; $1");

    let failing_path = directory.path().join("failing.sql");
    std::fs::write(
        &failing_path,
        "CREATE TABLE rolled_back(id INTEGER); INSERT INTO missing_table VALUES (1);",
    )
    .expect("write failing import");
    let (sink, receiver) = terminal_sink();
    let failed_id = service
        .start_script_path(
            "main",
            &connection_ids[1].0,
            &connection_ids[1].1,
            failing_path,
            sink,
        )
        .await
        .expect("start failing SQLite import");
    let failed = tokio::time::timeout(Duration::from_secs(20), receiver)
        .await
        .expect("failing SQLite import timeout")
        .expect("failing import terminal");
    assert_eq!(failed.task_id, failed_id);
    assert_eq!(failed.outcome, Some(DatabaseFileTaskOutcome::Failed));
    assert!(
        !failed.partial,
        "transactional SQLite import should be fully rolled back"
    );
    let rolled_back: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='rolled_back'",
    )
    .fetch_one(&verify)
    .await
    .expect("verify failed import rollback");
    assert_eq!(rolled_back, 0);
    verify.close().await;

    for (id, _) in &connection_ids {
        service
            .close("main", id)
            .await
            .expect("close SQLite file connection");
    }
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}

fn terminal_sink() -> (
    impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    oneshot::Receiver<DatabaseFileTaskFrame>,
) {
    let (sender, receiver) = oneshot::channel();
    let sender = Arc::new(StdMutex::new(Some(sender)));
    (
        move |frame| {
            if frame.terminal {
                sender
                    .lock()
                    .expect("terminal sender mutex")
                    .take()
                    .is_none_or(|sender| sender.send(frame).is_ok())
            } else {
                true
            }
        },
        receiver,
    )
}

fn write_utf16le(path: &Path, sql: &str) {
    let mut bytes = vec![0xff, 0xfe];
    for unit in sql.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write UTF-16 SQL file");
}

async fn setup() -> (
    tempfile::TempDir,
    Persistence,
    ManagedDatabaseService,
    String,
) {
    let port: u16 = std::env::var("MYSQL_TEST_PORT")
        .expect("isolated MYSQL_TEST_PORT")
        .parse()
        .expect("port");
    let directory = tempfile::tempdir().expect("temporary persistence");
    let persistence =
        Persistence::for_test(&directory.path().join("p7.db"), Arc::new(TestDataProtector)).await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let mut config = super::super::domain::config();
    config.port = port;
    config.username = "toolbox_file_writer".into();
    config.connect_timeout_seconds = 15;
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
        .expect("save isolated connection");
    service
        .connect("main", &view.id)
        .await
        .expect("connect isolated MySQL");
    (directory, persistence, service, view.id)
}

async fn finish(persistence: Persistence, service: &ManagedDatabaseService) {
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17/16 from the P9 fixture"]
async fn postgres_file_export_reimports_structure_and_native_values_across_databases() {
    let port: u16 = std::env::var("POSTGRES_TEST_PORT")
        .expect("isolated PostgreSQL port")
        .parse()
        .expect("fixture port");
    let password = std::env::var("POSTGRES_TEST_PASSWORD").expect("isolated password");
    let certificate = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            std::env::var("POSTGRES_TEST_CA_PEM_B64").expect("fixture CA"),
        )
        .expect("base64 fixture CA"),
    )
    .expect("PEM certificate");
    let directory = tempfile::tempdir().expect("temporary persistence");
    let persistence = Persistence::for_test(
        &directory.path().join("p9-file.db"),
        Arc::new(TestDataProtector),
    )
    .await;
    let blocking = Arc::new(Semaphore::new(4));
    let service = ManagedDatabaseService::with_blocking_slots(
        ManagedDatabaseRepository::new(&persistence, blocking.clone()),
        TaskRegistry::default(),
        blocking,
    );
    let mut config = super::super::domain::config();
    config.name = "P9 PostgreSQL file roundtrip".into();
    config.engine = DatabaseEngine::PostgreSql;
    config.postgres_database = Some("toolbox_p9".into());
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
                config,
                password: DatabasePasswordChange::Replace(password),
            },
        )
        .await
        .expect("save PostgreSQL connection");
    service
        .connect("main", &view.id)
        .await
        .expect("connect isolated PostgreSQL");

    let schema = format!("p9_file_{}", uuid::Uuid::new_v4().simple());
    let table = "roundtrip_values";
    let parent = service
        .connected_postgres("main", &view.id)
        .expect("connected PostgreSQL service");
    let mut source = parent.pool.acquire().await.expect("source connection");
    let schema_identifier = super::super::postgres_schema::quote(&schema).expect("safe schema");
    let table_identifier = super::super::postgres_schema::quote(table).expect("safe table");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE SCHEMA {schema_identifier}; CREATE TABLE {schema_identifier}.{table_identifier}(id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,note TEXT NOT NULL,amount NUMERIC(18,4),active BOOLEAN NOT NULL DEFAULT true,raw_value BYTEA,payload JSONB)"
    )))
    .execute(&mut *source)
    .await
    .expect("create roundtrip source table");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {schema_identifier}.{table_identifier} OVERRIDING SYSTEM VALUE VALUES ($1,$2,$3::numeric,true,$4,$5::jsonb)"
    )))
    .bind(1_i64)
    .bind("中文; dollar $1")
    .bind("12.3400")
    .bind(vec![0x00_u8, 0x01, 0xff])
    .bind(r#"{"kind":"roundtrip; $1"}"#)
    .execute(&mut *source)
    .await
    .expect("insert roundtrip source row");
    drop(source);

    let export_path = directory.path().join("postgres-roundtrip.sql");
    let (sink, receiver) = terminal_sink();
    let export_id = service
        .start_export_path(
            "main",
            &view.id,
            StartDatabaseExportRequest {
                connection_id: view.id.clone(),
                database: "toolbox_p9".into(),
                schema: Some(schema.clone()),
                table: Some(table.into()),
                include_structure: true,
                include_data: true,
            },
            export_path.clone(),
            sink,
        )
        .await
        .expect("start PostgreSQL export");
    let exported = tokio::time::timeout(Duration::from_secs(30), receiver)
        .await
        .expect("PostgreSQL export task timeout")
        .expect("PostgreSQL export terminal frame");
    assert_eq!(exported.task_id, export_id);
    assert_eq!(
        exported.outcome,
        Some(DatabaseFileTaskOutcome::Completed),
        "PostgreSQL export error: {:?}",
        exported.error
    );

    let (sink, receiver) = terminal_sink();
    let import_id = service
        .start_script_path("main", &view.id, "toolbox_p9_other", export_path, sink)
        .await
        .expect("start PostgreSQL import");
    let imported = tokio::time::timeout(Duration::from_secs(30), receiver)
        .await
        .expect("PostgreSQL import task timeout")
        .expect("PostgreSQL import terminal frame");
    assert_eq!(imported.task_id, import_id);
    assert_eq!(
        imported.outcome,
        Some(DatabaseFileTaskOutcome::Completed),
        "PostgreSQL import error: {:?}",
        imported.error
    );

    let mut options = parent
        .pool
        .connect_options()
        .as_ref()
        .clone()
        .database("toolbox_p9_other");
    options = options.disable_statement_logging();
    let mut target = PgConnection::connect_with(&options)
        .await
        .expect("connect isolated target database");
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT id,note,amount::text AS amount_text,active,raw_value,payload::text AS payload_text,column_default FROM {schema_identifier}.{table_identifier} CROSS JOIN information_schema.columns WHERE table_schema=$1 AND table_name=$2 AND column_name='active' LIMIT 1"
    )))
    .bind(&schema)
    .bind(table)
    .fetch_one(&mut target)
    .await
    .expect("read restored PostgreSQL row");
    assert_eq!(row.try_get::<i64, _>("id").expect("id"), 1);
    assert_eq!(
        row.try_get::<String, _>("note").expect("note"),
        "中文; dollar $1"
    );
    assert_eq!(
        row.try_get::<String, _>("amount_text").expect("amount"),
        "12.3400"
    );
    assert!(row.try_get::<bool, _>("active").expect("active"));
    assert_eq!(
        row.try_get::<Vec<u8>, _>("raw_value")
            .expect("binary value"),
        [0x00, 0x01, 0xff]
    );
    let payload: String = row.try_get("payload_text").expect("JSON payload");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&payload).expect("parse JSON"),
        serde_json::json!({"kind":"roundtrip; $1"})
    );
    let default: Option<String> = row.try_get("column_default").expect("column default");
    assert_eq!(default.as_deref(), Some("true"));
    let next_id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {schema_identifier}.{table_identifier}(note) VALUES ('after import') RETURNING id"
    )))
    .fetch_one(&mut target)
    .await
    .expect("restored identity sequence");
    assert_eq!(next_id, 2);
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema_identifier} CASCADE"
    )))
    .execute(&mut target)
    .await;
    drop(target);
    let mut source = parent
        .pool
        .acquire()
        .await
        .expect("source cleanup connection");
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema_identifier} CASCADE"
    )))
    .execute(&mut *source)
    .await;
    drop(source);
    finish(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17/16 from the P9 fixture"]
async fn postgres_table_operations_preview_and_apply_create_alter_copy_rename_and_drop() {
    let port: u16 = std::env::var("POSTGRES_TEST_PORT")
        .expect("isolated PostgreSQL port")
        .parse()
        .expect("fixture port");
    let password = std::env::var("POSTGRES_TEST_PASSWORD").expect("isolated password");
    let certificate = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            std::env::var("POSTGRES_TEST_CA_PEM_B64").expect("fixture CA"),
        )
        .expect("base64 fixture CA"),
    )
    .expect("PEM certificate");
    let directory = tempfile::tempdir().expect("temporary persistence");
    let persistence = Persistence::for_test(
        &directory.path().join("p9-schema.db"),
        Arc::new(TestDataProtector),
    )
    .await;
    let blocking = Arc::new(Semaphore::new(4));
    let service = ManagedDatabaseService::with_blocking_slots(
        ManagedDatabaseRepository::new(&persistence, blocking.clone()),
        TaskRegistry::default(),
        blocking,
    );
    let mut config = super::super::domain::config();
    config.name = "P9 PostgreSQL table operations".into();
    config.engine = DatabaseEngine::PostgreSql;
    config.postgres_database = Some("toolbox_p9".into());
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
                config,
                password: DatabasePasswordChange::Replace(password),
            },
        )
        .await
        .expect("save PostgreSQL connection");
    service
        .connect("main", &view.id)
        .await
        .expect("connect isolated PostgreSQL");

    let schema = format!("p9_ddl_{}", uuid::Uuid::new_v4().simple());
    let table = "records".to_owned();
    let copied = "records_copy".to_owned();
    let renamed = "records_renamed".to_owned();
    let connection = service
        .connected_postgres("main", &view.id)
        .expect("connected PostgreSQL service");
    let schema_identifier = super::super::postgres_schema::quote(&schema).expect("safe schema");
    let mut raw = connection.pool.acquire().await.expect("schema connection");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE SCHEMA {schema_identifier}"
    )))
    .execute(&mut *raw)
    .await
    .expect("create isolated schema");
    drop(raw);

    let design = DatabaseTableDesign {
        engine: "PostgreSQL".into(),
        character_set: String::new(),
        collation: String::new(),
        comment: "P9 schema test".into(),
        columns: vec![
            DatabaseTableColumnDesign {
                source_name: None,
                name: "id".into(),
                data_type: "bigint".into(),
                enum_values: Vec::new(),
                length: None,
                scale: None,
                unsigned: false,
                nullable: false,
                auto_increment: true,
                primary_key_order: Some(1),
                default: DatabaseTableDefault::None,
                comment: String::new(),
                generated_expression: None,
                generated_stored: false,
            },
            DatabaseTableColumnDesign {
                source_name: None,
                name: "note".into(),
                data_type: "text".into(),
                enum_values: Vec::new(),
                length: None,
                scale: None,
                unsigned: false,
                nullable: true,
                auto_increment: false,
                primary_key_order: None,
                default: DatabaseTableDefault::None,
                comment: String::new(),
                generated_expression: None,
                generated_stored: false,
            },
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
    };
    let create = DatabaseTableOperation::Create {
        database: "toolbox_p9".into(),
        table: table.clone(),
        design,
    };
    let preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: create.clone(),
            },
        )
        .await
        .expect("preview PostgreSQL table create");
    assert!(
        preview
            .sql
            .iter()
            .any(|statement| statement.contains("CREATE TABLE"))
    );
    let stale = service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: create.clone(),
                confirmation_token: "0".repeat(64),
            },
        )
        .await
        .expect_err("stale preview token must not create a table");
    assert_eq!(stale.code, "database.schema_changed");
    let created = service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: create,
                confirmation_token: preview.confirmation_token,
            },
        )
        .await
        .expect("create PostgreSQL table");
    assert!(created.complete);

    let target = format!(
        "{schema_identifier}.{}",
        super::super::postgres_schema::quote(&table).expect("safe table")
    );
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {target}(note) VALUES ($1)"
    )))
    .bind("copy me")
    .execute(&connection.pool)
    .await
    .expect("insert source row");
    let source_schema = service
        .load_table_schema(
            "main",
            LoadDatabaseTableSchemaRequest {
                connection_id: view.id.clone(),
                database: "toolbox_p9".into(),
                schema: Some(schema.clone()),
                table: table.clone(),
            },
        )
        .await
        .expect("load PostgreSQL source schema");

    let mut altered_design = source_schema.design.clone();
    altered_design.comment = "P9 altered schema".into();
    altered_design.columns.push(DatabaseTableColumnDesign {
        source_name: None,
        name: "tag".into(),
        data_type: "varchar".into(),
        enum_values: Vec::new(),
        length: Some(24),
        scale: None,
        unsigned: false,
        nullable: true,
        auto_increment: false,
        primary_key_order: None,
        default: DatabaseTableDefault::None,
        comment: "new column".into(),
        generated_expression: None,
        generated_stored: false,
    });
    let alter = DatabaseTableOperation::Alter {
        database: "toolbox_p9".into(),
        table: table.clone(),
        expected_schema_hash: source_schema.schema_hash,
        design: altered_design,
    };
    let alter_preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: alter.clone(),
            },
        )
        .await
        .expect("preview PostgreSQL table alter");
    service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: alter,
                confirmation_token: alter_preview.confirmation_token,
            },
        )
        .await
        .expect("alter PostgreSQL table");

    let copy = DatabaseTableOperation::Copy {
        database: "toolbox_p9".into(),
        source_table: table.clone(),
        target_table: copied.clone(),
        expected_schema_hash: service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some(schema.clone()),
                    table: table.clone(),
                },
            )
            .await
            .expect("reload altered source schema")
            .schema_hash,
        copy_data: true,
    };
    let copy_preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: copy.clone(),
            },
        )
        .await
        .expect("preview PostgreSQL table copy");
    let copied_result = service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: copy,
                confirmation_token: copy_preview.confirmation_token,
            },
        )
        .await
        .expect("copy PostgreSQL table with data");
    assert_eq!(copied_result.copied_rows.as_deref(), Some("1"));
    let copied_target = format!(
        "{schema_identifier}.{}",
        super::super::postgres_schema::quote(&copied).expect("safe copied table")
    );
    let next_id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {copied_target}(note) VALUES ('after copy') RETURNING id"
    )))
    .fetch_one(&connection.pool)
    .await
    .expect("copied identity sequence");
    assert_eq!(next_id, 2);

    let copied_schema = service
        .load_table_schema(
            "main",
            LoadDatabaseTableSchemaRequest {
                connection_id: view.id.clone(),
                database: "toolbox_p9".into(),
                schema: Some(schema.clone()),
                table: copied.clone(),
            },
        )
        .await
        .expect("load copied schema");
    let rename = DatabaseTableOperation::Rename {
        database: "toolbox_p9".into(),
        table: copied,
        new_table: renamed.clone(),
        expected_schema_hash: copied_schema.schema_hash,
    };
    let rename_preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: rename.clone(),
            },
        )
        .await
        .expect("preview PostgreSQL rename");
    service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: view.id.clone(),
                schema: Some(schema.clone()),
                operation: rename,
                confirmation_token: rename_preview.confirmation_token,
            },
        )
        .await
        .expect("rename PostgreSQL table");

    for target_table in [&table, &renamed] {
        let loaded = service
            .load_table_schema(
                "main",
                LoadDatabaseTableSchemaRequest {
                    connection_id: view.id.clone(),
                    database: "toolbox_p9".into(),
                    schema: Some(schema.clone()),
                    table: target_table.clone(),
                },
            )
            .await
            .expect("load table before drop");
        let drop = DatabaseTableOperation::Drop {
            database: "toolbox_p9".into(),
            table: target_table.clone(),
            expected_schema_hash: loaded.schema_hash,
        };
        let drop_preview = service
            .preview_table_operation(
                "main",
                DatabaseTableOperationRequest {
                    connection_id: view.id.clone(),
                    schema: Some(schema.clone()),
                    operation: drop.clone(),
                },
            )
            .await
            .expect("preview PostgreSQL drop");
        service
            .execute_table_operation(
                "main",
                ExecuteDatabaseTableOperationRequest {
                    connection_id: view.id.clone(),
                    schema: Some(schema.clone()),
                    operation: drop,
                    confirmation_token: drop_preview.confirmation_token,
                },
            )
            .await
            .expect("drop PostgreSQL table");
    }
    let mut raw = connection
        .pool
        .acquire()
        .await
        .expect("schema cleanup connection");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA {schema_identifier} CASCADE"
    )))
    .execute(&mut *raw)
    .await
    .expect("drop isolated schema");
    drop(raw);
    finish(persistence, &service).await;
}

async fn run_script(
    service: &ManagedDatabaseService,
    connection_id: &str,
    path: PathBuf,
) -> DatabaseFileTaskFrame {
    let (sink, receiver) = terminal_sink();
    let id = service
        .start_script_path("main", connection_id, "toolbox_p7", path, sink)
        .await
        .expect("start isolated SQL file");
    let frame = tokio::time::timeout(Duration::from_secs(20), receiver)
        .await
        .expect("SQL file task terminal timeout")
        .expect("terminal frame");
    assert_eq!(frame.task_id, id);
    frame
}

async fn assert_table_exists(
    service: &ManagedDatabaseService,
    connection_id: &str,
    table: &str,
) -> bool {
    let connection = service
        .connected("main", connection_id)
        .expect("connected service");
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY 'toolbox_p7' AND BINARY TABLE_NAME=BINARY ?",
    )
    .bind(table)
    .fetch_one(&connection.pool)
    .await
    .expect("check table")
        > 0
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_file_writer on toolbox_p7"]
async fn sql_file_import_export_roundtrip_preserves_encoding_null_decimal_and_binary() {
    let (directory, persistence, service, connection_id) = setup().await;
    let table = format!("file_values_{}", uuid::Uuid::new_v4().simple());
    let input = directory.path().join("roundtrip-utf16.sql");
    write_utf16le(
        &input,
        &format!(
            "CREATE TABLE {table}(id INT PRIMARY KEY, note VARCHAR(80), amount DECIMAL(18,4), raw_value VARBINARY(8), nullable_value TEXT NULL) ENGINE=InnoDB;\nINSERT INTO {table} VALUES(1,'中文; value',12.3400,X'0001FF',NULL);\n"
        ),
    );
    let imported = run_script(&service, &connection_id, input).await;
    assert_eq!(imported.outcome, Some(DatabaseFileTaskOutcome::Completed));
    assert!(assert_table_exists(&service, &connection_id, &table).await);

    let export_path = directory.path().join("roundtrip.sql");
    let request = StartDatabaseExportRequest {
        connection_id: connection_id.clone(),
        database: "toolbox_p7".into(),
        schema: None,
        table: Some(table.clone()),
        include_structure: true,
        include_data: true,
    };
    let (sink, receiver) = terminal_sink();
    let export_id = service
        .start_export_path("main", &connection_id, request, export_path.clone(), sink)
        .await
        .expect("start export");
    let exported = tokio::time::timeout(Duration::from_secs(20), receiver)
        .await
        .expect("export task terminal timeout")
        .expect("export terminal frame");
    assert_eq!(exported.task_id, export_id);
    assert_eq!(exported.outcome, Some(DatabaseFileTaskOutcome::Completed));
    assert!(export_path.is_file());

    let drop_path = directory.path().join("drop.sql");
    std::fs::write(&drop_path, format!("DROP TABLE {table};")).expect("write drop script");
    let dropped = run_script(&service, &connection_id, drop_path).await;
    assert_eq!(dropped.outcome, Some(DatabaseFileTaskOutcome::Completed));
    assert!(!assert_table_exists(&service, &connection_id, &table).await);

    let restored = run_script(&service, &connection_id, export_path).await;
    assert_eq!(restored.outcome, Some(DatabaseFileTaskOutcome::Completed));
    let connection = service
        .connected("main", &connection_id)
        .expect("connected service");
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT note, CAST(amount AS CHAR) AS amount_text, raw_value, nullable_value IS NULL AS is_null FROM toolbox_p7.{table} WHERE id=1")))
        .fetch_one(&connection.pool)
        .await
        .expect("restored row");
    assert_eq!(
        row.try_get::<String, _>("note").expect("note"),
        "中文; value"
    );
    assert_eq!(
        row.try_get::<String, _>("amount_text").expect("amount"),
        "12.3400"
    );
    assert_eq!(
        row.try_get::<Vec<u8>, _>("raw_value")
            .expect("binary value"),
        [0x00, 0x01, 0xff]
    );
    assert_ne!(row.try_get::<i64, _>("is_null").expect("nullable value"), 0);
    finish(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_file_writer on toolbox_p7"]
async fn sql_file_preflight_rejects_client_commands_before_any_statement_executes() {
    let (directory, persistence, service, connection_id) = setup().await;
    let table = format!("preflight_{}", uuid::Uuid::new_v4().simple());
    let script = directory.path().join("unsupported.sql");
    std::fs::write(
        &script,
        format!("CREATE TABLE {table}(id INT PRIMARY KEY);\nDELIMITER $$\nCREATE PROCEDURE unsupported() BEGIN SELECT 1; END$$\n"),
    )
    .expect("write script");
    let frame = run_script(&service, &connection_id, script).await;
    assert_eq!(frame.outcome, Some(DatabaseFileTaskOutcome::Failed));
    assert_eq!(frame.statements_completed, 0);
    assert!(!assert_table_exists(&service, &connection_id, &table).await);
    finish(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_file_writer on toolbox_p7"]
async fn sql_file_failure_reports_prior_committed_statements_and_cancel_kills_server_thread() {
    let (directory, persistence, service, connection_id) = setup().await;
    let partial_table = format!("partial_{}", uuid::Uuid::new_v4().simple());
    let partial_script = directory.path().join("partial.sql");
    std::fs::write(
        &partial_script,
        format!("CREATE TABLE {partial_table}(id INT PRIMARY KEY); INSERT INTO {partial_table} VALUES(1); INSERT INTO missing_file_target VALUES(1);"),
    )
    .expect("write partial script");
    let partial = run_script(&service, &connection_id, partial_script).await;
    assert_eq!(partial.outcome, Some(DatabaseFileTaskOutcome::Failed));
    assert_eq!(partial.statements_completed, 2);
    assert!(partial.partial);
    assert!(assert_table_exists(&service, &connection_id, &partial_table).await);

    let cancel_script = directory.path().join("cancel.sql");
    let marker = format!("toolbox-p7-cancel-{}", uuid::Uuid::new_v4().simple());
    std::fs::write(&cancel_script, format!("SELECT /* {marker} */ SLEEP(30);"))
        .expect("write cancellation script");
    let (sink, receiver) = terminal_sink();
    let task_id = service
        .start_script_path("main", &connection_id, "toolbox_p7", cancel_script, sink)
        .await
        .expect("start cancellable task");
    let connection = service
        .connected("main", &connection_id)
        .expect("connection");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID<>CONNECTION_ID() AND INFO LIKE ?",
            )
            .bind(format!("%{marker}%"))
            .fetch_one(&connection.pool)
            .await
            .expect("check active statement");
            if active > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("long statement did not start");
    service
        .cancel_database_file_task("main", &task_id)
        .await
        .expect("cancel waits for server termination");
    let cancelled = tokio::time::timeout(Duration::from_secs(5), receiver)
        .await
        .expect("cancel terminal timeout")
        .expect("cancel terminal frame");
    assert_eq!(cancelled.outcome, Some(DatabaseFileTaskOutcome::Cancelled));
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID<>CONNECTION_ID() AND INFO LIKE ?")
            .bind(format!("%{marker}%"))
            .fetch_one(&connection.pool)
            .await
            .expect("verify server thread ended");
    assert_eq!(remaining, 0);
    finish(persistence, &service).await;
}
