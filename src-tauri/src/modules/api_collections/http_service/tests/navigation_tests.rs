use super::*;
use sqlx::Connection;

fn environment(fixture: &Fixture) -> std::path::PathBuf {
    let path = fixture
        ._dir
        .path()
        .join("collection-python")
        .join(format!("{:x}", Sha256::digest(fixture.root.id.as_bytes())));
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("preserve.marker"), b"original environment").unwrap();
    path
}

#[tokio::test]
async fn stale_delete_keeps_live_requests_and_database_failure_restores_the_environment() {
    let fixture = Fixture::with_services(Duration::from_secs(30), true, None, true).await;
    let path = environment(&fixture);
    let mut server = Server::new().await;
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    fixture.service.start(request.clone()).await.unwrap();
    server.next().await;
    let preview = fixture
        .repo
        .deletion_preview(&fixture.root.id)
        .await
        .unwrap();
    let mutation = MutateCollectionNavigationRequest {
        mutation_id: uuid::Uuid::new_v4().to_string(),
        node_id: fixture.root.id.clone(),
        expected_revision: preview.node.revision,
        action: CollectionNavigationAction::Delete {
            expected_count: preview.count,
        },
        watched_ids: vec![request.node_id.clone()],
    };
    let mut stale = mutation.clone();
    stale.expected_revision += 1;
    assert_eq!(
        fixture
            .service
            .mutate_navigation(stale)
            .await
            .unwrap_err()
            .code,
        "collection.revision_conflict"
    );
    assert!(path.join("preserve.marker").exists());
    assert_eq!(
        fixture.service.inner.slots.available_permits(),
        3,
        "failed validation does not stop an existing request"
    );
    let mut changed = mutation.clone();
    changed.action = CollectionNavigationAction::Delete {
        expected_count: preview.count - 1,
    };
    assert!(fixture.service.mutate_navigation(changed).await.is_err());
    assert!(path.join("preserve.marker").exists());
    let pool = fixture.db.pool_handle().unwrap();
    sqlx::query("CREATE TRIGGER reject_collection_delete BEFORE DELETE ON api_collection_nodes BEGIN SELECT RAISE(ABORT,'isolated fixture'); END").execute(&pool).await.unwrap();
    assert!(
        fixture
            .service
            .mutate_navigation(mutation.clone())
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read(path.join("preserve.marker")).unwrap(),
        b"original environment"
    );
    assert!(fixture.repo.get(&fixture.root.id).await.is_ok());
    assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    sqlx::query("DROP TRIGGER reject_collection_delete")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .service
            .mutate_navigation(mutation.clone())
            .await
            .unwrap()
            .deleted_count,
        2
    );
    assert!(!path.exists());
    assert_eq!(
        fixture
            .service
            .mutate_navigation(mutation)
            .await
            .unwrap()
            .deleted_count,
        2
    );
    assert_eq!(fixture.service.inner.navigation.available_permits(), 1);
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1,
        "only the runtime lock remains"
    );
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn ipc_cancellation_cannot_abandon_a_staged_environment_or_database_mutation() {
    let fixture = Fixture::with_services(Duration::from_secs(30), true, None, true).await;
    let path = environment(&fixture);
    let preview = fixture
        .repo
        .deletion_preview(&fixture.root.id)
        .await
        .unwrap();
    let request = MutateCollectionNavigationRequest {
        mutation_id: uuid::Uuid::new_v4().to_string(),
        node_id: fixture.root.id.clone(),
        expected_revision: preview.node.revision,
        action: CollectionNavigationAction::Delete {
            expected_count: preview.count,
        },
        watched_ids: vec![],
    };
    let mut writer = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(fixture._dir.path().join("http.db"))
            .foreign_keys(true),
    )
    .await
    .unwrap();
    sqlx::query("PRAGMA journal_mode=WAL")
        .execute(&mut writer)
        .await
        .unwrap();
    let mut tx = writer.begin().await.unwrap();
    // A separate writer delays commit after filesystem staging.
    sqlx::query("UPDATE api_collection_nodes SET updated_at=updated_at WHERE id=?")
        .bind(&fixture.root.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let service = fixture.service.clone();
    let pending = tokio::spawn(async move { service.mutate_navigation(request).await });
    let deadline = Instant::now() + Duration::from_secs(5);
    while path.exists() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    tx.rollback().await.unwrap();
    fixture.service.shutdown();
    fixture.service.wait_for_shutdown().await;
    assert!(!path.exists());
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
    assert_eq!(
        fixture.repo.get(&fixture.root.id).await.unwrap_err().code,
        "collection.not_found"
    );
    writer.close().await.unwrap();
    fixture.close().await;
}
