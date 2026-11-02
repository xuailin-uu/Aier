use super::*;
use crate::infrastructure::protection::TestDataProtector;
use crate::modules::api_collections::{history::*, http_domain::*};
async fn fixture() -> (
    tempfile::TempDir,
    Persistence,
    ApiCollectionRepository,
    CollectionNode,
) {
    let dir = tempfile::tempdir().unwrap();
    let db =
        Persistence::for_test(&dir.path().join("records.db"), Arc::new(TestDataProtector)).await;
    let repo = ApiCollectionRepository::new(&db, Arc::new(Semaphore::new(4)));
    let root = repo
        .create(CreateCollectionNodeRequest {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: "记录".into(),
        })
        .await
        .unwrap();
    (dir, db, repo, root)
}
fn record() -> (CollectionHistoryEntry, StoredHistory) {
    (
        CollectionHistoryEntry {
            id: uuid::Uuid::new_v4().to_string(),
            node_id: None,
            name: "请求".into(),
            method: CollectionHttpMethod::Get,
            target: "http://localhost".into(),
            state: CollectionHttpState::Completed,
            status: Some(200),
            started_at: chrono::Utc::now().to_rfc3339(),
            duration_ms: 1,
            received_bytes: 2,
        },
        StoredHistory {
            schema_version: 1,
            request_url: "http://localhost/?token=private".into(),
            public_request_url: "http://localhost/?token=<redacted>".into(),
            suggestion_url: None,
            request_headers: vec![StoredHistoryHeader {
                name: "Authorization".into(),
                value: "private".into(),
                secret: true,
            }],
            request_body: "<redacted>".into(),
            request_truncated: false,
            response_headers: vec![],
            response_body: "ok".into(),
            response_encoding: CollectionHttpBodyEncoding::Text,
            response_truncated: false,
            failure: None,
        },
    )
}
#[tokio::test]
async fn global_request_history_lists_safe_urls_and_deletes_only_selected_ids() {
    let (_dir, db, repo, root) = fixture().await;
    let second_root = repo
        .create(CreateCollectionNodeRequest {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: "第二个集合".into(),
        })
        .await
        .unwrap();
    let (first, payload) = record();
    let id = first.id.clone();
    repo.append_history(&root.id, first, payload).await.unwrap();
    let (second, payload) = record();
    let other = second.id.clone();
    repo.append_history(&second_root.id, second, payload)
        .await
        .unwrap();
    let page = repo.all_history_page(0, 1).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.next_offset, Some(1));
    assert!(page.items[0].url.contains("redacted"));
    assert!(!page.items[0].url.contains("private"));
    let page2 = repo.all_history_page(1, 1).await.unwrap();
    assert_ne!(page.items[0].entry.id, page2.items[0].entry.id);
    assert!(repo.all_history_page(0, 51).await.is_err());
    assert!(
        repo.all_history_page(MAX_HISTORY_ENTRIES + 1, 25)
            .await
            .is_err()
    );
    assert!(
        repo.delete_history(vec![id.clone(), "bad".into()])
            .await
            .is_err()
    );
    assert_eq!(repo.all_history_page(0, 25).await.unwrap().total, 2);
    repo.delete_history(vec![id.clone()]).await.unwrap();
    assert!(repo.history_detail(root.id, id.clone()).await.is_err());
    assert_eq!(
        repo.history_detail(second_root.id, other)
            .await
            .unwrap()
            .entry
            .name,
        "请求"
    );
    repo.delete_history(vec![id]).await.unwrap(); // repeat delete is idempotent
    assert_eq!(repo.all_history_page(0, 25).await.unwrap().total, 1);
    db.close().await;
}
#[tokio::test]
async fn history_protects_details_scopes_pages_and_safe_hints() {
    let (_dir, db, repo, root) = fixture().await;
    let (entry, payload) = record();
    let id = entry.id.clone();
    repo.append_history(&root.id, entry, payload).await.unwrap();
    let page = repo
        .history_page(ListCollectionHistoryRequest {
            collection_id: root.id.clone(),
            offset: 0,
            limit: 25,
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].target, "http://localhost");
    let detail = repo
        .history_detail(root.id.clone(), id.clone())
        .await
        .unwrap();
    assert!(!detail.request_url.contains("private"));
    assert_eq!(detail.request_headers[0].value, "<redacted>");
    assert!(
        repo.history_urls(root.id.clone(), String::new())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        repo.history_detail(uuid::Uuid::new_v4().to_string(), id)
            .await
            .is_err()
    );
    assert!(
        repo.history_page(ListCollectionHistoryRequest {
            collection_id: root.id.clone(),
            offset: 0,
            limit: 51
        })
        .await
        .is_err()
    );
    let (entry, mut payload) = record();
    payload.request_url = "http://localhost/search?q=safe".into();
    payload.public_request_url = payload.request_url.clone();
    payload.suggestion_url = Some(payload.request_url.clone());
    repo.append_history(&root.id, entry, payload).await.unwrap();
    assert_eq!(
        repo.history_urls(root.id.clone(), "http://localhost/s".into())
            .await
            .unwrap()
            .len(),
        1
    );
    let bytes: Vec<u8> = sqlx::query_scalar(
        "SELECT protected_payload FROM api_collection_history WHERE collection_id=? LIMIT 1",
    )
    .bind(&root.id)
    .fetch_one(repo.pool().unwrap())
    .await
    .unwrap();
    assert!(!bytes.windows(7).any(|value| value == b"private"));
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
}
#[tokio::test]
async fn history_evicts_before_crossing_collection_global_and_byte_limits() {
    let (_dir, db, repo, root) = fixture().await;
    let other = repo
        .create(CreateCollectionNodeRequest {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: "另一集合".into(),
        })
        .await
        .unwrap();
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000) INSERT INTO api_collection_history SELECT printf('seed-%05d',i),CASE WHEN i<=1000 THEN ? ELSE ? END,NULL,'请求','GET','http://localhost','completed',200,printf('2020-%05d',i),1,2,1,X'00',X'00' FROM n").bind(&root.id).bind(&other.id).execute(repo.pool().unwrap()).await.unwrap();
    let (e, p) = record();
    repo.append_history(&root.id, e, p).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_history")
        .fetch_one(repo.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(count, 10000);
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_history WHERE collection_id=?")
            .bind(&root.id)
            .fetch_one(repo.pool().unwrap())
            .await
            .unwrap();
    assert_eq!(count, 1000);
    sqlx::query("DELETE FROM api_collection_history")
        .execute(repo.pool().unwrap())
        .await
        .unwrap();
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<128) INSERT INTO api_collection_history SELECT printf('big-%05d',i),?,NULL,'请求','GET','http://localhost','completed',200,printf('2020-%05d',i),1,2,1,zeroblob(49152),zeroblob(1048576) FROM n").bind(&root.id).execute(repo.pool().unwrap()).await.unwrap();
    let (e, p) = record();
    repo.append_history(&root.id, e, p).await.unwrap();
    let bytes: i64 = sqlx::query_scalar(
        "SELECT SUM(length(protected_payload)+length(protected_url)) FROM api_collection_history",
    )
    .fetch_one(repo.pool().unwrap())
    .await
    .unwrap();
    assert!(bytes <= MAX_HISTORY_BYTES as i64);
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
}
#[tokio::test]
async fn cookies_obey_domain_path_secure_expiry_and_session_restart() {
    let (dir, db, repo, root) = fixture().await;
    let url = reqwest::Url::parse("https://api.example.com/a/start").unwrap();
    repo.store_cookies(
        &root.id,
        &url,
        vec![
            "host=session; Path=/a".into(),
            "wide=domain; Domain=example.com; Path=/".into(),
            "secure=only; Secure; Path=/".into(),
            "gone=no; Max-Age=0; Path=/".into(),
            "wrong=no; Domain=other.com".into(),
            "psl=no; Domain=com".into(),
            "__Host-bad=no; Secure; Domain=example.com; Path=/".into(),
            "__Host-good=yes; Secure; Path=/".into(),
        ],
    )
    .await
    .unwrap();
    let values = repo.request_cookies(&root.id, &url).await.unwrap().unwrap();
    assert!(
        values.contains("host=session")
            && values.contains("secure=only")
            && values.contains("__Host-good=yes")
    );
    assert!(!values.contains("no"));
    let sub = reqwest::Url::parse("https://sub.api.example.com/a").unwrap();
    let values = repo.request_cookies(&root.id, &sub).await.unwrap().unwrap();
    assert_eq!(values, "wide=domain");
    let plain = reqwest::Url::parse("http://api.example.com/outside").unwrap();
    assert_eq!(
        repo.request_cookies(&root.id, &plain)
            .await
            .unwrap()
            .unwrap(),
        "wide=domain"
    );
    assert!(
        repo.request_cookies(&uuid::Uuid::new_v4().to_string(), &url)
            .await
            .unwrap()
            .is_none()
    );
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
    let db =
        Persistence::for_test(&dir.path().join("records.db"), Arc::new(TestDataProtector)).await;
    let repo = ApiCollectionRepository::new(&db, Arc::new(Semaphore::new(4)));
    assert!(
        repo.request_cookies(&root.id, &url)
            .await
            .unwrap()
            .unwrap()
            .contains("host=session")
    );
    repo.store_cookies(
        &root.id,
        &url,
        vec!["host=remove; Max-Age=0; Path=/a".into()],
    )
    .await
    .unwrap();
    assert!(
        !repo
            .request_cookies(&root.id, &url)
            .await
            .unwrap()
            .unwrap()
            .contains("host=")
    );
    repo.clear_cookies(root.id.clone()).await.unwrap();
    assert!(
        repo.request_cookies(&root.id, &url)
            .await
            .unwrap()
            .is_none()
    );
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
}
#[tokio::test]
async fn closing_rejects_public_reads_but_drains_owned_finalizers() {
    let (_dir, db, repo, root) = fixture().await;
    let operation = repo.admit().unwrap();
    repo.shutdown();
    assert!(repo.admit().is_err());
    let (e, p) = record();
    repo.append_history(&root.id, e, p).await.unwrap();
    let waiting = tokio::spawn({
        let repo = repo.clone();
        async move {
            repo.wait_for_shutdown().await;
        }
    });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    drop(operation);
    waiting.await.unwrap();
    assert!(repo.operations.is_closed());
    assert!(repo.jobs.is_empty());
    db.close().await;
}

