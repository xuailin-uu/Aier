use super::*;
use crate::{
    infrastructure::{
        database::Persistence, managed_database_repository::ManagedDatabaseRepository,
        protection::TestDataProtector,
    },
    modules::managed_databases::ManagedDatabaseService,
    modules::managed_databases::domain::{
        BrowseDatabaseTableRequest, DatabaseColumnEdit, DatabaseEditValue, DatabasePasswordChange,
        DatabaseQueryFrame, DatabaseQueryPayload, DatabaseRowChange, DatabaseTableColumnDesign,
        DatabaseTableDefault, DatabaseTableIndexColumn, DatabaseTableIndexDesign,
        DatabaseTableIndexKind, DatabaseTableOperation, DatabaseTableOperationRequest,
        ExecuteDatabaseTableOperationRequest, LoadDatabaseObjectsRequest,
        LoadDatabaseTableSchemaRequest, OpenDatabaseSessionRequest, SaveDatabaseConnectionRequest,
        SaveDatabaseTableRequest, StartDatabaseQueryRequest,
    },
    tasks::TaskRegistry,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

async fn collect_task_frames(
    service: &ManagedDatabaseService,
    task_id: &str,
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<DatabaseQueryFrame>,
) -> Vec<DatabaseQueryFrame> {
    let mut frames = Vec::new();
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
            .await
            .expect("database query frame timeout")
            .expect("database query frame channel closed");
        let terminal = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
        if !terminal {
            service
                .ack_query("main", task_id, frame.sequence)
                .expect("ack query frame");
        }
        frames.push(frame);
        if terminal {
            return frames;
        }
    }
}

