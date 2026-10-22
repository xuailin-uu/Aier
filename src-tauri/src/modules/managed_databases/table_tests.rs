use super::super::super::{table_edit, table_metadata, table_values};
use super::*;
use sqlx::{Arguments, mysql::MySqlArguments};

// Real commands and their stream/barrier are exercised together. Preview data
// is bounded; assertions print only terminal metadata, never megabyte values.
enum Operation {
    Browse(BrowseDatabaseTableRequest),
    Save(SaveDatabaseTableRequest),
    Preview(PreviewDatabaseCellRequest),
    Control(DatabaseTransactionAction),
    Sql(String, bool),
}
async fn run(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    operation: Operation,
    ack: bool,
) -> Vec<DatabaseQueryFrame> {
    let output = Arc::new(Mutex::new(Vec::new()));
    let frames = output.clone();
    let done = Arc::new(Notify::new());
    let terminal = done.clone();
    let client = service.clone();
    let sink = move |frame: DatabaseQueryFrame| {
        let ended = matches!(frame.payload, DatabaseQueryPayload::Terminal { .. });
        if ack && !ended {
            client
                .ack_query("main", &frame.task_id, frame.sequence)
                .expect("ack");
        }
        frames.lock().push(frame);
        if ended {
            terminal.notify_one();
        }
        true
    };
    let task = match operation {
        Operation::Browse(input) => service.browse_table("main", input, sink),
        Operation::Save(input) => service.save_table("main", input, sink),
        Operation::Preview(input) => service.preview_cell("main", input, sink),
        Operation::Control(action) => service.control_transaction(
            "main",
            ControlDatabaseTransactionRequest {
                session_id: tab.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                action,
            },
            sink,
        ),
        Operation::Sql(sql, ddl) => {
            let mut input = request(&tab.id, &sql, 30);
            input.allow_implicit_commit = ddl;
            service.start_query("main", input, sink)
        }
    }
    .expect("accepted task");
    tokio::time::timeout(Duration::from_secs(35), done.notified())
        .await
        .expect("table task terminal");
    service
        .cancel_query("main", &task)
        .await
        .expect("release barrier");
    std::mem::take(&mut *output.lock())
}
fn completed(frames: &[DatabaseQueryFrame]) {
    assert_eq!(
        outcome(frames),
        DatabaseQueryOutcome::Completed,
        "{:?}",
        frames.last().map(|frame| &frame.payload)
    );
}
fn code(frames: &[DatabaseQueryFrame]) -> &str {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal {
            error: Some(error), ..
        } => &error.code,
        _ => panic!("missing error"),
    }
}
fn saved(frames: &[DatabaseQueryFrame]) -> &DatabaseTableSaveResult {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal {
            table_save: Some(result),
            ..
        } => result,
        _ => panic!("missing save result"),
    }
}
fn table_status(frames: &[DatabaseQueryFrame]) -> DatabaseTransactionStatus {
    match &frames.last().expect("terminal").payload {
        DatabaseQueryPayload::Terminal { transaction, .. } => *transaction,
        _ => panic!("missing state"),
    }
}
fn scalar(value: impl Into<String>) -> DatabaseEditValue {
    DatabaseEditValue::Scalar {
        value: value.into(),
    }
}
fn edit(column: &str, value: DatabaseEditValue) -> DatabaseColumnEdit {
    DatabaseColumnEdit {
        column: column.into(),
        value,
    }
}
fn from_value(value: &DatabaseValue) -> DatabaseEditValue {
    match value {
        DatabaseValue::Null => DatabaseEditValue::Null,
        DatabaseValue::Integer { value }
        | DatabaseValue::Decimal { value }
        | DatabaseValue::Float { value }
        | DatabaseValue::Temporal { value, .. }
        | DatabaseValue::Text {
            value,
            truncated: false,
        }
        | DatabaseValue::Json {
            value,
            truncated: false,
        } => scalar(value),
        DatabaseValue::Binary {
            base64,
            truncated: false,
            ..
        } => DatabaseEditValue::Binary {
            base64: base64.clone(),
        },
        _ => panic!("unsupported fixture key"),
    }
}
fn original(
    definition: &DatabaseTableDefinition,
    row: &[DatabaseValue],
) -> (Vec<DatabaseColumnEdit>, String) {
    let key = definition
        .key_columns
        .iter()
        .map(|name| {
            let position = definition
                .columns
                .iter()
                .position(|column| &column.name == name)
                .expect("key column");
            edit(name, from_value(&row[position]))
        })
        .collect();
    let hash = match row.last().expect("row hash") {
        DatabaseValue::Text {
            value,
            truncated: false,
        } => value.clone(),
        _ => panic!("hash"),
    };
    (key, hash)
}
fn changed(
    definition: &DatabaseTableDefinition,
    row: &[DatabaseValue],
    values: Vec<DatabaseColumnEdit>,
) -> DatabaseRowChange {
    let (original_key, original_hash) = original(definition, row);
    DatabaseRowChange::Update {
        original_key,
        original_hash,
        values,
    }
}
fn save_request(
    tab: &DatabaseSessionView,
    definition: &DatabaseTableDefinition,
    changes: Vec<DatabaseRowChange>,
) -> SaveDatabaseTableRequest {
    SaveDatabaseTableRequest {
        session_id: tab.id.clone(),
        operation_id: uuid::Uuid::new_v4().to_string(),
        database: definition.database.clone(),
        schema: None,
        table: definition.table.clone(),
        schema_hash: definition.schema_hash.clone(),
        changes,
    }
}
async fn browse(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    table: &str,
) -> (DatabaseTableDefinition, Vec<Vec<DatabaseValue>>) {
    let frames = run(
        service,
        tab,
        Operation::Browse(BrowseDatabaseTableRequest {
            session_id: tab.id.clone(),
            operation_id: uuid::Uuid::new_v4().to_string(),
            database: "toolbox_p4".into(),
            schema: None,
            table: table.into(),
            offset: 0,
            page_size: None,
        }),
        true,
    )
    .await;
    completed(&frames);
    let definition = frames
        .iter()
        .find_map(|frame| match &frame.payload {
            DatabaseQueryPayload::TableInfo { definition } => Some(definition.clone()),
            _ => None,
        })
        .expect("definition");
    let rows = frames
        .into_iter()
        .flat_map(|frame| match frame.payload {
            DatabaseQueryPayload::Rows { rows } => rows,
            _ => Vec::new(),
        })
        .collect();
    (definition, rows)
}
fn row<'a>(rows: &'a [Vec<DatabaseValue>], id: &str) -> &'a [DatabaseValue] {
    rows.iter()
        .find(|row| matches!(row.first(),Some(DatabaseValue::Integer{value})if value==id))
        .map(Vec::as_slice)
        .expect("fixture row")
}
async fn control(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    action: DatabaseTransactionAction,
) {
    completed(&run(service, tab, Operation::Control(action), true).await);
}
async fn sql(service: &ManagedDatabaseService, tab: &DatabaseSessionView, sql: &str) {
    completed(&run(service, tab, Operation::Sql(sql.into(), false), true).await);
}
async fn ddl(service: &ManagedDatabaseService, tab: &DatabaseSessionView, sql: &str) {
    completed(&run(service, tab, Operation::Sql(sql.into(), true), true).await);
}
async fn count(
    service: &ManagedDatabaseService,
    tab: &DatabaseSessionView,
    table: &str,
    id: u64,
) -> String {
    let frames = query(
        service,
        tab,
        &format!(
            "SELECT COUNT(*) FROM toolbox_p4.{} WHERE id={id}",
            table_metadata::quote(table)
        ),
        true,
        10,
    )
    .await;
    completed(&frames);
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
        .expect("count")
}