#[tokio::test]
async fn cookie_global_budget_and_insecure_overwrite_are_enforced() {
    let (_dir, db, repo, root) = fixture().await;
    let other = repo
        .create(CreateCollectionNodeRequest {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: "Cookie 预算".into(),
        })
        .await
        .unwrap();
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1000) INSERT INTO api_collection_cookies SELECT printf('old-%05d',i),?,'2020',1,X'00' FROM n").bind(&other.id).execute(repo.pool().unwrap()).await.unwrap();
    let secure = reqwest::Url::parse("https://api.example.com/a/start").unwrap();
    repo.store_cookies(
        &root.id,
        &secure,
        vec![
            "secure=original; Secure; Path=/".into(),
            "default=path".into(),
        ],
    )
    .await
    .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_cookies")
        .fetch_one(repo.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(count, 1000);
    let plain = reqwest::Url::parse("http://api.example.com/a/start").unwrap();
    repo.store_cookies(
        &root.id,
        &plain,
        vec![
            "secure=overwritten; Path=/".into(),
            "injected=bad; Secure; Path=/".into(),
            "bad=domain; Domain=other.com".into(),
        ],
    )
    .await
    .unwrap();
    let cookies = repo
        .request_cookies(&root.id, &secure)
        .await
        .unwrap()
        .unwrap();
    assert!(cookies.contains("secure=original") && cookies.contains("default=path"));
    assert!(
        !cookies.contains("overwritten")
            && !cookies.contains("injected")
            && !cookies.contains("bad=")
    );
    assert!(
        !repo
            .request_cookies(
                &root.id,
                &reqwest::Url::parse("https://api.example.com/other").unwrap()
            )
            .await
            .unwrap()
            .unwrap()
            .contains("default=")
    );
    repo.shutdown();
    repo.wait_for_shutdown().await;
    db.close().await;
}