#[tokio::test]
async fn sqlite_file_connection_authorizes_path_reads_metadata_and_honors_read_only_mode() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("catalog.sqlite");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .expect("create fixture database");
    sqlx::raw_sql(
        "CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT NOT NULL DEFAULT 'new', parent_id INTEGER REFERENCES parent(id)); CREATE UNIQUE INDEX items_label_unique ON items(label); CREATE VIEW item_view AS SELECT * FROM items;",
    )
    .execute(&pool)
    .await
    .expect("create SQLite fixture schema");
    let version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(&pool)
        .await
        .expect("SQLite version");
    let mut parts = version
        .split('.')
        .filter_map(|part| part.parse::<u32>().ok());
    let major = parts.next().unwrap_or_default();
    let minor = parts.next().unwrap_or_default();
    assert!((major, minor) >= (3, 46), "linked SQLite version {version}");
    pool.close().await;

    let persistence = Persistence::for_test(
        &directory.path().join("app.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let selection = service
        .0
        .sqlite
        .authorize_path("main", path.clone())
        .expect("authorize selected file");
    assert_eq!(
        selection.file_path,
        path.canonicalize()
            .expect("canonical path")
            .to_string_lossy()
    );
    let mut config = super::super::domain::config();
    config.name = "SQLite metadata fixture".into();
    config.engine = DatabaseEngine::Sqlite;
    config.host.clear();
    config.port = 0;
    config.username.clear();
    config.sqlite_file_token = Some(selection.token);
    config.sqlite_file_name = Some(selection.file_name.clone());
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
        .expect("save SQLite file connection");
    assert_eq!(
        view.sqlite_file_path.as_deref(),
        Some(selection.file_path.as_str())
    );
    let reloaded = service.list().await.expect("reload saved connection");
    assert_eq!(
        reloaded
            .iter()
            .find(|item| item.id == view.id)
            .expect("saved connection")
            .sqlite_file_path,
        view.sqlite_file_path
    );
    service
        .connect("main", &view.id)
        .await
        .expect("connect SQLite file");
    assert_eq!(
        service
            .databases("main", &view.id)
            .await
            .expect("file database"),
        [selection.file_name.clone()]
    );

    let tables = service
        .load_objects(
            "main",
            LoadDatabaseObjectsRequest {
                connection_id: view.id.clone(),
                database: selection.file_name.clone(),
                schema: None,
                table: None,
                kind: DatabaseObjectKind::Tables,
                offset: 0,
            },
        )
        .await
        .expect("load tables");
    assert_eq!(tables.total, Some(2));
    assert!(tables.objects.iter().any(|object| object.name == "items"));

    for (kind, expected) in [
        (DatabaseObjectKind::Views, "item_view"),
        (DatabaseObjectKind::Indexes, "items_label_unique"),
    ] {
        let request = LoadDatabaseObjectsRequest {
            connection_id: view.id.clone(),
            database: selection.file_name.clone(),
            schema: None,
            table: None,
            kind,
            offset: 0,
        };
        let page = service
            .load_objects("main", request.clone())
            .await
            .expect("database objects");
        assert_eq!(page.objects.len(), 1);
        assert_eq!(page.objects[0].name, expected);
        assert!(
            service
                .load_objects("another-window", request.clone())
                .await
                .is_err()
        );
        let mut beyond = request.clone();
        beyond.offset = 1;
        assert!(
            service
                .load_objects("main", beyond)
                .await
                .expect("next page")
                .objects
                .is_empty()
        );
        let mut invalid = request;
        invalid.offset = 100_001;
        assert!(service.load_objects("main", invalid).await.is_err());
    }
    let session = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: view.id.clone(),
                tab_id: uuid::Uuid::new_v4().to_string(),
                database: Some(selection.file_name.clone()),
            },
        )
        .await
        .expect("view session");
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task_id = service
        .browse_table(
            "main",
            BrowseDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: selection.file_name.clone(),
                schema: None,
                table: "item_view".into(),
                offset: 0,
                page_size: Some(20),
            },
            move |frame| sender.send(frame).is_ok(),
        )
        .expect("browse view");
    let frames = collect_task_frames(&service, &task_id, &mut receiver).await;
    assert!(frames.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::TableInfo { definition } if !definition.editable && definition.read_only_reason.as_deref() == Some("视图仅支持浏览"))));
    assert!(matches!(
        &frames.last().expect("terminal").payload,
        DatabaseQueryPayload::Terminal {
            outcome: super::super::domain::DatabaseQueryOutcome::Completed,
            ..
        }
    ));
    service
        .close_session("main", &session.id)
        .await
        .expect("release view session");

    for kind in [
        DatabaseObjectKind::Columns,
        DatabaseObjectKind::Indexes,
        DatabaseObjectKind::ForeignKeys,
    ] {
        let page = service
            .load_objects(
                "main",
                LoadDatabaseObjectsRequest {
                    connection_id: view.id.clone(),
                    database: selection.file_name.clone(),
                    schema: None,
                    table: Some("items".into()),
                    kind,
                    offset: 0,
                },
            )
            .await
            .expect("load SQLite table metadata");
        assert!(!page.objects.is_empty(), "{kind:?}");
    }

    let mut read_only = view.config;
    read_only.sqlite_read_only = true;
    service
        .save(
            "main",
            SaveDatabaseConnectionRequest {
                ssh_credentials: None,
                id: Some(view.id.clone()),
                config: read_only,
                password: DatabasePasswordChange::Clear,
            },
        )
        .await
        .expect("save read-only mode");
    service
        .connect("main", &view.id)
        .await
        .expect("reopen file read-only");
    let connection = service
        .connected_sqlite("main", &view.id)
        .expect("read-only connection");
    assert!(
        sqlx::query("CREATE TABLE forbidden_write(id INTEGER)")
            .execute(&connection.pool)
            .await
            .is_err()
    );
    service
        .close("main", &view.id)
        .await
        .expect("close SQLite connection");
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}