fn column(kind: &str, native: &str, nullable: bool) -> DatabaseTableColumn {
    DatabaseTableColumn {
        name: "value".into(),
        data_type: kind.into(),
        native_type: native.into(),
        type_hash: "a".repeat(64),
        expression_hash: "a".repeat(64),
        nullable,
        generated: false,
        auto_increment: false,
        has_default: nullable,
        default_hash: "a".repeat(64),
        collation: None,
        numeric_precision: Some(65),
        numeric_scale: Some(30),
        max_characters: None,
        editable: true,
    }
}
#[test]
fn managed_database_table_values_validate_without_loss_or_implicit_coercion() {
    let cases = [
        ("bigint", "bigint unsigned", "18446744073709551615", true),
        ("bigint", "bigint unsigned", "18446744073709551616", false),
        ("bigint", "bigint", "-9223372036854775808", true),
        ("tinyint", "tinyint", "128", false),
        ("tinyint", "tinyint unsigned", "255", true),
        (
            "decimal",
            "decimal(65,30)",
            "12345678901234567890123456789012345.123456789012345678901234567890",
            true,
        ),
        (
            "decimal",
            "decimal(65,30)",
            "123456789012345678901234567890123456.1",
            false,
        ),
        ("decimal", "decimal(65,30) unsigned", "-1", false),
        ("double", "double", "NaN", false),
        ("date", "date", "2024-02-29", true),
        ("date", "date", "2023-02-29", false),
        ("date", "date", "0000-00-00", false),
        (
            "datetime",
            "datetime(6)",
            "2024-02-29 01:02:03.123456",
            true,
        ),
        ("time", "time(6)", "-838:59:59.123456", true),
        ("time", "time(6)", "839:00:00", false),
        ("json", "json", r#"{"big":18446744073709551615}"#, true),
        ("json", "json", "{invalid", false),
    ];
    for (kind, native, value, valid) in cases {
        let mut arguments = MySqlArguments::default();
        assert_eq!(
            table_values::bind(
                &mut arguments,
                &column(kind, native, false),
                &scalar(value),
                false
            )
            .is_ok(),
            valid,
            "{kind} {value}"
        );
    }
    let mut arguments = MySqlArguments::default();
    assert!(
        table_values::bind(
            &mut arguments,
            &column("text", "text", true),
            &DatabaseEditValue::Null,
            false
        )
        .is_ok()
    );
    assert!(
        table_values::bind(
            &mut arguments,
            &column("text", "text", true),
            &scalar(""),
            false
        )
        .is_ok()
    );
    assert_eq!(arguments.len(), 2);
    assert!(
        table_values::bind(
            &mut arguments,
            &column("text", "text", false),
            &DatabaseEditValue::Null,
            false
        )
        .is_err()
    );
}
#[test]
fn managed_database_table_change_budget_and_unknown_fields_are_rejected() {
    let input = serde_json::json!({"sessionId":uuid::Uuid::new_v4().to_string(),"operationId":uuid::Uuid::new_v4().to_string(),"database":"toolbox_p4","table":"edit_values","schemaHash":"a".repeat(64),"changes":[],"sql":"DELETE FROM anything"});
    assert!(serde_json::from_value::<SaveDatabaseTableRequest>(input).is_err());
    assert!(!table_edit::encoded_within(
        &"\n".repeat(MAX_TABLE_CHANGE_BYTES / 2 + 1),
        MAX_TABLE_CHANGE_BYTES
    ));
    let input = SaveDatabaseTableRequest {
        session_id: uuid::Uuid::new_v4().to_string(),
        operation_id: uuid::Uuid::new_v4().to_string(),
        database: "toolbox_p4".into(),
        schema: None,
        table: "edit_values".into(),
        schema_hash: "a".repeat(64),
        changes: vec![DatabaseRowChange::Insert {
            values: vec![edit("value", scalar("x".repeat(MAX_EDIT_VALUE_BYTES + 1)))],
        }],
    };
    assert!(table_edit::budget(&input).is_err());
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_metadata_keys_readonly_and_case_sensitive_names() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    assert_eq!(definition.key_columns, vec!["id"]);
    assert!(definition.editable);
    assert!(
        !definition
            .columns
            .iter()
            .find(|c| c.name == "name_size")
            .expect("generated")
            .editable
    );
    let (composite, _) = browse(&service, &tab, "unique_composite").await;
    assert_eq!(composite.key_columns, vec!["tenant", "code"]);
    for table in [
        "keyless",
        "nullable_unique",
        "prefix_unique",
        "nontransactional",
    ] {
        let (definition, _) = browse(&service, &tab, table).await;
        assert!(!definition.editable, "{table}");
        let frames = run(
            &service,
            &tab,
            Operation::Save(save_request(
                &tab,
                &definition,
                vec![DatabaseRowChange::Insert { values: vec![] }],
            )),
            true,
        )
        .await;
        assert_eq!(code(&frames), "database.unsupported_operation");
        assert!(service.session_status("main", &tab.id).is_ok());
    }
    let lower = format!("case_{}", uuid::Uuid::new_v4().simple());
    let upper = lower.replacen("case_", "Case_", 1);
    ddl(
        &service,
        &tab,
        &format!(
            "CREATE TABLE {}(id INT NOT NULL,value TEXT)",
            table_metadata::quote(&lower)
        ),
    )
    .await;
    ddl(
        &service,
        &tab,
        &format!(
            "CREATE TABLE {}(id INT PRIMARY KEY,value TEXT)",
            table_metadata::quote(&upper)
        ),
    )
    .await;
    assert!(!browse(&service, &tab, &lower).await.0.editable);
    assert!(browse(&service, &tab, &upper).await.0.editable);
    ddl(
        &service,
        &tab,
        &format!(
            "DROP TABLE {},{}",
            table_metadata::quote(&lower),
            table_metadata::quote(&upper)
        ),
    )
    .await;
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_insert_update_delete_defaults_and_parameter_binding() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    sql(&service, &tab, "DELETE FROM edit_values WHERE id=4001").await;
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    let text = "O'Reilly\\中文; DELETE FROM edit_values; --";
    let inserted = run(
        &service,
        &tab,
        Operation::Save(save_request(
            &tab,
            &definition,
            vec![DatabaseRowChange::Insert {
                values: vec![
                    edit("id", scalar("4001")),
                    edit("name", scalar(text)),
                    edit(
                        "amount",
                        scalar(
                            "12345678901234567890123456789012345.123456789012345678901234567890",
                        ),
                    ),
                ],
            }],
        )),
        true,
    )
    .await;
    completed(&inserted);
    assert_eq!(saved(&inserted).inserted, 1);
    assert!(saved(&inserted).committed);
    assert_eq!(
        table_status(&inserted).state,
        DatabaseTransactionState::Idle
    );
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    let old = row(&rows, "4001");
    let name = definition
        .columns
        .iter()
        .position(|c| c.name == "name")
        .expect("name");
    assert!(matches!(&old[name],DatabaseValue::Text{value,..}if value==text));
    let change = changed(
        &definition,
        old,
        vec![
            edit("nullable_value", scalar("")),
            edit("status", scalar("done")),
            edit("created", scalar("2024-02-29 01:02:03.123456")),
        ],
    );
    completed(
        &run(
            &service,
            &tab,
            Operation::Save(save_request(&tab, &definition, vec![change])),
            true,
        )
        .await,
    );
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    let old = row(&rows, "4001");
    let nullable = definition
        .columns
        .iter()
        .position(|c| c.name == "nullable_value")
        .expect("nullable");
    assert!(matches!(&old[nullable],DatabaseValue::Text{value,..}if value.is_empty()));
    let change = changed(
        &definition,
        old,
        vec![
            edit("nullable_value", DatabaseEditValue::Null),
            edit("status", DatabaseEditValue::Default),
        ],
    );
    completed(
        &run(
            &service,
            &tab,
            Operation::Save(save_request(&tab, &definition, vec![change])),
            true,
        )
        .await,
    );
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    let old = row(&rows, "4001");
    assert!(matches!(&old[nullable], DatabaseValue::Null));
    let (original_key, original_hash) = original(&definition, old);
    let deleted = run(
        &service,
        &tab,
        Operation::Save(save_request(
            &tab,
            &definition,
            vec![DatabaseRowChange::Delete {
                original_key,
                original_hash,
            }],
        )),
        true,
    )
    .await;
    completed(&deleted);
    assert_eq!(saved(&deleted).deleted, 1);
    assert_eq!(count(&service, &tab, "edit_values", 4001).await, "0");
    assert_eq!(count(&service, &tab, "edit_values", 1).await, "1");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_conflicts_and_constraint_failure_rollback_whole_batch() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let observer = session(&service, &id, Some("toolbox_p4")).await;
    sql(
        &service,
        &tab,
        "DELETE FROM edit_values WHERE id IN(4002,4003,4004)",
    )
    .await;
    sql(
        &service,
        &tab,
        "INSERT INTO edit_values(id,name) VALUES(4002,'CaseValue'),(4003,'unchanged')",
    )
    .await;
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    let first = changed(
        &definition,
        row(&rows, "4003"),
        vec![edit("name", scalar("must rollback"))],
    );
    let stale = changed(
        &definition,
        row(&rows, "4002"),
        vec![edit("name", scalar("must not overwrite"))],
    );
    sql(
        &service,
        &observer,
        "UPDATE edit_values SET name='casevalue' WHERE id=4002",
    )
    .await;
    let failed = run(
        &service,
        &tab,
        Operation::Save(save_request(&tab, &definition, vec![first, stale])),
        true,
    )
    .await;
    assert_eq!(code(&failed), "database.conflict");
    assert_eq!(
        table_status(&failed).state,
        DatabaseTransactionState::Closed
    );
    let (definition, rows) = browse(&service, &observer, "edit_values").await;
    assert!(matches!(&row(&rows,"4003")[1],DatabaseValue::Text{value,..}if value=="unchanged"));
    assert!(matches!(&row(&rows,"4002")[1],DatabaseValue::Text{value,..}if value=="casevalue"));
    let failed = run(
        &service,
        &observer,
        Operation::Save(save_request(
            &observer,
            &definition,
            vec![
                DatabaseRowChange::Insert {
                    values: vec![edit("id", scalar("4004")), edit("name", scalar("new"))],
                },
                DatabaseRowChange::Insert {
                    values: vec![
                        edit("id", scalar("4003")),
                        edit("name", scalar("duplicate")),
                    ],
                },
            ],
        )),
        true,
    )
    .await;
    assert_eq!(code(&failed), "database.conflict");
    let next = session(&service, &id, Some("toolbox_p4")).await;
    assert_eq!(count(&service, &next, "edit_values", 4004).await, "0");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_manual_save_stays_uncommitted_and_rollback_restores_data() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let observer = session(&service, &id, Some("toolbox_p4")).await;
    sql(&service, &tab, "DELETE FROM edit_values WHERE id=4005").await;
    control(&service, &tab, DatabaseTransactionAction::SetManual).await;
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    let frames = run(
        &service,
        &tab,
        Operation::Save(save_request(
            &tab,
            &definition,
            vec![DatabaseRowChange::Insert {
                values: vec![edit("id", scalar("4005")), edit("name", scalar("manual"))],
            }],
        )),
        true,
    )
    .await;
    completed(&frames);
    assert!(!saved(&frames).committed);
    assert_eq!(
        table_status(&frames).state,
        DatabaseTransactionState::Active
    );
    assert_eq!(count(&service, &observer, "edit_values", 4005).await, "0");
    control(&service, &tab, DatabaseTransactionAction::Rollback).await;
    assert_eq!(count(&service, &observer, "edit_values", 4005).await, "0");
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    completed(
        &run(
            &service,
            &tab,
            Operation::Save(save_request(
                &tab,
                &definition,
                vec![DatabaseRowChange::Insert {
                    values: vec![
                        edit("id", scalar("4005")),
                        edit("name", scalar("committed")),
                    ],
                }],
            )),
            true,
        )
        .await,
    );
    control(&service, &tab, DatabaseTransactionAction::Commit).await;
    assert_eq!(count(&service, &observer, "edit_values", 4005).await, "1");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_composite_unsigned_and_temporal_keys_preserve_identity() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    for table in ["unique_composite", "unsigned_key", "temporal_key"] {
        let (definition, rows) = browse(&service, &tab, table).await;
        let old = rows.first().expect("row");
        let change = changed(
            &definition,
            old,
            vec![edit("value", scalar("updated only this key"))],
        );
        let frames = run(
            &service,
            &tab,
            Operation::Save(save_request(&tab, &definition, vec![change])),
            true,
        )
        .await;
        completed(&frames);
        assert_eq!(saved(&frames).updated, 1);
    }
    let (definition, rows) = browse(&service, &tab, "unsigned_key").await;
    assert!(matches!(&rows[0][0],DatabaseValue::Integer{value}if value=="18446744073709551615"));
    assert_eq!(definition.key_columns, vec!["id"]);
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_invalid_values_preserve_transaction_and_schema_drift_is_rejected() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    control(&service, &tab, DatabaseTransactionAction::Begin).await;
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    for values in [
        vec![edit("name_size", scalar("2"))],
        vec![edit("amount", scalar("not a decimal"))],
        vec![edit("name", DatabaseEditValue::Null)],
        vec![edit("name", scalar("x".repeat(81)))],
    ] {
        let change = changed(&definition, row(&rows, "1"), values);
        let frames = run(
            &service,
            &tab,
            Operation::Save(save_request(&tab, &definition, vec![change])),
            true,
        )
        .await;
        assert_eq!(code(&frames), "database.invalid_input");
        assert_eq!(
            table_status(&frames).state,
            DatabaseTransactionState::Active
        );
    }
    control(&service, &tab, DatabaseTransactionAction::Rollback).await;
    let table = format!("schema_{}", uuid::Uuid::new_v4().simple());
    ddl(
        &service,
        &tab,
        &format!(
            "CREATE TABLE {}(id INT PRIMARY KEY,value TEXT)",
            table_metadata::quote(&table)
        ),
    )
    .await;
    let (definition, _) = browse(&service, &tab, &table).await;
    ddl(
        &service,
        &tab,
        &format!(
            "ALTER TABLE {} ADD COLUMN added INT",
            table_metadata::quote(&table)
        ),
    )
    .await;
    let frames = run(
        &service,
        &tab,
        Operation::Save(save_request(
            &tab,
            &definition,
            vec![DatabaseRowChange::Insert {
                values: vec![edit("id", scalar("1"))],
            }],
        )),
        true,
    )
    .await;
    assert_eq!(code(&frames), "database.schema_changed");
    assert_eq!(count(&service, &tab, &table, 1).await, "0");
    ddl(
        &service,
        &tab,
        &format!("DROP TABLE {}", table_metadata::quote(&table)),
    )
    .await;
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_preview_is_chunked_utf8_bounded_and_distinguishes_null() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let (definition, rows) = browse(&service, &tab, "edit_values").await;
    for (id, column, expected, is_null, truncated) in [
        ("1", "long_value", 18000, false, false),
        ("2", "long_value", 1048608, false, true),
        ("1", "nullable_value", 0, true, false),
        ("2", "nullable_value", 0, false, false),
    ] {
        let (original_key, original_hash) = original(&definition, row(&rows, id));
        let frames = run(
            &service,
            &tab,
            Operation::Preview(PreviewDatabaseCellRequest {
                session_id: tab.id.clone(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                database: definition.database.clone(),
                schema: None,
                table: definition.table.clone(),
                schema_hash: definition.schema_hash.clone(),
                original_key,
                original_hash,
                column: column.into(),
            }),
            true,
        )
        .await;
        completed(&frames);
        assert!(frames.iter().any(|frame|matches!(&frame.payload,DatabaseQueryPayload::CellPreview{total_bytes,is_null:actual,truncated:cut,..} if total_bytes==&expected.to_string()&&actual==&is_null&&cut==&truncated)));
        let chunks: Vec<_> = frames
            .iter()
            .filter_map(|frame| match &frame.payload {
                DatabaseQueryPayload::CellPreviewChunk { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(chunks.iter().all(|chunk| chunk.len() <= 16384));
        let text = chunks.concat();
        assert_eq!(text.len(), expected.min(MAX_TABLE_PREVIEW_BYTES));
        assert!(!text.contains('\u{fffd}'));
        if id == "1" && column == "long_value" {
            assert_eq!(text, "中".repeat(6000));
        }
    }
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_committed_save_is_not_misreported_as_rolled_back_on_consumer_timeout()
 {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let observer = session(&service, &id, Some("toolbox_p4")).await;
    sql(&service, &tab, "DELETE FROM edit_values WHERE id=4006").await;
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    let frames = run(
        &service,
        &tab,
        Operation::Save(save_request(
            &tab,
            &definition,
            vec![DatabaseRowChange::Insert {
                values: vec![
                    edit("id", scalar("4006")),
                    edit("name", scalar("committed before consumer timeout")),
                ],
            }],
        )),
        false,
    )
    .await;
    assert_eq!(code(&frames), "database.consumer_disconnected");
    assert!(saved(&frames).committed);
    assert_eq!(count(&service, &observer, "edit_values", 4006).await, "1");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_readonly_account_and_window_owner_cannot_bypass_edit_validation() {
    let (_dir, persistence, service, id) = setup().await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let (definition, _) = browse(&service, &tab, "edit_values").await;
    let input = save_request(
        &tab,
        &definition,
        vec![DatabaseRowChange::Insert {
            values: vec![
                edit("id", scalar("4998")),
                edit("name", scalar("forbidden")),
            ],
        }],
    );
    assert_eq!(
        service
            .save_table("other", input.clone(), |_| true)
            .expect_err("owner")
            .code,
        "database.owner_mismatch"
    );
    let frames = run(&service, &tab, Operation::Save(input), true).await;
    assert_eq!(code(&frames), "database.permission_denied");
    cleanup(persistence, &service).await;
}

#[tokio::test]
#[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_p4"]
async fn managed_database_table_metadata_barrier_really_blocks_concurrent_ddl() {
    let (_dir, persistence, service, id) = setup_as("toolbox_writer").await;
    let tab = session(&service, &id, Some("toolbox_p4")).await;
    let table = format!("mdl_{}", uuid::Uuid::new_v4().simple());
    ddl(
        &service,
        &tab,
        &format!(
            "CREATE TABLE {}(id INT PRIMARY KEY,value TEXT)",
            table_metadata::quote(&table)
        ),
    )
    .await;
    let (definition, _) = browse(&service, &tab, &table).await;
    let options = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(
            std::env::var("MYSQL_TEST_PORT")
                .expect("port")
                .parse()
                .expect("port"),
        )
        .username("toolbox_writer")
        .database("toolbox_p4")
        .ssl_mode(MySqlSslMode::Disabled)
        .disable_statement_logging();
    let mut owner = options.connect().await.expect("owner");
    let mut external = options.connect().await.expect("external ddl");
    owner.execute("START TRANSACTION").await.expect("begin");
    owner
        .execute(sqlx::AssertSqlSafe(table_edit::metadata_barrier(&definition)).into_sql_str())
        .await
        .expect("actual guard");
    external
        .execute("SET SESSION lock_wait_timeout=1")
        .await
        .expect("bounded ddl wait");
    let sql = format!(
        "ALTER TABLE {} ADD COLUMN added INT",
        table_metadata::quote(&table)
    );
    let blocked = tokio::time::timeout(
        Duration::from_secs(3),
        external.execute(sqlx::AssertSqlSafe(sql.clone()).into_sql_str()),
    )
    .await
    .expect("bounded metadata wait")
    .expect_err("metadata lock must persist until transaction ends");
    assert_eq!(
        blocked
            .as_database_error()
            .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
            .map(|error| error.number()),
        Some(1205)
    );
    owner
        .execute("ROLLBACK")
        .await
        .expect("release metadata guard");
    external
        .execute(sqlx::AssertSqlSafe(sql).into_sql_str())
        .await
        .expect("ddl after release");
    owner.close().await.expect("owner close");
    external.close().await.expect("external close");
    ddl(
        &service,
        &tab,
        &format!("DROP TABLE {}", table_metadata::quote(&table)),
    )
    .await;
    cleanup(persistence, &service).await;
}

#[tokio::test]
async fn managed_database_table_cancelled_cpu_wait_keeps_join_owned_until_drained() {
    let directory = tempfile::tempdir().expect("temporary");
    let persistence = Persistence::for_test(
        &directory.path().join("cpu.db"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let session_id = uuid::Uuid::new_v4().to_string();
    let task = Arc::new(QueryTask {
        id: uuid::Uuid::new_v4().to_string(),
        owner: "main".into(),
        session_id: session_id.clone(),
        operation_id: uuid::Uuid::new_v4().to_string(),
        session_cancellation: CancellationToken::new(),
        execution_ended: AtomicBool::new(false),
        cancellation: CancellationToken::new(),
        finished: CancellationToken::new(),
        pending: Mutex::new(VecDeque::new()),
        acknowledged: Notify::new(),
        blocking: tokio::sync::Mutex::new(None),
    });
    let work = Arc::new(QueryWork {
        task: task.clone(),
        request: request(&session_id, "SELECT 1", 30),
        transaction: None,
        table: None,
        sink: Arc::new(|_| true),
        _slot: service
            .0
            .queries
            .slots
            .clone()
            .try_acquire_owned()
            .expect("query slot"),
    });
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let gate_worker = gate.clone();
    let (entered, ready) = tokio::sync::oneshot::channel();
    let inner = service.0.clone();
    let running_work = work.clone();
    let future = tokio::spawn(async move {
        let stream = QueryStream {
            inner: &inner,
            work: &running_work,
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
            deadline: tokio::time::Instant::now() + Duration::from_secs(30),
        };
        stream
            .cpu(move || {
                let _ = entered.send(());
                let (lock, signal) = &*gate_worker;
                let mut released = lock.lock().expect("gate");
                while !*released {
                    released = signal.wait(released).expect("gate wait");
                }
                Ok(())
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), ready)
        .await
        .expect("job entered")
        .expect("entered");
    future.abort();
    assert!(future.await.expect_err("cancelled future").is_cancelled());
    assert_eq!(service.0.repository.blocking_slots().available_permits(), 3);
    assert!(task.blocking.lock().await.is_some());
    let draining_task = task.clone();
    let drain = tokio::spawn(async move { drain_blocking(&draining_task).await });
    tokio::task::yield_now().await;
    assert!(!drain.is_finished());
    {
        let (lock, signal) = &*gate;
        *lock.lock().expect("release") = true;
        signal.notify_one();
    }
    tokio::time::timeout(Duration::from_secs(2), drain)
        .await
        .expect("drain deadline")
        .expect("drain join")
        .expect("drained");
    assert!(task.blocking.lock().await.is_none());
    assert_eq!(service.0.repository.blocking_slots().available_permits(), 4);
    drop(work);
    assert_eq!(service.0.queries.slots.available_permits(), 4);
    cleanup(persistence, &service).await;
}
