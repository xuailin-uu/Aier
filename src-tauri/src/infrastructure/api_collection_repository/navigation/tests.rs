use super::*;
use crate::infrastructure::protection::TestDataProtector;

async fn fixture() -> (tempfile::TempDir, Persistence, ApiCollectionRepository) {
    let directory = tempfile::tempdir().unwrap();
    let persistence = Persistence::for_test(
        &directory.path().join("navigation.db"),
        Arc::new(TestDataProtector),
    )
    .await;
    let repository = ApiCollectionRepository::new(&persistence, Arc::new(Semaphore::new(4)));
    (directory, persistence, repository)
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

fn mutation(
    node: &CollectionNode,
    action: CollectionNavigationAction,
) -> MutateCollectionNavigationRequest {
    MutateCollectionNavigationRequest {
        mutation_id: uuid::Uuid::new_v4().to_string(),
        node_id: node.id.clone(),
        expected_revision: node.revision,
        action,
        watched_ids: Vec::new(),
    }
}

async fn names(repo: &ApiCollectionRepository, parent: &CollectionNode) -> Vec<String> {
    repo.list(ListCollectionNodesRequest {
        parent_id: Some(parent.id.clone()),
        offset: 0,
        limit: 200,
    })
    .await
    .unwrap()
    .items
    .into_iter()
    .map(|node| node.name)
    .collect()
}

#[tokio::test]
async fn rename_is_atomic_revision_checked_and_idempotent() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let a = create(&repo, Some(&root), CollectionNodeKind::Http, "a").await;
    create(&repo, Some(&root), CollectionNodeKind::Http, "b").await;
    let request = mutation(
        &a,
        CollectionNavigationAction::Rename {
            name: "renamed".into(),
        },
    );
    let result = repo.mutate_navigation(request.clone()).await.unwrap();
    assert_eq!(result.node.as_ref().unwrap().revision, 2);
    assert_eq!(
        repo.mutate_navigation(request.clone())
            .await
            .unwrap()
            .node
            .unwrap()
            .revision,
        2
    );
    let mut reused = request;
    reused.action = CollectionNavigationAction::Rename {
        name: "different".into(),
    };
    assert_eq!(
        repo.mutate_navigation(reused).await.unwrap_err().code,
        "collection.mutation_conflict"
    );
    assert_eq!(
        repo.mutate_navigation(mutation(
            &a,
            CollectionNavigationAction::Rename { name: "old".into() }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.revision_conflict"
    );
    let node = result.node.unwrap();
    assert_eq!(
        repo.mutate_navigation(mutation(
            &node,
            CollectionNavigationAction::Rename { name: "B".into() }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.name_conflict"
    );
    assert_eq!(repo.node(&a.id).await.unwrap().name, "renamed");
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn copy_preserves_protected_definition_but_uses_independent_identity() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let node = create(&repo, Some(&root), CollectionNodeKind::Websocket, "socket").await;
    let saved = repo
        .save(SaveCollectionDefinitionRequest {
            websocket: None,
            http: None,
            configuration:
                crate::modules::api_collections::configuration::CollectionConfiguration::defaults(
                    CollectionNodeKind::Http,
                ),
            node_id: node.id.clone(),
            expected_revision: 1,
            name: node.name.clone(),
            method: CollectionHttpMethod::Get,
            url: "wss://localhost/socket?token=secret-fixture".into(),
        })
        .await
        .unwrap();
    let request = mutation(
        &saved.node,
        CollectionNavigationAction::Copy {
            id: uuid::Uuid::new_v4().to_string(),
        },
    );
    let copy = repo
        .mutate_navigation(request.clone())
        .await
        .unwrap()
        .node
        .unwrap();
    assert_ne!(copy.id, node.id);
    assert_eq!(copy.name, "socket 副本");
    assert_eq!(copy.revision, 1);
    assert_eq!(repo.get(&copy.id).await.unwrap().url, saved.url);
    assert_eq!(
        repo.mutate_navigation(request)
            .await
            .unwrap()
            .node
            .unwrap()
            .id,
        copy.id
    );
    let duplicate = repo
        .mutate_navigation(mutation(
            &saved.node,
            CollectionNavigationAction::Copy {
                id: uuid::Uuid::new_v4().to_string(),
            },
        ))
        .await
        .unwrap()
        .node
        .unwrap();
    assert_eq!(duplicate.name, "socket 副本 2");
    let bytes: Vec<u8> =
        sqlx::query_scalar("SELECT protected_url FROM api_collection_urls WHERE node_id=?")
            .bind(&copy.id)
            .fetch_one(repo.pool().unwrap())
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("secret-fixture"));
    assert_eq!(
        repo.mutate_navigation(mutation(
            &root,
            CollectionNavigationAction::Copy {
                id: uuid::Uuid::new_v4().to_string()
            }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.invalid_operation"
    );
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn move_persists_order_parent_and_paths_and_rejects_unsafe_targets() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let folder = create(&repo, Some(&root), CollectionNodeKind::Folder, "folder").await;
    let a = create(&repo, Some(&root), CollectionNodeKind::Http, "a").await;
    let b = create(&repo, Some(&root), CollectionNodeKind::Http, "b").await;
    let moved = repo
        .mutate_navigation(mutation(
            &b,
            CollectionNavigationAction::Move {
                target_id: a.id.clone(),
                placement: CollectionPlacement::Before,
            },
        ))
        .await
        .unwrap()
        .node
        .unwrap();
    assert_eq!(names(&repo, &root).await, ["folder", "b", "a"]);
    let moved = repo
        .mutate_navigation(mutation(
            &moved,
            CollectionNavigationAction::Move {
                target_id: folder.id.clone(),
                placement: CollectionPlacement::Inside,
            },
        ))
        .await
        .unwrap()
        .node
        .unwrap();
    assert_eq!(moved.parent_id.as_deref(), Some(folder.id.as_str()));
    assert_eq!(
        repo.paths(vec![b.id.clone()]).await.unwrap()[0]
            .ancestors
            .iter()
            .map(|n| n.name.as_str())
            .collect::<Vec<_>>(),
        ["root", "folder"]
    );
    let nested = create(&repo, Some(&folder), CollectionNodeKind::Folder, "nested").await;
    for (source, target, expected) in [
        (&folder, &nested, "collection.cycle"),
        (&moved, &moved, "collection.invalid_parent"),
        (&folder, &a, "collection.invalid_parent"),
    ] {
        assert_eq!(
            repo.mutate_navigation(mutation(
                source,
                CollectionNavigationAction::Move {
                    target_id: target.id.clone(),
                    placement: CollectionPlacement::Inside
                }
            ))
            .await
            .unwrap_err()
            .code,
            expected
        );
    }
    let other = create(&repo, None, CollectionNodeKind::Collection, "other").await;
    assert_eq!(
        repo.mutate_navigation(mutation(
            &moved,
            CollectionNavigationAction::Move {
                target_id: other.id,
                placement: CollectionPlacement::Inside
            }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.cross_collection"
    );
    let moved = repo
        .mutate_navigation(mutation(
            &moved,
            CollectionNavigationAction::Move {
                target_id: folder.id,
                placement: CollectionPlacement::After,
            },
        ))
        .await
        .unwrap()
        .node
        .unwrap();
    assert_eq!(names(&repo, &root).await, ["folder", "b", "a"]);
    assert_eq!(moved.parent_id, Some(root.id));
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn move_rolls_back_on_name_conflict_and_depth_limit() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let folder = create(&repo, Some(&root), CollectionNodeKind::Folder, "folder").await;
    let a = create(&repo, Some(&root), CollectionNodeKind::Http, "same").await;
    create(&repo, Some(&folder), CollectionNodeKind::Http, "same").await;
    assert_eq!(
        repo.mutate_navigation(mutation(
            &a,
            CollectionNavigationAction::Move {
                target_id: folder.id.clone(),
                placement: CollectionPlacement::Inside
            }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.name_conflict"
    );
    assert_eq!(repo.node(&a.id).await.unwrap().parent_id, a.parent_id);
    let child = create(&repo, Some(&folder), CollectionNodeKind::Folder, "child").await;
    let mut deep = root.clone();
    for index in 0..31 {
        deep = create(
            &repo,
            Some(&deep),
            CollectionNodeKind::Folder,
            &format!("level{index}"),
        )
        .await;
    }
    assert_eq!(
        repo.mutate_navigation(mutation(
            &folder,
            CollectionNavigationAction::Move {
                target_id: deep.id,
                placement: CollectionPlacement::Inside
            }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.depth_limit"
    );
    assert_eq!(
        repo.node(&child.id).await.unwrap().parent_id,
        child.parent_id
    );
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn delete_confirms_descendant_count_cascades_and_replays_after_deletion() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    let folder = create(&repo, Some(&root), CollectionNodeKind::Folder, "folder").await;
    let child = create(&repo, Some(&folder), CollectionNodeKind::Http, "request").await;
    assert_eq!(repo.deletion_preview(&folder.id).await.unwrap().count, 2);
    assert_eq!(
        repo.mutate_navigation(mutation(
            &folder,
            CollectionNavigationAction::Delete { expected_count: 1 }
        ))
        .await
        .unwrap_err()
        .code,
        "collection.revision_conflict"
    );
    let mut request = mutation(
        &folder,
        CollectionNavigationAction::Delete { expected_count: 2 },
    );
    request.watched_ids = vec![root.id.clone(), child.id.clone()];
    let result = repo.mutate_navigation(request.clone()).await.unwrap();
    assert_eq!(result.deleted_count, 2);
    assert_eq!(result.deleted_tabs, [child.id.clone()]);
    assert_eq!(
        repo.mutate_navigation(request).await.unwrap().deleted_count,
        2
    );
    assert!(repo.node(&root.id).await.is_ok());
    assert_eq!(
        repo.node(&child.id).await.unwrap_err().code,
        "collection.not_found"
    );
    for sql in [
        "SELECT COUNT(*) FROM api_collection_definitions",
        "SELECT COUNT(*) FROM api_collection_urls",
    ] {
        // sqlx requires compile-time SQL strings; use the matching literal below.
        let count: i64 = if sql.contains("definitions") {
            sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_definitions")
                .fetch_one(repo.pool().unwrap())
                .await
                .unwrap()
        } else {
            sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_urls")
                .fetch_one(repo.pool().unwrap())
                .await
                .unwrap()
        };
        assert_eq!(count, 1);
    }
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn search_matches_names_and_protected_urls_including_legacy_rows_without_exposing_url() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "中文项目").await;
    let node = create(&repo, Some(&root), CollectionNodeKind::Http, "request").await;
    repo.save(SaveCollectionDefinitionRequest {
        websocket: None,
        http: None,
        configuration:
            crate::modules::api_collections::configuration::CollectionConfiguration::defaults(
                CollectionNodeKind::Http,
            ),
        node_id: node.id.clone(),
        expected_revision: 1,
        name: node.name.clone(),
        method: CollectionHttpMethod::Get,
        url: "https://localhost/Needle?token=secret-fixture".into(),
    })
    .await
    .unwrap();
    for query in ["needle", "SECRET-fixture", "REQUEST", "中文"] {
        let page = repo
            .search(SearchCollectionNodesRequest {
                query: query.into(),
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(page.next_cursor.is_none());
        let json = serde_json::to_string(&page).unwrap();
        assert!(!json.contains("secret-fixture"));
    }
    sqlx::query("DELETE FROM api_collection_urls WHERE node_id=?")
        .bind(&node.id)
        .execute(repo.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(
        repo.search(SearchCollectionNodesRequest {
            query: "needle".into(),
            cursor: None
        })
        .await
        .unwrap()
        .items
        .len(),
        1
    );
    assert_eq!(
        repo.search(SearchCollectionNodesRequest {
            query: "\n".into(),
            cursor: None
        })
        .await
        .unwrap_err()
        .code,
        "collection.invalid_search"
    );
    assert_eq!(
        repo.paths(vec![node.id; 33]).await.unwrap_err().code,
        "collection.tab_limit"
    );
    db.pool_handle().unwrap().close().await;
}

#[tokio::test]
async fn search_paginates_without_duplicates_and_mutation_log_is_bounded() {
    let (_dir, db, repo) = fixture().await;
    let root = create(&repo, None, CollectionNodeKind::Collection, "root").await;
    for index in 0..55 {
        create(
            &repo,
            Some(&root),
            CollectionNodeKind::Http,
            &format!("match{index}"),
        )
        .await;
    }
    let first = repo
        .search(SearchCollectionNodesRequest {
            query: "match".into(),
            cursor: None,
        })
        .await
        .unwrap();
    assert_eq!(first.items.len(), 50);
    assert!(first.next_cursor.is_some());
    let second = repo
        .search(SearchCollectionNodesRequest {
            query: "match".into(),
            cursor: first.next_cursor,
        })
        .await
        .unwrap();
    assert_eq!(second.items.len(), 5);
    assert!(second.next_cursor.is_none());
    let ids: HashSet<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|path| &path.node.id)
        .collect();
    assert_eq!(ids.len(), 55);
    repo.release_secrets(ids.into_iter().cloned().collect())
        .await
        .unwrap();
    let mut node = root;
    for index in 0..260 {
        node = repo
            .mutate_navigation(mutation(
                &node,
                CollectionNavigationAction::Rename {
                    name: format!("root{index}"),
                },
            ))
            .await
            .unwrap()
            .node
            .unwrap();
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_mutations")
        .fetch_one(repo.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(count, 256);
    db.pool_handle().unwrap().close().await;
}