#[tokio::test]
async fn sqlite_query_tabs_stream_results_edit_rows_and_reject_stale_hashes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("query.sqlite");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .expect("create query fixture");
    sqlx::query("CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT NOT NULL); INSERT INTO items VALUES (1, 'initial');")
        .execute(&pool).await.expect("create and seed table");
    pool.close().await;
    let persistence = Persistence::for_test(
        &directory.path().join("app.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let selection = service
        .0
        .sqlite
        .authorize_path("main", path)
        .expect("authorize file");
    let mut config = super::super::domain::config();
    config.name = "SQLite query fixture".into();
    config.engine = DatabaseEngine::Sqlite;
    config.host.clear();
    config.port = 0;
    config.username.clear();
    config.sqlite_file_token = Some(selection.token);
    config.sqlite_file_name = Some(selection.file_name.clone());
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
        .expect("save file connection");
    service
        .connect("main", &connection.id)
        .await
        .expect("connect file");
    let session = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: connection.id.clone(),
                tab_id: uuid::Uuid::new_v4().to_string(),
                database: Some(selection.file_name.clone()),
            },
        )
        .await
        .expect("open SQLite query session");

    use super::super::domain::{
        ControlDatabaseTransactionRequest, DatabaseQueryOutcome, DatabaseTransactionAction,
        DatabaseTransactionMode, DatabaseTransactionState,
    };
    for (action, expected) in [
        (
            Some(DatabaseTransactionAction::Begin),
            DatabaseTransactionState::Active,
        ),
        (None, DatabaseTransactionState::Active),
        (
            Some(DatabaseTransactionAction::Rollback),
            DatabaseTransactionState::Idle,
        ),
    ] {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let operation_id = uuid::Uuid::new_v4().to_string();
        let task_id = if let Some(action) = action {
            service.control_transaction(
                "main",
                ControlDatabaseTransactionRequest {
                    session_id: session.id.clone(),
                    operation_id,
                    action,
                },
                move |frame| sender.send(frame).is_ok(),
            )
        } else {
            service.start_query(
                "main",
                StartDatabaseQueryRequest {
                    session_id: session.id.clone(),
                    operation_id,
                    sql: "INSERT INTO items VALUES (2, 'uncommitted')".into(),
                    timeout_seconds: 10,
                    allow_implicit_commit: false,
                },
                move |frame| sender.send(frame).is_ok(),
            )
        }
        .expect("operate on the original SQLite session");
        let frames = collect_task_frames(&service, &task_id, &mut receiver).await;
        assert!(matches!(&frames.last().expect("SQLite terminal").payload,
            DatabaseQueryPayload::Terminal { outcome: DatabaseQueryOutcome::Completed, transaction, .. }
                if transaction.state == expected && transaction.mode == DatabaseTransactionMode::AutoCommit));
        assert_eq!(
            service
                .session_status("main", &session.id)
                .expect("status")
                .state,
            expected
        );
    }

    // A successful rollback leaves the original single row.
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task_id = service
        .start_query(
            "main",
            StartDatabaseQueryRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                sql: "SELECT id,label FROM items".into(),
                timeout_seconds: 10,
                allow_implicit_commit: false,
            },
            move |frame| sender.send(frame).is_ok(),
        )
        .expect("start SQLite query");
    let query_frames = collect_task_frames(&service, &task_id, &mut receiver).await;
    assert!(query_frames.iter().any(
        |frame| matches!(&frame.payload, DatabaseQueryPayload::Rows { rows } if rows.len() == 1)
    ));
    assert!(matches!(
        &query_frames.last().expect("terminal frame").payload,
        DatabaseQueryPayload::Terminal {
            outcome: super::super::domain::DatabaseQueryOutcome::Completed,
            ..
        }
    ));

    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task_id = service
        .browse_table(
            "main",
            BrowseDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: selection.file_name.clone(),
                schema: None,
                table: "items".into(),
                offset: 0,
                page_size: None,
            },
            move |frame| sender.send(frame).is_ok(),
        )
        .expect("browse SQLite table");
    let browse_frames = collect_task_frames(&service, &task_id, &mut receiver).await;
    let definition = browse_frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::TableInfo { definition } => Some(definition.clone()),
            _ => None,
        })
        .expect("table definition");
    assert_eq!(definition.total_rows.as_deref(), Some("1"));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let page_task = service
        .browse_table(
            "main",
            BrowseDatabaseTableRequest {
                session_id: session.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: selection.file_name.clone(),
                schema: None,
                table: "items".into(),
                offset: 100_200,
                page_size: Some(200),
            },
            move |frame| sender.send(frame).is_ok(),
        )
        .expect("pagination is not limited to the first 100000 rows");
    let last_frames = collect_task_frames(&service, &page_task, &mut receiver).await;
    assert!(last_frames.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::TableInfo { definition } if definition.total_rows.as_deref() == Some("1"))));
    assert!(!last_frames.iter().any(
        |frame| matches!(&frame.payload, DatabaseQueryPayload::Rows { rows } if !rows.is_empty())
    ));
    assert!(last_frames.iter().any(|frame| matches!(
        &frame.payload,
        DatabaseQueryPayload::Terminal { error: None, .. }
    )));

    assert!(definition.editable);
    let row = browse_frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::Rows { rows } => rows.first().cloned(),
            _ => None,
        })
        .expect("table row");
    let original_hash = match row.last().expect("row hash") {
        super::super::domain::DatabaseValue::Text { value, .. } => value.clone(),
        _ => panic!("row hash is text"),
    };
    let update = SaveDatabaseTableRequest {
        session_id: session.id.clone(),
        operation_id: uuid::Uuid::new_v4().to_string(),
        database: selection.file_name.clone(),
        schema: None,
        table: "items".into(),
        schema_hash: definition.schema_hash.clone(),
        changes: vec![DatabaseRowChange::Update {
            original_key: vec![DatabaseColumnEdit {
                column: "id".into(),
                value: DatabaseEditValue::Scalar { value: "1".into() },
            }],
            original_hash: original_hash.clone(),
            values: vec![DatabaseColumnEdit {
                column: "label".into(),
                value: DatabaseEditValue::Scalar {
                    value: "updated".into(),
                },
            }],
        }],
    };
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task_id = service
        .save_table("main", update.clone(), move |frame| {
            sender.send(frame).is_ok()
        })
        .expect("save SQLite row");
    let save_frames = collect_task_frames(&service, &task_id, &mut receiver).await;
    assert!(save_frames.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::Terminal { table_save: Some(result), .. } if result.updated == 1 && result.committed)));
    let connection_handle = service
        .connected_sqlite("main", &connection.id)
        .expect("connected file");
    let saved: String = sqlx::query_scalar("SELECT label FROM items WHERE id=1")
        .fetch_one(&connection_handle.pool)
        .await
        .expect("read updated row");
    assert_eq!(saved, "updated");

    sqlx::query("UPDATE items SET label='changed elsewhere' WHERE id=1")
        .execute(&connection_handle.pool)
        .await
        .expect("make stale draft");
    let stale = SaveDatabaseTableRequest {
        operation_id: uuid::Uuid::new_v4().to_string(),
        changes: vec![DatabaseRowChange::Update {
            original_key: vec![DatabaseColumnEdit {
                column: "id".into(),
                value: DatabaseEditValue::Scalar { value: "1".into() },
            }],
            original_hash,
            values: vec![DatabaseColumnEdit {
                column: "label".into(),
                value: DatabaseEditValue::Scalar {
                    value: "must not win".into(),
                },
            }],
        }],
        ..update
    };
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task_id = service
        .save_table("main", stale, move |frame| sender.send(frame).is_ok())
        .expect("start stale save");
    let stale_frames = collect_task_frames(&service, &task_id, &mut receiver).await;
    assert!(stale_frames.iter().any(|frame| matches!(&frame.payload, DatabaseQueryPayload::Terminal { error: Some(error), .. } if error.code == "database.conflict")));
    let final_value: String = sqlx::query_scalar("SELECT label FROM items WHERE id=1")
        .fetch_one(&connection_handle.pool)
        .await
        .expect("verify stale save did not write");
    assert_eq!(final_value, "changed elsewhere");
    service
        .close_session("main", &session.id)
        .await
        .expect("close query session");
    service
        .close_session("main", &session.id)
        .await
        .expect("closing an already closed query is idempotent");
    assert_eq!(
        service
            .session_status("main", &session.id)
            .expect_err("closed session status")
            .code,
        "database.stale_session"
    );
    service
        .close("main", &connection.id)
        .await
        .expect("close file connection");
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}

