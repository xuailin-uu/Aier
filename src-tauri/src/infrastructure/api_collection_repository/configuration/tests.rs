use super::*;
use crate::infrastructure::protection::TestDataProtector;

async fn fixture() -> (tempfile::TempDir, Persistence, ApiCollectionRepository) {
    let dir = tempfile::tempdir().unwrap();
    let db =
        Persistence::for_test(&dir.path().join("config.db"), Arc::new(TestDataProtector)).await;
    let repo = ApiCollectionRepository::new(&db, Arc::new(Semaphore::new(4)));
    (dir, db, repo)
}
async fn create(
    repo: &ApiCollectionRepository,
    parent: Option<&CollectionNode>,
    kind: CollectionNodeKind,
    name: &str,
) -> CollectionNode {
    repo.create(CreateCollectionNodeRequest {
        id: uuid::Uuid::new_v4().to_string(),
        parent_id: parent.map(|node| node.id.clone()),
        kind,
        name: name.into(),
    })
    .await
    .unwrap()
}
async fn save(
    repo: &ApiCollectionRepository,
    node: &CollectionNode,
    configuration: CollectionConfiguration,
) -> CollectionDefinition {
    repo.save(SaveCollectionDefinitionRequest {
        websocket: None,
        http: None,
        node_id: node.id.clone(),
        expected_revision: node.revision,
        name: node.name.clone(),
        method: CollectionHttpMethod::Get,
        url: String::new(),
        configuration,
    })
    .await
    .unwrap()
}
async fn stage(
    repo: &ApiCollectionRepository,
    node: &CollectionNode,
    purpose: CollectionSecretPurpose,
    value: &str,
) -> String {
    repo.stage_secret(StageCollectionSecretRequest {
        node_id: node.id.clone(),
        purpose,
        value: value.into(),
    })
    .await
    .unwrap()
}
fn parameter(key: &str, value: &str) -> CollectionKeyValue {
    CollectionKeyValue {
        id: uuid::Uuid::new_v4().to_string(),
        enabled: true,
        key: key.into(),
        value: value.into(),
        secret: false,
        has_secret: false,
        secret_draft: None,
    }
}

