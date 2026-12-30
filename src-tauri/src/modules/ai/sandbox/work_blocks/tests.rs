use super::*;

fn fixture(values: &[(&str, &[u8])]) -> Record {
    let mut result = Record::default();
    for (path, bytes) in values {
        result
            .delta
            .insert(path.to_string(), Some(STANDARD.encode(bytes)));
    }
    result
}

#[test]
fn inline_images_code_and_repeated_binary_blocks_round_trip_losslessly() {
    let bytes = (0..BLOCK * 2 + 7)
        .map(|i| (i % 256) as u8)
        .collect::<Vec<_>>();
    let record = fixture(&[
        ("/work/tool.bin", &bytes),
        ("/work/a.bin", &bytes),
        ("/work/logo.png", &bytes),
        ("/work/small", b"tiny"),
        ("/project/code", &bytes),
        ("/work/current-merge", &bytes),
    ]);
    let expected = record.delta.clone();
    let (full, stored, chunks) = prepare(record).unwrap();
    assert_eq!(full.delta, expected);
    let compact: Record = serde_json::from_str(&stored).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(compact.delta.len(), 4);
    assert_eq!(compact.work_blocks.len(), 2);
    let restored = unpack(compact.work_blocks, chunks).unwrap();
    assert_eq!(restored["/work/a.bin"], STANDARD.encode(&bytes));
    assert_eq!(restored["/work/tool.bin"], STANDARD.encode(&bytes));
}

