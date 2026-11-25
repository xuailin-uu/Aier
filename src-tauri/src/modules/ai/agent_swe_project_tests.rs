//! One frozen T08 case through the Windows conversation service. The grader
//! owns the fixture, hidden tests and two deliberate process-loss boundaries.
use super::*;
use std::{fs, path::Path};

fn stream_events(run: &Path) -> Channel<AiChatStreamEvent> {
    let events = run.join("terminal.jsonl");
    Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            let state = &event["payload"]["type"];
            if matches!(state.as_str(), Some("completed" | "failed" | "cancelled")) {
                let mut file = fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&events)
                    .unwrap();
                writeln!(file, "{}", json!({"task":event["taskId"],"state":state})).unwrap();
            }
        }
        Ok(())
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated NTFS acceptance project and live development model required"]
async fn live_t08_project_case() {
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    let run = std::path::PathBuf::from(std::env::var_os("TOOLBOX_T08_CASE_DIR").unwrap());
    let case: Value = serde_json::from_slice(&fs::read(run.join("case.json")).unwrap()).unwrap();
    let resume = std::env::var_os("TOOLBOX_T08_RESUME").is_some();
    let evidence_path = run.join("generation.jsonl");
    let mut evidence = fs::OpenOptions::new()
        .create_new(!resume)
        .append(true)
        .open(&evidence_path)
        .unwrap();
    let protector = Arc::new(crate::infrastructure::protection::UserDataProtector);
    let _directory;
    let (chat, task_id, message_id, deadline) = if resume {
        let head = fs::read_to_string(&evidence_path).unwrap();
        let state: Value = serde_json::from_str(head.lines().next().unwrap()).unwrap();
        let dir = Path::new(state["stateDir"].as_str().unwrap());
        assert!(
            dir.canonicalize()
                .unwrap()
                .starts_with(run.join("scratch").canonicalize().unwrap())
        );
        let persistence = Persistence::for_test(&dir.join("agent.sqlite"), protector).await;
        let fresh = AiChatService::new(
            &persistence,
            dir,
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
            None,
        );
        let ai = Arc::new(AiService::new(AiRepository::from_persistence(&persistence)).unwrap());
        fresh.recover_interrupted().await.unwrap();
        fresh.resume_agent_tasks(ai).await.unwrap();
        fresh
            .subscribe(
                SubscribeAiChatTaskRequest {
                    conversation_id: state["thread"].as_str().unwrap().into(),
                },
                stream_events(&run),
            )
            .await
            .unwrap();
        (
            fresh,
            state["task"].as_str().unwrap().to_owned(),
            state["assistant"].as_str().unwrap().to_owned(),
            state["deadline"].as_i64().unwrap(),
        )
    } else {
        let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").unwrap());
        let (directory, chat, ai, model, _) = project_model_fixture(
            &std::env::var("OPENAI_BASE_URL").unwrap(),
            &key,
            &std::env::var("MODEL").unwrap(),
            AiApiFormat::ChatCompletions,
            protector,
            65536,
            8192,
        )
        .await;
        let group = chat.bind_scope(run.join("project")).await.unwrap();
        let conv = chat
            .create_conversation(CreateAiChatConversationRequest {
                agent_mode: true,
                group_id: Some(group.id),
                model_config_id: Some(model.id),
                title: Some(case["id"].as_str().unwrap().to_owned()),
            })
            .await
            .unwrap();
        let deadline = chrono::Utc::now().timestamp() + 540;
        let task = chat
            .start_generation(
                ai,
                None,
                request(&conv.id, case["prompt"].as_str().unwrap()),
                stream_events(&run),
            )
            .await
            .unwrap();
        writeln!(evidence, "{}", json!({"case":case["id"],"task":task.task_id,"assistant":task.assistant_message_id,
            "thread":conv.id,"model":model.model_id,"deadline":deadline,"stateDir":directory.path()})).unwrap();
        evidence.sync_all().unwrap();
        _directory = directory;
        (chat, task.task_id, task.assistant_message_id, deadline)
    };
    let remaining = (deadline - chrono::Utc::now().timestamp()).max(0) as u64;
    let outcome = tokio::time::timeout(Duration::from_secs(remaining), async {
        loop {
            let message = chat.message(&message_id).await.unwrap();
            if message.status != AiChatMessageStatus::Streaming {
                break;
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    })
    .await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let message = chat.message(&message_id).await.unwrap();
    let pool = chat.pool().unwrap();
    let failure: Option<String> =
        sqlx::query_scalar("SELECT agent_failure_code FROM ai_chat_messages WHERE id=?")
            .bind(&message_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let (checks, checkpoints): (i64, i64) = sqlx::query_as(
        "SELECT
        (SELECT COUNT(*) FROM ai_agent_operations WHERE task_id=? AND name='sandbox.verify'),
        (SELECT COUNT(*) FROM ai_agent_checkpoints WHERE task_id=?)",
    )
    .bind(&task_id)
    .bind(&task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT call_id,receipt FROM ai_agent_operations
        WHERE task_id=? AND name='sandbox.change' AND json_type(receipt)='array' ORDER BY rowid",
    )
    .bind(&task_id)
    .fetch_all(pool)
    .await
    .unwrap();
    let mut staged = std::collections::BTreeMap::new();
    for (_, packed) in rows {
        let (body, failed): (String, bool) = serde_json::from_str(&packed).unwrap();
        if failed {
            continue;
        }
        let record: Value = serde_json::from_str(&body).unwrap();
        if let Some(delta) = record["delta"].as_object() {
            for (path, data) in delta.iter().filter(|(p, _)| p.starts_with("/project/")) {
                staged.insert(path.clone(), data.clone());
            }
        }
    }
    fs::write(
        run.join("candidates.json"),
        serde_json::to_vec(&staged).unwrap(),
    )
    .unwrap();
    writeln!(evidence, "{}", json!({"timedOut":outcome.is_err(),"checks":checks,"checkpoints":checkpoints,"failureCode":failure,"message":message})).unwrap();
    evidence.sync_all().unwrap();
    assert!(outcome.is_ok(), "case exceeded the shared deadline");
}
