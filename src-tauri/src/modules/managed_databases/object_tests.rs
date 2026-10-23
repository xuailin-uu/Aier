use super::{domain::*, mongo::*, *};
use crate::{
    infrastructure::{
        database::Persistence, managed_database_repository::ManagedDatabaseRepository,
        protection::TestDataProtector,
    },
    tasks::TaskRegistry,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

async fn fixture(
    engine: DatabaseEngine,
    port: u16,
) -> (
    tempfile::TempDir,
    Persistence,
    ManagedDatabaseService,
    String,
) {
    let directory = tempfile::tempdir().expect("test directory");
    let persistence = Persistence::for_test(
        &directory.path().join("objects.db"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = ManagedDatabaseService::new(
        ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
        TaskRegistry::default(),
    );
    let mut config = domain::config();
    config.engine = engine;
    config.port = port;
    if engine == DatabaseEngine::MongoDb {
        config.mongo = Some(MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::None,
        });
    } else {
        config.username = "toolbox_objects".into();
        config.postgres_database = Some("postgres".into());
    }
    let connection = service
        .save(
            "main",
            SaveDatabaseConnectionRequest {
                id: None,
                config,
                password: DatabasePasswordChange::Clear,
                ssh_credentials: None,
            },
        )
        .await
        .expect("save");
    service
        .connect("main", &connection.id)
        .await
        .expect("connect");
    (directory, persistence, service, connection.id)
}
async fn cleanup(service: &ManagedDatabaseService, persistence: Persistence) {
    service.shutdown();
    service.wait_for_shutdown().await;
    assert_eq!(
        service.0.physical_slots.available_permits(),
        MAX_PHYSICAL_CONNECTIONS
    );
    persistence.close().await;
}

#[tokio::test]
#[ignore = "requires task-owned MongoDB on 23482"]
async fn isolated_mongo_objects_round_trip() {
    assert_eq!(std::env::var("MONGO_TEST_PORT").expect("fixture"), "23482");
    let (_directory, persistence, service, id) = fixture(DatabaseEngine::MongoDb, 23482).await;
    let mutation = |name: &str, action| MongoCollectionMutationRequest {
        connection_id: id.clone(),
        database: "objects".into(),
        collection: name.into(),
        action,
    };
    service
        .mutate_mongo_collection("main", mutation("source", MongoCollectionAction::Create))
        .await
        .expect("collection");
    service
        .mutate_mongo_document(
            "main",
            MongoDocumentMutationRequest {
                connection_id: id.clone(),
                database: "objects".into(),
                collection: "source".into(),
                mutation: MongoDocumentMutation::Insert {
                    document_json: r#"{"answer":42}"#.into(),
                },
            },
        )
        .await
        .expect("insert source");
    service
        .mutate_mongo_collection(
            "main",
            mutation(
                "object_view",
                MongoCollectionAction::CreateView {
                    view_on: "source".into(),
                    pipeline_json: r#"[{"$match":{"answer":42}}]"#.into(),
                },
            ),
        )
        .await
        .expect("view");
    service
        .mutate_mongo_collection(
            "main",
            mutation(
                "object_function",
                MongoCollectionAction::CreateFunction {
                    body: "function(){return 42;}".into(),
                },
            ),
        )
        .await
        .expect("function");
    assert!(
        service
            .mutate_mongo_collection(
                "main",
                mutation(
                    "object_function",
                    MongoCollectionAction::CreateFunction {
                        body: "function(){return 0;}".into()
                    }
                )
            )
            .await
            .is_err(),
        "duplicate must not report success"
    );
    for (kind, name) in [
        (DatabaseObjectKind::Collections, "source"),
        (DatabaseObjectKind::Views, "object_view"),
        (DatabaseObjectKind::Functions, "object_function"),
    ] {
        let request = LoadDatabaseObjectsRequest {
            connection_id: id.clone(),
            database: "objects".into(),
            schema: None,
            table: None,
            kind,
            offset: 0,
        };
        let page = service
            .load_objects("main", request.clone())
            .await
            .expect("object metadata");
        assert_eq!(page.objects.len(), 1);
        assert_eq!(page.objects[0].name, name);
        if kind == DatabaseObjectKind::Functions {
            assert_eq!(page.objects[0].details[0], "function(){return 42;}");
        }
        assert!(service.load_objects("other-window", request).await.is_err());
    }
    let collections = service
        .mongo_collections(
            "main",
            MongoCollectionRequest {
                connection_id: id.clone(),
                database: "objects".into(),
            },
        )
        .await
        .expect("collections");
    assert!(
        collections
            .iter()
            .any(|c| c.name == "object_view" && c.is_view)
    );
    let page = service
        .mongo_find(
            "main",
            MongoDocumentPageRequest {
                connection_id: id.clone(),
                database: "objects".into(),
                collection: "object_view".into(),
                filter_json: "{}".into(),
                sort_json: r#"{"_id":1}"#.into(),
                skip: 0,
                page_size: 50,
            },
        )
        .await
        .expect("view contents");
    assert_eq!(page.documents_json.len(), 1);
    for (name, action) in [
        ("object_function", MongoCollectionAction::DropFunction),
        ("object_view", MongoCollectionAction::Drop),
        ("source", MongoCollectionAction::Drop),
    ] {
        service
            .mutate_mongo_collection("main", mutation(name, action))
            .await
            .expect("drop object");
    }
    cleanup(&service, persistence).await;
}

async fn sql(service: &ManagedDatabaseService, session: &str, sql: &str) {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(32);
    let task = service
        .start_query(
            "main",
            StartDatabaseQueryRequest {
                session_id: session.into(),
                operation_id: uuid::Uuid::new_v4().to_string(),
                sql: sql.into(),
                timeout_seconds: 10,
                allow_implicit_commit: true,
            },
            move |frame| sender.try_send(frame).is_ok(),
        )
        .expect("SQL task");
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
        .expect("release SQL task");
}

#[tokio::test]
#[ignore = "requires task-owned PostgreSQL on 23483"]
async fn isolated_postgres_objects_round_trip() {
    assert_eq!(
        std::env::var("POSTGRES_TEST_PORT").expect("fixture"),
        "23483"
    );
    let (_directory, persistence, service, id) = fixture(DatabaseEngine::PostgreSql, 23483).await;
    let session = service
        .open_session(
            "main",
            OpenDatabaseSessionRequest {
                connection_id: id.clone(),
                tab_id: uuid::Uuid::new_v4().to_string(),
                database: Some("postgres".into()),
            },
        )
        .await
        .expect("session");
    sql(&service, &session.id, "CREATE VIEW public.object_view AS SELECT 1 AS value; CREATE FUNCTION public.object_function(a integer) RETURNS integer LANGUAGE sql AS $$ SELECT a + 1; $$; CREATE FUNCTION public.object_function(a text) RETURNS text LANGUAGE sql AS $$ SELECT a; $$;").await;
    let request = |kind| LoadDatabaseObjectsRequest {
        connection_id: id.clone(),
        database: "postgres".into(),
        schema: Some("public".into()),
        table: None,
        kind,
        offset: 0,
    };
    let views = service
        .load_objects("main", request(DatabaseObjectKind::Views))
        .await
        .expect("views");
    assert!(
        views
            .objects
            .iter()
            .any(|object| object.name == "object_view")
    );
    let tables = service
        .load_objects("main", request(DatabaseObjectKind::Tables))
        .await
        .expect("tables");
    assert!(
        !tables
            .objects
            .iter()
            .any(|object| object.name == "object_view")
    );
    let functions = service
        .load_objects("main", request(DatabaseObjectKind::Functions))
        .await
        .expect("functions");
    assert_eq!(functions.objects.len(), 2);
    let function = functions
        .objects
        .iter()
        .find(|object| object.name.contains("integer"))
        .expect("integer overload");
    assert!(function.details[0].contains("CREATE OR REPLACE FUNCTION"));
    sql(
        &service,
        &session.id,
        &format!("DROP FUNCTION {};", function.details[1]),
    )
    .await;
    let functions = service
        .load_objects("main", request(DatabaseObjectKind::Functions))
        .await
        .expect("remaining overload");
    assert_eq!(functions.objects.len(), 1);
    assert!(functions.objects[0].name.contains("text"));
    sql(
        &service,
        &session.id,
        &format!(
            "DROP FUNCTION {}; DROP VIEW public.object_view;",
            functions.objects[0].details[1]
        ),
    )
    .await;
    cleanup(&service, persistence).await;
}