#[tokio::test]
async fn sqlite_table_rebuild_preserves_data_views_triggers_and_rolls_back_index_failures() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("schema.sqlite");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .expect("create schema fixture");
    sqlx::raw_sql("CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT NOT NULL, parent_id INTEGER REFERENCES parent(id)); CREATE UNIQUE INDEX items_label_unique ON items(label); CREATE TABLE audit(item_id INTEGER NOT NULL); CREATE TRIGGER items_audit AFTER UPDATE ON items BEGIN INSERT INTO audit(item_id) VALUES (NEW.id); END; CREATE VIEW item_labels AS SELECT id,label FROM items; INSERT INTO parent VALUES(1); INSERT INTO items VALUES(1,'one',1),(2,'two',1);")
        .execute(&pool).await.expect("create and seed schema fixture");
    pool.close().await;

    let persistence = Persistence::for_test(
        &directory.path().join("app.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let selection = service
        .0
        .sqlite
        .authorize_path("main", path.clone())
        .expect("authorize schema file");
    let mut config = super::super::domain::config();
    config.name = "SQLite schema fixture".into();
    config.engine = DatabaseEngine::Sqlite;
    config.host.clear();
    config.port = 0;
    config.username.clear();
    config.sqlite_file_token = Some(selection.token);
    config.sqlite_file_name = Some(selection.file_name.clone());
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
        .expect("save schema connection");
    service
        .connect("main", &connection.id)
        .await
        .expect("connect schema file");
    let idle_session = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: connection.id.clone(),
                tab_id: uuid::Uuid::new_v4().to_string(),
                database: Some(selection.file_name.clone()),
            },
        )
        .await
        .expect("keep query tab open while altering table");
    let guard = service
        .reserve_database_schema_change(&connection.id, &selection.file_name)
        .expect("idle query tab does not block schema changes");
    assert!(
        service
            .reserve_database_schema_change(&connection.id, &selection.file_name)
            .is_err()
    );
    drop(guard);
    assert!(!idle_session.id.is_empty());

    let loaded = service
        .load_table_schema(
            "main",
            LoadDatabaseTableSchemaRequest {
                connection_id: connection.id.clone(),
                database: selection.file_name.clone(),
                schema: None,
                table: "items".into(),
            },
        )
        .await
        .expect("load SQLite schema");
    assert_eq!(loaded.design.foreign_keys.len(), 1);
    assert_eq!(
        loaded
            .design
            .indexes
            .iter()
            .find(|index| index.name == "items_label_unique")
            .expect("unique index")
            .kind,
        DatabaseTableIndexKind::Unique
    );
    let mut desired = loaded.design.clone();
    desired.columns.push(DatabaseTableColumnDesign {
        source_name: None,
        name: "note".into(),
        data_type: "TEXT".into(),
        enum_values: vec![],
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
    });
    let alter = DatabaseTableOperation::Alter {
        database: selection.file_name.clone(),
        table: "items".into(),
        expected_schema_hash: loaded.schema_hash.clone(),
        design: desired.clone(),
    };
    let preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: connection.id.clone(),
                schema: None,
                operation: alter.clone(),
            },
        )
        .await
        .expect("preview SQLite table rebuild");
    assert!(
        preview
            .sql
            .iter()
            .any(|sql| sql.contains("items_label_unique"))
    );
    let result = service
        .execute_table_operation(
            "main",
            ExecuteDatabaseTableOperationRequest {
                connection_id: connection.id.clone(),
                schema: None,
                operation: alter,
                confirmation_token: preview.confirmation_token,
            },
        )
        .await
        .expect("execute SQLite table rebuild");
    assert_eq!(result.copied_rows.as_deref(), Some("2"));

    let verify = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(false)
                .foreign_keys(true),
        )
        .await
        .expect("open verification connection");
    let labels: Vec<String> = sqlx::query_scalar("SELECT label FROM item_labels ORDER BY id")
        .fetch_all(&verify)
        .await
        .expect("preserved view");
    assert_eq!(labels, ["one", "two"]);
    let notes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items WHERE note IS NULL")
        .fetch_one(&verify)
        .await
        .expect("preserved rows");
    assert_eq!(notes, 2);
    sqlx::query("UPDATE items SET label=label WHERE id=1")
        .execute(&verify)
        .await
        .expect("preserved trigger");
    let audited: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit")
        .fetch_one(&verify)
        .await
        .expect("trigger audit");
    assert_eq!(audited, 1);

    let rebuilt = service
        .load_table_schema(
            "main",
            LoadDatabaseTableSchemaRequest {
                connection_id: connection.id.clone(),
                database: selection.file_name.clone(),
                schema: None,
                table: "items".into(),
            },
        )
        .await
        .expect("reload rebuilt schema");
    let mut invalid_design = rebuilt.design.clone();
    invalid_design.columns.push(DatabaseTableColumnDesign {
        source_name: None,
        name: "constant_tag".into(),
        data_type: "TEXT".into(),
        enum_values: vec![],
        length: None,
        scale: None,
        unsigned: false,
        nullable: false,
        auto_increment: false,
        primary_key_order: None,
        default: DatabaseTableDefault::Literal {
            value: "same".into(),
        },
        comment: String::new(),
        generated_expression: None,
        generated_stored: false,
    });
    invalid_design.indexes.push(DatabaseTableIndexDesign {
        name: "items_constant_unique".into(),
        kind: DatabaseTableIndexKind::Unique,
        method: "BTREE".into(),
        columns: vec![DatabaseTableIndexColumn {
            column: "constant_tag".into(),
            prefix_length: None,
        }],
        comment: String::new(),
    });
    let failing = DatabaseTableOperation::Alter {
        database: selection.file_name.clone(),
        table: "items".into(),
        expected_schema_hash: rebuilt.schema_hash.clone(),
        design: invalid_design,
    };
    let failing_preview = service
        .preview_table_operation(
            "main",
            DatabaseTableOperationRequest {
                connection_id: connection.id.clone(),
                schema: None,
                operation: failing.clone(),
            },
        )
        .await
        .expect("preview failing index rebuild");
    assert!(
        service
            .execute_table_operation(
                "main",
                ExecuteDatabaseTableOperationRequest {
                    connection_id: connection.id.clone(),
                    schema: None,
                    operation: failing,
                    confirmation_token: failing_preview.confirmation_token,
                }
            )
            .await
            .is_err()
    );
    let column_names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_xinfo('items') ORDER BY cid")
            .fetch_all(&verify)
            .await
            .expect("verify rollback schema");
    assert!(!column_names.iter().any(|name| name == "constant_tag"));
    let preserved_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items")
        .fetch_one(&verify)
        .await
        .expect("verify rollback rows");
    assert_eq!(preserved_rows, 2);
    let foreign_key_violations: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pragma_foreign_key_check")
            .fetch_one(&verify)
            .await
            .expect("verify restored foreign key checks");
    assert_eq!(foreign_key_violations, 0);
    verify.close().await;
    service
        .close("main", &connection.id)
        .await
        .expect("close SQLite schema connection");
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}

#[test]
fn sqlite_file_authorization_rejects_application_database_sidecars_and_backups() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let protected = directory.path().join("tools-desktop.sqlite3");
    std::fs::write(&protected, []).expect("write protected application database");
    let runtime = SqliteRuntime::default();
    *runtime.protected_database.write() = Some(protected.clone());
    let mut forbidden = vec![protected.clone()];
    for suffix in [
        "-wal",
        "-shm",
        "-journal",
        ".bak",
        ".backup",
        ".backup-2026",
    ] {
        let candidate = PathBuf::from(format!("{}{suffix}", protected.display()));
        std::fs::write(&candidate, []).expect("write protected sidecar");
        forbidden.push(candidate);
    }
    for path in forbidden {
        assert!(runtime.authorize_path("main", path).is_err());
    }
}