#[tokio::test]
async fn blocks_are_task_bound_atomic_and_recoverable_after_reopen() {
    let (pool, store, other) = AgentJournal::team_test_journals().await;
    sqlx::query("ALTER TABLE ai_chat_messages ADD COLUMN role TEXT DEFAULT 'assistant'")
        .execute(&pool)
        .await
        .unwrap();
    let slots = Arc::new(Semaphore::new(1));
    let token = CancellationToken::new();
    let scope = Scope {
        project: None,
        store: &store,
        slots: slots.clone(),
        cancellation: &token,
    };
    let mut empty = Sandbox::default();
    empty.initialize(&scope).await.unwrap();
    let big = vec![8u8; BLOCK * 2 + 23];
    for (call, path) in [("one", "/work/a.bin"), ("two", "/work/b.bin")] {
        let id = mutation_key(call);
        store
            .begin_operation(&id, "sandbox.change", &json!({"tool":"execute","id":call}))
            .await
            .unwrap();
        finish(&scope, &id, fixture(&[(path, &big)])).await.unwrap();
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai_agent_operations WHERE name='sandbox.payload'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 2);
    let key: String = sqlx::query_scalar(
        "SELECT substr(call_id,9) FROM ai_agent_operations WHERE name='sandbox.payload' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        other.work_chunks(&[&key]).await.unwrap_err().code,
        "ai.agent_work_data_invalid"
    );
    let mut restored = Sandbox::default();
    restored.restore_saved(&store, slots.clone()).await.unwrap();
    assert_eq!(restored.files["/work/b.bin"], STANDARD.encode(&big));
    let diff = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        Sandbox::diff_snapshot(&pool, "history".into(), "m1".into(), "one".into()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(diff.files["/work/a.bin"], STANDARD.encode(&big));
    assert!(!diff.files.contains_key("/work/b.bin"));
    sqlx::query(
        "UPDATE ai_agent_operations SET receipt='[\"eA==\",false]' WHERE name='sandbox.payload'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut corrupted = Sandbox::default();
    assert_eq!(
        corrupted
            .restore_saved(&store, slots.clone())
            .await
            .unwrap_err()
            .code,
        "ai.agent_work_data_invalid"
    );
    assert!(!corrupted.loaded);
    store
        .begin_operation("duplicate", "sandbox.change", &json!({"tool":"run"}))
        .await
        .unwrap();
    assert!(
        finish(&scope, "duplicate", fixture(&[("/work/c.bin", &big)]))
            .await
            .is_err()
    );
    let rolled_back: bool = sqlx::query_scalar(
        "SELECT receipt IS NULL FROM ai_agent_operations WHERE call_id='duplicate'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(rolled_back);
    sqlx::query("DELETE FROM ai_agent_operations WHERE name='sandbox.payload'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        Sandbox::default()
            .restore_saved(&store, slots)
            .await
            .unwrap_err()
            .code,
        "ai.agent_work_data_invalid"
    );
}

#[tokio::test]
async fn later_inline_replacement_and_deletion_win_over_old_deduplicated_files() {
    let (pool, store, _) = AgentJournal::team_test_journals().await;
    let slots = Arc::new(Semaphore::new(1));
    let token = CancellationToken::new();
    let scope = Scope {
        project: None,
        store: &store,
        slots: slots.clone(),
        cancellation: &token,
    };
    Sandbox::default().initialize(&scope).await.unwrap();
    store
        .begin_operation("one", "sandbox.change", &json!({}))
        .await
        .unwrap();
    let big = vec![9u8; 9000];
    finish(
        &scope,
        "one",
        fixture(&[("/work/a", &big), ("/work/b", &big)]),
    )
    .await
    .unwrap();
    store
        .begin_operation("two", "sandbox.change", &json!({}))
        .await
        .unwrap();
    let mut updated = fixture(&[("/work/a", b"small")]);
    updated.delta.insert("/work/b".into(), None);
    finish(&scope, "two", updated).await.unwrap();
    let mut restored = Sandbox::default();
    restored.restore_saved(&store, slots).await.unwrap();
    assert_eq!(restored.files.len(), 1);
    assert_eq!(restored.files["/work/a"], STANDARD.encode(b"small"));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires an explicit isolated sample containing only toolchain data"]
async fn durable_toolchain_replay_measures_actual_storage_and_recovery() {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    let file = std::env::var_os("TOOLBOX_WORK_SAMPLE").unwrap();
    let mode = std::env::var("TOOLBOX_WORK_MODE").unwrap();
    assert!(matches!(mode.as_str(), "prior" | "compact"));
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.sqlite");
    let wal = dir.path().join("journal.sqlite-wal");
    let options = SqliteConnectOptions::new()
        .filename(&db)
        .journal_mode(SqliteJournalMode::Wal)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, thread_id TEXT, assistant_id TEXT, charged_bytes INTEGER);
             CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, conversation_id TEXT, agent_task_id TEXT, status TEXT);
             CREATE TABLE ai_agent_operations(task_id TEXT, call_id TEXT, name TEXT, arguments TEXT, receipt TEXT, PRIMARY KEY(task_id,call_id));
             INSERT INTO ai_agent_runs VALUES('job','history','m1',0);
             INSERT INTO ai_chat_messages VALUES('m1','history','job','streaming');")
        .execute(&pool).await.unwrap();
    let store = AgentJournal::new(&pool, "history", "job");
    let slots = Arc::new(Semaphore::new(1));
    let token = CancellationToken::new();
    let scope = Scope {
        project: None,
        store: &store,
        slots: slots.clone(),
        cancellation: &token,
    };
    Sandbox::default().initialize(&scope).await.unwrap();
    let mut sizes = vec![];
    let mut expected = Files::new();
    for pass in 1..=2 {
        let id = format!("cmd-{pass}");
        let (data, failed): (String, bool) =
            serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(&file).unwrap()))
                .unwrap();
        assert!(!failed);
        let record: Record = serde_json::from_str(&data).unwrap();
        drop(data);
        assert!(
            record
                .delta
                .iter()
                .all(|(path, value)| eligible(path) && value.is_some())
        );
        if pass == 1 {
            for (path, value) in &record.delta {
                expected.insert(path.clone(), digest(value.as_ref().unwrap().as_bytes()));
            }
        }
        let start = std::time::Instant::now();
        store
            .begin_operation(&id, "sandbox.change", &json!({"tool":"execute","id":pass}))
            .await
            .unwrap();
        if mode == "prior" {
            store
                .finish_operation(&id, &serde_json::to_string(&record).unwrap(), false)
                .await
                .unwrap();
        } else {
            finish(&scope, &id, record).await.unwrap();
        }
        let write_ms = start.elapsed().as_millis() as u64;
        let bytes: i64 = sqlx::query_scalar(
            "SELECT SUM(length(CAST(receipt AS BLOB))) FROM ai_agent_operations",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ai_agent_operations WHERE name='sandbox.payload'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        sizes.push(json!({"mode":mode,"pass":pass,"writeMs":write_ms,"receiptBytes":bytes,"blocks":count,
          "walBytes":std::fs::metadata(&wal).map_or(0,|m|m.len()),"dbBytes":std::fs::metadata(&db).unwrap().len()}));
    }
    pool.close().await;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let store = AgentJournal::new(&pool, "history", "job");
    let start = std::time::Instant::now();
    let mut recovered = Sandbox::default();
    recovered.restore_saved(&store, slots).await.unwrap();
    let ms = start.elapsed().as_millis() as u64;
    let actual: Files = recovered
        .files
        .iter()
        .map(|(p, v)| (p.clone(), digest(v.as_bytes())))
        .collect();
    assert_eq!(expected, actual);
    println!(
        "WORK_SAMPLE {}",
        json!({"samples":sizes,"files":actual.len(),"restoreMs":ms,"mode":mode})
    );
    pool.close().await;
}
