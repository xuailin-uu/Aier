use super::*;
use crate::modules::api_capture::domain::CaptureRecord;

fn fixture() -> (tempfile::TempDir, CaptureHistoryRepository) {
    let dir = tempfile::tempdir().unwrap();
    let repo = CaptureHistoryRepository::for_test(dir.path(), Arc::new(Semaphore::new(4)));
    (dir, repo)
}
fn session(days_ago: i64) -> CaptureHistorySession {
    let date = (chrono::Utc::now() - chrono::Duration::days(days_ago)).to_rfc3339();
    let record: CaptureRecord = serde_json::from_value(serde_json::json!({
        "summary": {"collectionSource":null,"id":1,"method":"POST","url":"https://example.test/items?key=private-fixture","protocol":"HTTP/2","status":200,"state":"completed","serverAddress":"127.0.0.1:443","application":null,"durationMs":2,"size":2,"contentType":"text/plain","startedAt":date,"favorite":false,"highlight":"none"},
        "requestProtocol":"HTTP/2","requestHeaders":[{"name":"Authorization","value":"private-fixture"}],"responseHeaders":[],"requestBody":"private-fixture","responseBody":"ok","requestTruncated":false,"responseTruncated":false,"requestBinary":false,"responseBinary":false,"error":null
    })).unwrap();
    CaptureHistorySession {
        entry: CaptureHistoryEntry {
            id: uuid::Uuid::new_v4().to_string(),
            name: "捕获会话".into(),
            started_at: date,
            count: 1,
        },
        records: vec![record],
    }
}
#[tokio::test]
async fn encrypted_sessions_survive_reopen_rename_and_atomic_batch_delete() {
    let (dir, repo) = fixture();
    let first = session(0);
    let id = first.entry.id.clone();
    let second = session(0);
    let other = second.entry.id.clone();
    repo.append(first.clone()).await.unwrap();
    repo.append(first).await.unwrap(); // lifecycle retry does not duplicate
    repo.append(second).await.unwrap();
    assert_eq!(repo.list().await.unwrap().len(), 2);
    let bytes = std::fs::read(&repo.path).unwrap();
    assert!(
        !bytes
            .windows(b"private-fixture".len())
            .any(|value| value == b"private-fixture")
    );
    repo.mutate(CaptureHistoryMutation::Rename {
        id: id.clone(),
        name: "  新名称  ".into(),
    })
    .await
    .unwrap();
    let reopened = CaptureHistoryRepository::for_test(dir.path(), Arc::new(Semaphore::new(4)));
    let restored = reopened.detail(id.clone()).await.unwrap();
    assert_eq!(restored.entry.name, "新名称");
    assert_eq!(
        restored.records[0].request_headers[0].value,
        "private-fixture"
    );
    assert_eq!(
        repo.mutate(CaptureHistoryMutation::Delete {
            ids: vec![id.clone(), "invalid".into()]
        })
        .await
        .unwrap_err()
        .code,
        "capture.invalid_history_id"
    );
    assert_eq!(repo.list().await.unwrap().len(), 2);
    repo.mutate(CaptureHistoryMutation::Delete {
        ids: vec![id.clone(), other],
    })
    .await
    .unwrap();
    assert!(reopened.list().await.unwrap().is_empty());
    assert!(reopened.detail(id).await.is_err());
}
#[tokio::test]
async fn retention_change_cleans_expired_sessions_and_survives_restart() {
    let (dir, repo) = fixture();
    repo.save_settings(CaptureHistorySettings { retention_days: 30 })
        .await
        .unwrap();
    repo.append(session(2)).await.unwrap();
    repo.append(session(0)).await.unwrap();
    assert_eq!(repo.list().await.unwrap().len(), 2);
    repo.save_settings(CaptureHistorySettings { retention_days: 1 })
        .await
        .unwrap();
    let reopened = CaptureHistoryRepository::for_test(dir.path(), Arc::new(Semaphore::new(4)));
    assert_eq!(reopened.settings().await.unwrap().retention_days, 1);
    assert_eq!(reopened.list().await.unwrap().len(), 1);
    let mut archive = repo.read().unwrap();
    archive.sessions[0].entry.started_at =
        (chrono::Utc::now() - chrono::Duration::days(3)).to_rfc3339();
    repo.write(&archive).unwrap();
    assert!(repo.list().await.unwrap().is_empty());
    assert!(repo.read().unwrap().sessions.is_empty());
}
#[tokio::test]
async fn capacity_and_input_boundaries_preserve_existing_history() {
    let (_dir, repo) = fixture();
    assert_eq!(repo.settings().await.unwrap().retention_days, 7);
    for _ in 0..MAX_SESSIONS + 1 {
        repo.append(session(0)).await.unwrap();
    }
    assert_eq!(repo.list().await.unwrap().len(), MAX_SESSIONS);
    for days in [0, 3651, u16::MAX] {
        assert!(
            repo.save_settings(CaptureHistorySettings {
                retention_days: days
            })
            .await
            .is_err()
        );
    }
    assert!(
        repo.mutate(CaptureHistoryMutation::Delete { ids: vec![] })
            .await
            .is_err()
    );
    let id = repo.list().await.unwrap()[0].id.clone();
    for name in ["", "   ", "bad\nname"] {
        assert!(
            repo.mutate(CaptureHistoryMutation::Rename {
                id: id.clone(),
                name: name.into()
            })
            .await
            .is_err()
        );
    }
    let mut huge = session(0);
    huge.records[0].response_body = "x".repeat(MAX_PLAIN);
    assert!(repo.append(huge).await.is_err());
    assert_eq!(repo.list().await.unwrap().len(), MAX_SESSIONS);
    assert_eq!(repo.settings().await.unwrap().retention_days, 7);
}
#[tokio::test]
async fn unknown_versions_and_corrupt_files_are_rejected_without_overwrite() {
    let (_dir, repo) = fixture();
    for content in [
        br#"{"version":2,"settings":{"retentionDays":7},"sessions":[]}"#.as_slice(),
        br#"{"version":1,"settings":{"retentionDays":7,"unknown":true},"sessions":[]}"#,
        b"corrupt",
    ] {
        let bytes = repo.protector.protect(content).unwrap();
        std::fs::write(&repo.path, &bytes).unwrap();
        assert!(repo.list().await.is_err());
        assert!(
            repo.save_settings(CaptureHistorySettings { retention_days: 1 })
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&repo.path).unwrap(), bytes);
    }
}
#[tokio::test]
async fn admission_is_bounded_and_shutdown_waits_for_final_archive() {
    let (_dir, repo) = fixture();
    let held = repo
        .gate
        .clone()
        .acquire_many_owned(MAX_OPERATIONS)
        .await
        .unwrap();
    assert!(matches!(repo.list().await, Err(e) if e.code == "capture.history_busy"));
    drop(held);
    repo.shutdown();
    assert!(matches!(repo.list().await, Err(e) if e.code == "capture.closing"));
    repo.append(session(0)).await.unwrap();
    repo.wait().await;
    assert_eq!(repo.read().unwrap().sessions.len(), 1);
    assert_eq!(repo.blocking.available_permits(), 4);
}

#[cfg(windows)]
#[tokio::test]
async fn windows_dpapi_archive_is_atomic_and_reopens_in_current_user_scope() {
    let dir = tempfile::tempdir().unwrap();
    let repo = CaptureHistoryRepository::new(dir.path(), Arc::new(Semaphore::new(4)));
    let saved = session(0);
    let id = saved.entry.id.clone();
    repo.append(saved).await.unwrap();
    repo.save_settings(CaptureHistorySettings { retention_days: 30 })
        .await
        .unwrap();
    let bytes = std::fs::read(&repo.path).unwrap();
    assert!(
        !bytes
            .windows(b"private-fixture".len())
            .any(|part| part == b"private-fixture")
    );
    let reopened = CaptureHistoryRepository::new(dir.path(), Arc::new(Semaphore::new(4)));
    assert_eq!(
        reopened.detail(id).await.unwrap().records[0].request_body,
        "private-fixture"
    );
    assert_eq!(reopened.settings().await.unwrap().retention_days, 30);
    repo.wait().await;
    reopened.wait().await;
}
