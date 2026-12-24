use super::*;

const TIBO_PROMPT: &str = "看一下推特上 tibo 有没有说什么时候又要 GPT额度 重置了";
const TIBO_URL: &str = "https://x.com/thsottiaux";
const PARALLEL_PROMPT: &str = "并行校验登录图片验证码（栈回归夹具）";
const TIMELINE: &str = "本地夹具：Tibo 未公布下一次额度重置时间。";

pub(super) fn delta(body: &Value) -> Option<Value> {
    let messages = body["messages"].as_array()?;
    if !messages.iter().any(|m| m["role"] == "user" && m["content"] == TIBO_PROMPT) {
        return None;
    }
    let result = messages.iter().rev().find(|m| m["role"] == "tool");
    let browse = json!({"action":"browse","id":"user/ego-browser","url":TIBO_URL});
    let (id, request) = match result.and_then(|m| m["tool_call_id"].as_str()) {
        Some("tibo-browse" | "tibo-browse-recovered")
            if result.is_some_and(|m| m["content"].as_str().is_some_and(|s| s.contains(TIMELINE))) =>
        {
            return Some(json!({"role":"assistant","content":TIMELINE}));
        }
        Some("tibo-browse") => ("tibo-browse-recovered", browse),
        Some("tibo-activate") => ("tibo-browse", browse),
        _ => ("tibo-activate", json!({"action":"activate","id":"user/ego-browser"})),
    };
    Some(json!({"role":"assistant","tool_calls":[{
        "index":0,"id":id,"type":"function",
        "function":{"name":"skills","arguments":json!({"request":request}).to_string()}
    }]}))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled Windows Agent, WSL, and an isolated Ego CLI fixture profile"]
async fn windows_agent_stack_handles_tibo_parallel_project_and_host_restart() {
    let home = std::env::home_dir().unwrap();
    assert!(home.starts_with(std::env::temp_dir()) && home.join(".tibo-stack-fixture").is_file());
    let entered = home.join("browser-entries");
    let browser_release = home.join("browser-release");
    assert!(!entered.exists() && !browser_release.exists());

    let project_ready = Arc::new(Notify::new());
    let project_release = Arc::new(Notify::new());
    let (base, _, server) =
        gated_provider(Some((project_ready.clone(), project_release.clone()))).await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128_000,
        512,
    )
    .await;
    let browser = conversation(&chat, true, &model.id).await;
    let group = chat
        .create_group(CreateAiChatGroupRequest {
            remote_project: None,
            existing_directory: None,
            create_directory: false,
            parent_directory: chat.select_project_parent(root.path().to_owned()).unwrap(),
            existing_group_id: None,
            name: "Parallel verification".into(),
        })
        .await
        .unwrap();
    let project = chat.create_conversation(CreateAiChatConversationRequest {
        agent_mode: true,
        title: Some("Parallel verification".into()),
        group_id: Some(group.id),
        model_config_id: Some(model.id),
    }).await.unwrap();
    let mut browser_request = request(&browser.id, TIBO_PROMPT);
    browser_request.command_permission = AgentCommandPermission::FullAccess;
    let task = chat.start_generation(ai.clone(), None, browser_request, Channel::new(|_| Ok(())))
        .await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !entered.is_file() {
            let message = chat.message(&task.assistant_message_id).await.unwrap();
            assert_eq!(message.status, AiChatMessageStatus::Streaming, "{message:?}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }).await.expect("browser subprocess did not enter the page fixture");

    let parallel = chat.start_generation(
        ai, None, request(&project.id, PARALLEL_PROMPT), Channel::new(|_| Ok(())),
    ).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), project_ready.notified())
        .await.expect("parallel project verification did not reach its committed receipt");

    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_agent_operations WHERE task_id=? AND name='skills.browse' AND receipt IS NULL",
    ).bind(&task.task_id).fetch_one(chat.pool().unwrap()).await.unwrap();
    assert_eq!(pending, 1);
    // Capture the durable state with the browse in flight and the project receipt committed.
    let copy = tempfile::tempdir().unwrap();
    let database = copy.path().join("restart.sqlite");
    sqlx::query("VACUUM INTO ?").bind(database.to_str().unwrap())
        .execute(chat.pool().unwrap()).await.unwrap();

    std::fs::write(&browser_release, "").unwrap();
    project_release.notify_one();
    let (answer, report) = tokio::join!(
        terminal_message(&chat, &task), terminal_message(&chat, &parallel),
    );
    assert_browser_answer(&answer, "tibo-browse");
    assert_eq!(report.status, AiChatMessageStatus::Completed, "{report:?}");
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert_eq!(std::fs::read_to_string(&entered).unwrap().lines().count(), 1);

    let persistence = Persistence::for_test(&database, Arc::new(TestDataProtector)).await;
    let fresh = AiChatService::new(
        &persistence, copy.path(), TaskRegistry::default(), Arc::new(Semaphore::new(4)), None,
    );
    let ai = Arc::new(AiService::new(AiRepository::from_persistence(&persistence)).unwrap());
    fresh.recover_interrupted().await.unwrap();
    fresh.resume_agent_tasks(ai).await.unwrap();
    let (answer, report) = tokio::join!(
        terminal_message(&fresh, &task), terminal_message(&fresh, &parallel),
    );
    fresh.shutdown();
    fresh.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;

    assert_browser_answer(&answer, "tibo-browse-recovered");
    let unavailable = answer.tool_calls.iter().find(|c| c.id == "tibo-browse").unwrap();
    assert!(unavailable.output.as_deref().is_some_and(|text| text.contains("ai.agent_operation_uncertain")));
    assert_eq!(report.status, AiChatMessageStatus::Completed, "{report:?}");
    assert_eq!(report.tool_calls.iter().filter(|c| c.id == "verify-1").count(), 1);
    assert_eq!(std::fs::read_to_string(entered).unwrap().lines().count(), 2);
}

fn assert_browser_answer(message: &AiChatMessage, id: &str) {
    assert_eq!(message.status, AiChatMessageStatus::Completed, "{message:?}");
    assert!(message.content.contains(TIMELINE), "{message:?}");
    let call = message.tool_calls.iter().find(|c| c.id == id).unwrap();
    assert_eq!(call.status, AgentToolStatus::Completed, "{call:?}");
    let receipt: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
    assert_eq!(receipt["page"]["url"], TIBO_URL);
    assert_eq!(receipt["page"]["text"], TIMELINE);
}