#[tokio::test]
async fn protected_credentials_roundtrip_masked_and_copy_is_independent() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let node = create(&repo, Some(&root), CollectionNodeKind::Http, "request").await;
    let mut config = CollectionConfiguration::defaults(node.kind);
    config.authorization.kind = CollectionAuthType::Bearer;
    let token = stage(
        &repo,
        &node,
        CollectionSecretPurpose::Authorization {
            kind: CollectionAuthType::Bearer,
        },
        "private-auth-fixture",
    )
    .await;
    config.authorization.secret_draft = Some(token.clone());
    let mut header = parameter("X-Api-Key", "");
    header.secret = true;
    header.secret_draft = Some(
        stage(
            &repo,
            &node,
            CollectionSecretPurpose::Header {
                row_id: header.id.clone(),
            },
            "private-header-fixture",
        )
        .await,
    );
    let header_field = CollectionSecretPurpose::Header {
        row_id: header.id.clone(),
    };
    assert!(
        repo.editor_row(&root.id, header_field.clone(), header.secret_draft.clone())
            .await
            .is_err()
    );
    assert!(
        repo.editor_authorization(&node.id, CollectionAuthType::Basic, Some(token.clone()))
            .await
            .is_err()
    );
    assert_eq!(
        repo.editor_authorization(&node.id, CollectionAuthType::Bearer, Some(token.clone()))
            .await
            .unwrap(),
        "private-auth-fixture"
    );
    config.headers.push(header);
    let saved = save(&repo, &node, config).await;
    let json = serde_json::to_string(&saved).unwrap();
    assert!(!json.contains("private-"));
    assert!(!json.contains(&token));
    assert_eq!(
        repo.editor_row(&node.id, header_field, None).await.unwrap(),
        ("private-header-fixture".to_string(), true)
    );
    assert!(
        repo.editor_authorization(&node.id, CollectionAuthType::ApiKey, None)
            .await
            .is_err()
    );
    assert_eq!(
        repo.editor_authorization(&node.id, CollectionAuthType::Bearer, None)
            .await
            .unwrap(),
        "private-auth-fixture"
    );
    assert!(saved.configuration.authorization.has_secret);
    assert!(saved.configuration.headers[0].has_secret);
    assert!(repo.secret_drafts.lock().unwrap().entries.is_empty());
    let encrypted: Vec<u8> = sqlx::query_scalar(
        "SELECT protected_payload FROM api_collection_definitions WHERE node_id=?",
    )
    .bind(&node.id)
    .fetch_one(repo.pool().unwrap())
    .await
    .unwrap();
    assert!(!String::from_utf8_lossy(&encrypted).contains("private-"));
    let copied = repo
        .mutate_navigation(MutateCollectionNavigationRequest {
            mutation_id: uuid::Uuid::new_v4().to_string(),
            node_id: node.id.clone(),
            expected_revision: saved.node.revision,
            action: CollectionNavigationAction::Copy {
                id: uuid::Uuid::new_v4().to_string(),
            },
            watched_ids: Vec::new(),
        })
        .await
        .unwrap()
        .node
        .unwrap();
    assert!(
        repo.get(&copied.id)
            .await
            .unwrap()
            .configuration
            .authorization
            .has_secret
    );
    let mut clear = saved.configuration;
    clear.authorization.kind = CollectionAuthType::None;
    save(&repo, &saved.node, clear).await;
    let raw = repo
        .payload(&copied.id)
        .await
        .unwrap()
        .1
        .configuration
        .unwrap();
    assert_eq!(
        raw.authorization.secret.as_deref(),
        Some("private-auth-fixture")
    );
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn preview_reads_fresh_ancestors_and_uses_unsaved_local_configuration() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let folder = create(&repo, Some(&root), CollectionNodeKind::Folder, "folder").await;
    let request = create(&repo, Some(&folder), CollectionNodeKind::Http, "request").await;
    let mut config = CollectionConfiguration::defaults(root.kind);
    config.parameters = vec![parameter("lang", "zh")];
    let root = save(&repo, &root, config).await;
    let mut local = CollectionConfiguration::defaults(request.kind);
    local.parameters = vec![parameter("region", "cn")];
    let input = PreviewCollectionConfigurationRequest {
        node_id: request.id.clone(),
        expected_revision: request.revision,
        configuration: local,
    };
    let first = repo.preview_configuration(input.clone()).await.unwrap();
    assert_eq!(
        first
            .parameters
            .iter()
            .map(|row| row.value.as_str())
            .collect::<Vec<_>>(),
        ["zh", "cn"]
    );
    let mut config = root.configuration;
    config.parameters[0].value = "en".into();
    save(&repo, &root.node, config).await;
    let second = repo.preview_configuration(input).await.unwrap();
    assert_eq!(second.parameters[0].value, "en");
    assert_eq!(second.parameters[0].source.revision, 3);
    assert_eq!(second.parameters[1].source.node_id, request.id);
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn opaque_drafts_are_node_and_field_bound_and_failed_save_does_not_consume_them() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let other = create(&repo, Some(&root), CollectionNodeKind::Http, "other").await;
    let purpose = CollectionSecretPurpose::Authorization {
        kind: CollectionAuthType::Bearer,
    };
    let id = stage(&repo, &root, purpose.clone(), "private-fixture").await;
    assert_eq!(
        repo.secret(&id, &other.id, purpose.clone())
            .await
            .unwrap_err()
            .code,
        "collection.secret_expired"
    );
    assert_eq!(
        repo.secret(
            &id,
            &root.id,
            CollectionSecretPurpose::Authorization {
                kind: CollectionAuthType::Basic
            }
        )
        .await
        .unwrap_err()
        .code,
        "collection.secret_expired"
    );
    let mut config = CollectionConfiguration::defaults(root.kind);
    config.authorization.kind = CollectionAuthType::Bearer;
    config.authorization.secret_draft = Some(id.clone());
    let failed = repo
        .save(SaveCollectionDefinitionRequest {
            websocket: None,
            http: None,
            node_id: root.id.clone(),
            expected_revision: 9,
            name: root.name.clone(),
            method: CollectionHttpMethod::Get,
            url: String::new(),
            configuration: config.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(failed.code, "collection.revision_conflict");
    assert_eq!(
        repo.secret(&id, &root.id, purpose).await.unwrap(),
        "private-fixture"
    );
    save(&repo, &root, config).await;
    assert!(repo.secret_drafts.lock().unwrap().entries.is_empty());
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn replacement_expiry_release_deletion_and_shutdown_reclaim_drafts() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let purpose = CollectionSecretPurpose::Authorization {
        kind: CollectionAuthType::Basic,
    };
    let first = stage(&repo, &root, purpose.clone(), "first").await;
    let second = stage(&repo, &root, purpose.clone(), "second").await;
    assert_eq!(
        repo.secret(&first, &root.id, purpose.clone())
            .await
            .unwrap_err()
            .code,
        "collection.secret_expired"
    );
    repo.secret_drafts
        .lock()
        .unwrap()
        .entries
        .get_mut(&second)
        .unwrap()
        .created = Instant::now() - SECRET_TTL - Duration::from_secs(1);
    assert_eq!(
        repo.secret(&second, &root.id, purpose.clone())
            .await
            .unwrap_err()
            .code,
        "collection.secret_expired"
    );
    stage(&repo, &root, purpose.clone(), "release").await;
    repo.release_secrets(vec![root.id.clone()]).await.unwrap();
    assert!(repo.secret_drafts.lock().unwrap().entries.is_empty());
    stage(&repo, &root, purpose.clone(), "delete").await;
    repo.mutate_navigation(MutateCollectionNavigationRequest {
        mutation_id: uuid::Uuid::new_v4().to_string(),
        node_id: root.id.clone(),
        expected_revision: root.revision,
        action: CollectionNavigationAction::Delete { expected_count: 1 },
        watched_ids: Vec::new(),
    })
    .await
    .unwrap();
    assert!(repo.secret_drafts.lock().unwrap().entries.is_empty());
    let other = create(&repo, None, CollectionNodeKind::Collection, "other").await;
    stage(&repo, &other, purpose, "closing").await;
    repo.shutdown();
    assert!(repo.secret_drafts.lock().unwrap().entries.is_empty());
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn draft_count_limit_and_secret_header_validation_are_enforced() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    for _ in 0..MAX_SECRET_DRAFTS {
        stage(
            &repo,
            &root,
            CollectionSecretPurpose::Parameter {
                row_id: uuid::Uuid::new_v4().to_string(),
            },
            "fixture",
        )
        .await;
    }
    let request = || StageCollectionSecretRequest {
        node_id: root.id.clone(),
        purpose: CollectionSecretPurpose::Header {
            row_id: uuid::Uuid::new_v4().to_string(),
        },
        value: "fixture".into(),
    };
    assert_eq!(
        repo.stage_secret(request()).await.unwrap_err().code,
        "collection.secret_limit"
    );
    let mut bad = request();
    bad.value = "a\r\nInjected: true".into();
    assert_eq!(
        repo.stage_secret(bad).await.unwrap_err().code,
        "collection.invalid_header"
    );
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn snapshot_readers_have_bounded_waiting_and_leave_writer_admission_nonblocking() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "snapshot-root").await;
    let mut nodes = Vec::new();
    for index in 0..8 {
        nodes.push(
            create(
                &repo,
                Some(&root),
                if index < 4 {
                    CollectionNodeKind::Http
                } else {
                    CollectionNodeKind::Websocket
                },
                &format!("node-{index}"),
            )
            .await,
        );
    }
    let held = repo.mutations.lock().await;
    let mut tasks = Vec::new();
    for node in &nodes {
        let reader = repo.clone();
        let request = PreviewCollectionConfigurationRequest {
            node_id: node.id.clone(),
            expected_revision: node.revision,
            configuration: CollectionConfiguration::defaults(node.kind),
        };
        tasks.push(tokio::spawn(async move {
            reader.resolve_snapshot(request).await
        }));
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    while repo.operations.available_permits() != 0 {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let overflow = PreviewCollectionConfigurationRequest {
        node_id: nodes[0].id.clone(),
        expected_revision: nodes[0].revision,
        configuration: CollectionConfiguration::defaults(nodes[0].kind),
    };
    assert_eq!(
        repo.resolve_snapshot(overflow).await.err().unwrap().code,
        "collection.busy"
    );
    let cancelled = tasks.pop().unwrap();
    cancelled.abort();
    assert!(cancelled.await.err().unwrap().is_cancelled());
    assert_eq!(repo.operations.available_permits(), 1);
    let write = SaveCollectionDefinitionRequest {
        node_id: root.id.clone(),
        expected_revision: root.revision,
        name: root.name.clone(),
        method: CollectionHttpMethod::Get,
        url: String::new(),
        configuration: CollectionConfiguration::defaults(root.kind),
        http: None,
        websocket: None,
    };
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(200), repo.save(write))
            .await
            .unwrap()
            .err()
            .unwrap()
            .code,
        "collection.busy"
    );
    drop(held);
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(repo.operations.available_permits(), 8);
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
}
