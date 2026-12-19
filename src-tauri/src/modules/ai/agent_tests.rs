use super::*;
use crate::infrastructure::ai_repository::{AiModelInput, AiRepository};
use crate::infrastructure::protection::TestDataProtector;
use crate::modules::ai::agent::{AgentAction, AgentToolStatus, ControlAgentRequest};
use crate::modules::ai::domain::{
    AiApiFormat, AiModel, AiModelCategory, AiModelConfig, GenerationDefaults,
};
use crate::modules::mcp_plugins::MAX_TOOL_ARGUMENT_BYTES;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) async fn fixture(
    base_url: &str,
) -> (
    tempfile::TempDir,
    AiChatService,
    Arc<AiService>,
    AiModel,
    AiModel,
) {
    model_fixture(
        base_url,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
    )
    .await
}

async fn model_fixture(
    base_url: &str,
    api_key: &str,
    model_name: &str,
    format: AiApiFormat,
    protector: Arc<dyn crate::infrastructure::protection::DataProtector>,
) -> (
    tempfile::TempDir,
    AiChatService,
    Arc<AiService>,
    AiModel,
    AiModel,
) {
    project_model_fixture(base_url, api_key, model_name, format, protector, 16384, 512).await
}

async fn project_model_fixture(
    base_url: &str,
    api_key: &str,
    model_name: &str,
    format: AiApiFormat,
    protector: Arc<dyn crate::infrastructure::protection::DataProtector>,
    context_window: u32,
    max_tokens: u32,
) -> (
    tempfile::TempDir,
    AiChatService,
    Arc<AiService>,
    AiModel,
    AiModel,
) {
    let directory = tempfile::tempdir().expect("temporary directory");
    let persistence =
        Persistence::for_test(&directory.path().join("agent.sqlite"), protector).await;
    let repository = AiRepository::from_persistence(&persistence);
    let provider = repository
        .create_provider("Mock", None, base_url, format, api_key)
        .await
        .expect("provider");
    let mut config = AiModelConfig {
        context_window: Some(context_window),
        generation: GenerationDefaults {
            max_tokens: Some(max_tokens),
            temperature: Some(0.2),
            ..GenerationDefaults::default()
        },
        ..AiModelConfig::default()
    };
    let first = repository
        .create_model(AiModelInput {
            provider_id: &provider.id,
            model_id: model_name,
            display_name: "First",
            icon: None,
            category: AiModelCategory::Text,
            is_default: true,
            config: &config,
        })
        .await
        .expect("first model");
    config.generation.temperature = Some(0.8);
    let second = repository
        .create_model(AiModelInput {
            provider_id: &provider.id,
            model_id: "model-two",
            display_name: "Second",
            icon: None,
            category: AiModelCategory::Text,
            is_default: false,
            config: &config,
        })
        .await
        .expect("second model");
    let ai = Arc::new(AiService::new(repository).expect("AI service"));
    let chat = AiChatService::new(
        &persistence,
        directory.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
        None,
    );
    (directory, chat, ai, first, second)
}

pub(super) async fn conversation(
    chat: &AiChatService,
    agent_mode: bool,
    model_id: &str,
) -> AiChatConversation {
    chat.create_conversation(CreateAiChatConversationRequest {
        agent_mode,
        title: Some("Test conversation".into()),
        group_id: None,
        model_config_id: Some(model_id.into()),
    })
    .await
    .expect("conversation")
}

#[test]
fn command_permission_defaults_to_confirmation_and_is_restored_from_run_options() {
    use super::AgentCommandPermission;
    let mut options = json!({
        "model": "fixture", "group": null, "trace_order": null, "plugins": [], "selections": []
    });
    let legacy: crate::infrastructure::ai_agent_repository::RunOptions =
        serde_json::from_value(options.clone()).unwrap();
    assert!(legacy.command_permission.requires_confirmation(false));
    assert!(!legacy.command_permission.requires_confirmation(true));
    options["command_permission"] = json!("fullAccess");
    let explicit: crate::infrastructure::ai_agent_repository::RunOptions =
        serde_json::from_value(options).unwrap();
    assert_eq!(
        explicit.command_permission,
        AgentCommandPermission::FullAccess
    );
    assert!(!explicit.command_permission.requires_confirmation(false));
}

pub(super) fn request(conversation_id: &str, content: &str) -> StartAiChatGenerationRequest {
    StartAiChatGenerationRequest {
        model_config_id: None,
        conversation_id: conversation_id.into(),
        content: content.into(),
        attachment_ids: vec![],
        regenerate_assistant_message_id: None,
        web_search_enabled: false,
        web_search_options: None,
        generation_kind: AiChatGenerationKind::Chat,
        context_compression: false,
        extra_body_selections: vec![],
        mcp_plugin_ids: Vec::new(),
        command_permission: Default::default(),
        image_generation_options: None,
    }
}

pub(super) async fn terminal_message(chat: &AiChatService, task: &AiChatTask) -> AiChatMessage {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = chat
                .message(&task.assistant_message_id)
                .await
                .expect("message");
            if message.status != AiChatMessageStatus::Streaming {
                return message;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("task must reach a terminal state")
}

#[cfg(windows)]
pub(crate) fn mcp_runtime_test_context(
    persistence: &Persistence,
    directory: &Path,
    blocking_slots: Arc<Semaphore>,
    cancellation: CancellationToken,
) -> (AiChatService, ActiveChatTask) {
    let chat = AiChatService::new(
        persistence,
        directory,
        TaskRegistry::default(),
        blocking_slots,
        None,
    );
    let active = ActiveChatTask::new(
        AiChatTask {
            model_config_id: None,
            task_id: uuid::Uuid::new_v4().to_string(),
            conversation_id: String::new(),
            user_message_id: String::new(),
            assistant_message_id: String::new(),
            generation_kind: AiChatGenerationKind::Chat,
            agent_execution: true,
            context_compression: false,
            status: AiChatTaskStatus::Running,
        },
        cancellation,
        None,
    );
    (chat, active)
}

#[cfg(windows)]
pub(crate) async fn project_mcp_roundtrip(
    base_url: &str,
    services: McpPluginService,
    selected: Vec<String>,
) -> AiChatMessage {
    let (directory, mut chat, ai, model, _) = project_model_fixture(
        base_url,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128_000,
        512,
    )
    .await;
    Arc::get_mut(&mut chat.inner).unwrap().mcp_plugins = Some(services);
    let group = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            create_directory: true,
            parent_directory: chat
                .select_project_parent(directory.path().to_owned())
                .unwrap(),
            name: "Project".into(),
            existing_group_id: None,
        })
        .await
        .unwrap();
    std::fs::write(
        directory.path().join("Project/source.txt"),
        "project fixture",
    )
    .unwrap();
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: None,
            group_id: Some(group.id),
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let mut request = request(
        &conversation.id,
        "Read /project/source.txt and use both selected services",
    );
    request.mcp_plugin_ids = selected;
    let task = chat
        .start_generation(ai, None, request, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{message:?}"
    );
    message
}

#[tokio::test]
async fn first_title_is_visible_while_foreground_answer_is_pending() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: false,
            title: None,
            group_id: None,
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let release = CancellationToken::new();
    let hold = release.clone();
    let server = tokio::spawn(async move {
        let mut pending = JoinSet::new();
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let gate = hold.clone();
            pending.spawn(async move {
                let mut bytes = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = socket.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(end) = bytes.windows(4).position(|s| s == b"\r\n\r\n")
                        && serde_json::from_slice::<Value>(&bytes[end+4..]).is_ok() {
                        break;
                    }
                }
                let title = String::from_utf8_lossy(&bytes).contains("<conversation>");
                let text = if title { "<title>异步命名</title>" } else {
                    gate.cancelled().await;
                    "complete"
                };
                let data = format!("data: {}\n\ndata: [DONE]\n\n",json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]}));
                let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",data.len(),data);
                socket.write_all(response.as_bytes()).await.unwrap();
            });
        }
        while let Some(done) = pending.join_next().await {
            done.unwrap();
        }
    });
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "titleUpdated" {
                tx.try_send(event["payload"]["title"].clone()).unwrap();
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(ai, None, request(&conv.id, "新建一个示例项目"), sink)
        .await
        .unwrap();
    let title = tokio::time::timeout(Duration::from_secs(12), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(title, "异步命名");
    assert_eq!(chat.conversation(&conv.id).await.unwrap().title, "异步命名");
    assert_eq!(
        chat.message(&task.assistant_message_id)
            .await
            .unwrap()
            .status,
        AiChatMessageStatus::Streaming
    );
    release.cancel();
    assert_eq!(
        terminal_message(&chat, &task).await.status,
        AiChatMessageStatus::Completed
    );
    server.await.unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

#[tokio::test]
async fn conversation_mode_switch_preserves_identity_metadata_and_history() {
    let (_directory, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let conversation = conversation(&chat, false, &model.id).await;
    let message = chat
        .insert_message(
            &conversation.id,
            AiChatRole::User,
            AiChatGenerationKind::Chat,
            "shared history",
            "completed",
        )
        .await
        .expect("message");
    let original = serde_json::to_value(
        chat.conversation(&conversation.id)
            .await
            .expect("conversation"),
    )
    .expect("snapshot");
    for agent_mode in [true, true, false] {
        let updated = chat
            .set_conversation_mode(SetAiChatConversationModeRequest {
                conversation_id: conversation.id.clone(),
                agent_mode,
            })
            .await
            .expect("switch mode");
        let mut expected = original.clone();
        expected["agentMode"] = json!(agent_mode);
        assert_eq!(serde_json::to_value(updated).expect("snapshot"), expected);
        assert_eq!(
            chat.message(&message.id)
                .await
                .expect("preserved message")
                .content,
            "shared history"
        );
        assert!(
            format!(
                "{:?}",
                chat.request_history(&conversation.id, None)
                    .await
                    .expect("history")
            )
            .contains("shared history")
        );
        assert!(chat.inner.starting.lock().is_empty());
        assert!(chat.inner.active.lock().is_empty());
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_conversations")
        .fetch_one(chat.pool().expect("pool"))
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn conversation_mode_switch_rejects_starting_and_missing_conversations() {
    let (_directory, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let conversation = conversation(&chat, false, &model.id).await;
    let reservation = chat.reserve_start(&conversation.id).expect("reserve");
    let error = chat
        .set_conversation_mode(SetAiChatConversationModeRequest {
            conversation_id: conversation.id.clone(),
            agent_mode: true,
        })
        .await
        .expect_err("starting task blocks mode switch");
    assert_eq!(error.code, "ai.chat_task_active");
    assert!(
        !chat
            .conversation(&conversation.id)
            .await
            .expect("unchanged")
            .agent_mode
    );
    drop(reservation);
    let error = chat
        .set_conversation_mode(SetAiChatConversationModeRequest {
            conversation_id: "missing".into(),
            agent_mode: true,
        })
        .await
        .expect_err("missing conversation");
    assert_eq!(error.code, "ai.chat_not_found");
    assert!(chat.inner.starting.lock().is_empty());
}

#[tokio::test]
async fn modes_tool_history_and_restart_recovery_are_isolated() {
    let (_directory, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let normal = conversation(&chat, false, &model.id).await;
    let agent = conversation(&chat, true, &model.id).await;
    chat.insert_message(
        &normal.id,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        "ordinary secret marker",
        "completed",
    )
    .await
    .expect("normal message");
    chat.insert_message(
        &agent.id,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        "agent marker",
        "completed",
    )
    .await
    .expect("agent message");
    let assistant = chat
        .insert_message(
            &agent.id,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            "tool answer",
            "completed",
        )
        .await
        .expect("assistant");
    let calls = json!([{ "id": "date", "name": "current_datetime", "arguments": "{}", "status": "completed", "output": "UTC datetime" }]).to_string();
    sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id=?")
        .bind(&calls)
        .bind(&assistant.id)
        .execute(chat.pool().expect("pool"))
        .await
        .expect("tool fixture");
    let history = chat
        .request_history(&agent.id, None)
        .await
        .expect("agent history");
    let text = format!("{history:?}");
    assert!(text.contains("UTC datetime"));
    assert!(!text.contains("ordinary secret marker"));
    assert!(
        !format!(
            "{:?}",
            chat.request_history(&normal.id, None)
                .await
                .expect("normal history")
        )
        .contains("UTC datetime")
    );
    assert!(
        chat.conversation(&agent.id)
            .await
            .expect("agent")
            .agent_mode
    );
    assert!(
        !chat
            .conversation(&normal.id)
            .await
            .expect("normal")
            .agent_mode
    );
    let interrupted = chat
        .insert_message(
            &agent.id,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            "partial",
            "streaming",
        )
        .await
        .expect("partial");
    sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id=?")
        .bind(calls.replace("completed", "running"))
        .bind(&interrupted.id)
        .execute(chat.pool().expect("pool"))
        .await
        .expect("interrupted tool fixture");
    chat.recover_interrupted().await.expect("recovery");
    let recovered = chat.message(&interrupted.id).await.expect("recovered");
    assert_eq!(recovered.status, AiChatMessageStatus::Failed);
    assert_eq!(recovered.tool_calls[0].status, AgentToolStatus::Interrupted);
    assert_eq!(recovered.content, "partial");
}

#[tokio::test]
async fn agent_context_keeps_readable_inputs_when_an_attachment_is_missing() {
    let (_dir, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conv = conversation(&chat, true, &model.id).await;
    let attached = chat
        .upload_attachment(UploadAiChatAttachmentRequest {
            conversation_id: conv.id.clone(),
            file_name: "details.txt".into(),
            media_type: "text/plain".into(),
            data_base64: base64::engine::general_purpose::STANDARD.encode("fixture details"),
        })
        .await
        .unwrap();
    let mut input = request(&conv.id, "Use the available inputs.");
    input.attachment_ids = vec![attached.id];
    let attachments = chat.validate_staged_selection(&input).await.unwrap();
    let (user, _) = chat
        .create_generation_messages(&input, &attachments)
        .await
        .unwrap();
    let stored = chat.attachments_for_message(&user.id).await.unwrap();
    tokio::fs::remove_file(chat.attachment_path(&stored[0].storage_key).unwrap())
        .await
        .unwrap();

    let history = chat
        .request_history(&conv.id, Some(user.sequence + 1))
        .await
        .unwrap();
    let content = history
        .last()
        .unwrap()
        .request
        .parts
        .iter()
        .filter_map(AiChatRequestPart::text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(content.contains("Use the available inputs."));
    assert!(content.contains("details.txt") && content.contains("当前不可读"));
    assert_eq!(
        chat.request_history(&conv.id, None).await.unwrap_err().code,
        "ai.attachment_read_failed"
    );
}

#[tokio::test]
async fn historical_media_keeps_the_previous_answer_in_the_followup_context() {
    let (_directory, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let agent = conversation(&chat, true, &model.id).await;
    let answer = "```python\ndef solve():\n    print(42)\n```";
    let file = "/project/statement.pdf";
    let output = json!([
        {"type": "file", "mimeType": "application/pdf", "data": "JVBE".repeat(68_000),
         "metadata": {"filename": "statement.pdf"}},
        {"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo="},
        {"type": "text", "text": "Sample output: 42"}
    ])
    .to_string();
    chat.insert_message(
        &agent.id,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        file,
        "completed",
    )
    .await
    .unwrap();
    let previous = chat
        .insert_message(
            &agent.id,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            answer,
            "completed",
        )
        .await
        .unwrap();
    let calls = json!([{"id": "pdf", "name": "read_file", "status": "completed",
        "arguments": json!({"file_path": file}).to_string(), "output": output}]);
    sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id=?")
        .bind(calls.to_string())
        .bind(&previous.id)
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    let followup = "保存上面的 Python 代码";
    chat.insert_message(
        &agent.id,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        followup,
        "completed",
    )
    .await
    .unwrap();

    let history = chat.request_history(&agent.id, None).await.unwrap();
    assert_eq!(history.len(), 3);
    let [
        AiChatRequestPart::Text(records),
        AiChatRequestPart::Text(reply),
    ] = history[1].request.parts.as_slice()
    else {
        panic!("expected tool history and answer")
    };
    assert_eq!(reply, answer);
    assert!(records.len() < 1024);
    for retained in [file, "application/pdf", "image/png", "Sample output: 42"] {
        assert!(records.contains(retained));
    }
    for omitted in ["JVBE", "iVBORw0KGgo="] {
        assert!(!records.contains(omitted));
    }
    assert!(
        matches!(&history[2].request.parts[..], [AiChatRequestPart::Text(text)] if text == followup)
    );
    let stored = chat.message(&previous.id).await.unwrap();
    assert_eq!(
        stored.tool_calls[0].output.as_deref(),
        Some(output.as_str())
    );
}

#[path = "agent_context_tests.rs"]
mod context;

#[cfg(target_os = "linux")]
#[path = "agent_project_git_tests.rs"]
mod project_git;

#[cfg(windows)]
#[path = "agent_memory_tests.rs"]
mod memory;

fn is_recall_probe(body: &Value) -> bool {
    body["tools"].as_array().is_none_or(Vec::is_empty)
        && body["messages"][0]["content"]
            .as_str()
            .is_some_and(|text| text.contains("READ") && text.contains("SKIP"))
}

fn execution_requests(requests: &[Value], probes: usize) -> Vec<Value> {
    let (routing, turns): (Vec<_>, Vec<_>) =
        requests.iter().partition(|body| is_recall_probe(body));
    assert_eq!(routing.len(), probes);
    turns.into_iter().cloned().collect()
}

pub(super) async fn mock_provider() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>)
{
    gated_provider(None).await
}

// Hold the final model response after the host has committed the project operation.
async fn gated_provider(
    gate: Option<(Arc<Notify>, Arc<Notify>)>,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    bounded_provider(gate, 128 * 1024).await
}

async fn bounded_provider(
    mut gate: Option<(Arc<Notify>, Arc<Notify>)>,
    max_request_bytes: usize,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let base = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().expect("address").port()
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    let worker = tokio::spawn(async move {
        // Restart fixtures also exercise required tool corrections and regeneration.
        let connections = if gate.is_some() { 32 } else { 16 };
        let mut wait_for_question = false;
        'connections: for _ in 0..connections {
            let Ok(Ok((mut stream, _))) = tokio::time::timeout(
                Duration::from_secs(if wait_for_question { 75 } else { 30 }),
                listener.accept(),
            )
            .await
            else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 8192];
            let body = loop {
                // An HTTP pool can replace an aborted socket and close the idle
                // replacement when the worker exits. It is not another request.
                let size = match stream.read(&mut buffer).await {
                    Ok(0) if bytes.is_empty() => continue 'connections,
                    Err(e)
                        if bytes.is_empty() && e.kind() == std::io::ErrorKind::ConnectionReset =>
                    {
                        continue 'connections;
                    }
                    Ok(n) if n > 0 => n,
                    other => panic!("incomplete fixture request: {other:?}"),
                };
                bytes.extend_from_slice(&buffer[..size]);
                assert!(bytes.len() < max_request_bytes);
                if let Some(header_end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..header_end]);
                    let length: usize = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().ok())
                                .flatten()
                        })
                        .expect("content length");
                    if bytes.len() >= header_end + 4 + length {
                        break serde_json::from_slice::<Value>(
                            &bytes[header_end + 4..header_end + 4 + length],
                        )
                        .expect("request JSON");
                    }
                }
            };
            captured.lock().push(body.clone());
            if body["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|m| m["content"] == "model timeout after clock")
                    && messages.last().is_some_and(|m| m["role"] == "tool")
            }) && captured.lock().len() == 2
            {
                tokio::time::sleep(Duration::from_millis(1650)).await;
                continue;
            }
            let offline = body["messages"]
                .as_array()
                .and_then(|m| m.last())
                .is_some_and(|m| m["content"] == "t11 offline fixture");
            if offline && captured.lock().len() <= 6 {
                // Accept the request and drop the connection before sending any response byte.
                continue;
            }
            if body["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .and_then(|message| message["content"].as_str())
                .is_some_and(|text| text == "quota failure fixture")
            {
                let error =
                    r#"{"error":{"code":"insufficient_quota","message":"private-provider-text"}}"#;
                stream.write_all(format!("HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{error}", error.len()).as_bytes()).await.unwrap();
                continue;
            }
            let model = body["model"].as_str().expect("model");
            let has_tool_result = body["messages"]
                .as_array()
                .expect("messages")
                .last()
                .is_some_and(|message| message["role"] == "tool");
            let plain = offline
                || body["messages"]
                    .as_array()
                    .and_then(|messages| messages.last())
                    .is_some_and(|last| {
                        last["content"].as_str() == Some("plain benchmark fixture")
                    });
            let recovery = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["content"] == "T04 fixture");
            let after_plan = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|m| m["tool_call_id"] == "plan-1");
            let tool = body["tools"].as_array().is_some_and(|tools| {
                tools
                    .iter()
                    .any(|t| t["function"]["name"] == "current_datetime")
            }) && (!has_tool_result || (recovery && after_plan))
                && !plain;
            if recovery
                && has_tool_result
                && body["messages"]
                    .as_array()
                    .unwrap()
                    .last()
                    .is_some_and(|m| m["tool_call_id"] == "verify-1")
                && let Some((ready, release)) = gate.take()
            {
                ready.notify_one();
                release.notified().await;
            }
            let project_tool = body["messages"].as_array().unwrap().iter().any(|m| {
                m["content"] == "write report"
                    || m["content"] == "write external report"
                    || m["content"] == "T04 fixture"
            });
            let external = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["content"] == "write external report");
            let report_path = if external {
                "/external/report.md"
            } else {
                "/project/report.md"
            };
            let verify = project_tool
                && body["messages"]
                    .as_array()
                    .unwrap()
                    .last()
                    .is_some_and(|m| m["tool_call_id"] == "file-1");
            let fs_fixture = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["content"] == "native filesystem fixture");
            let fs_step = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["role"] == "tool")
                .count();
            let fs_calls = [
                ("ls", json!({"path":"/project"})),
                ("glob", json!({"pattern":"**/*.py","path":"/project"})),
                (
                    "grep",
                    json!({"pattern":"before","path":"/project","output_mode":"content"}),
                ),
                (
                    "read_file",
                    json!({"file_path":"/project/nested/formatter.py"}),
                ),
                ("read_file", json!({"file_path":"/project/marker.png"})),
                (
                    "edit_file",
                    json!({"file_path":"/project/nested/formatter.py","old_string":"before","new_string":"after"}),
                ),
                (
                    "write_file",
                    json!({"file_path":"/work/verify.js","content":"const assert = require('node:assert/strict'); assert.equal(require('node:fs').readFileSync('nested/formatter.py','utf8').trim(), 'after'); assert.equal(process.argv[2], 'a;b'); console.log('checked');"}),
                ),
                (
                    "run_script",
                    json!({"runtime":"node","file_path":"/work/verify.js","args":["a;b"]}),
                ),
            ];
            let review_calls = [
                ("list_project_files", json!({"directory": "", "offset": 0})),
                (
                    "read_project_file",
                    json!({"path": "src/auth.ts", "startLine": 1}),
                ),
                (
                    "read_project_file",
                    json!({"path": "../outside.txt", "startLine": 1}),
                ),
            ];
            let review = body["tools"].as_array().is_some_and(|tools| {
                tools
                    .iter()
                    .any(|tool| tool["function"]["name"] == "list_project_files")
            });
            #[cfg(windows)]
            let memory_delta = memory::delta(&body);
            #[cfg(not(windows))]
            let memory_delta = None;
            let last_prompt = body["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .and_then(|message| message["content"].as_str())
                .unwrap_or_default();
            let interview = last_prompt == "了解大模型，向我提出 3 个问题";
            wait_for_question = interview
                || last_prompt == "clarification fixture"
                || last_prompt.starts_with("Route the questions in that draft");
            let host_fixture = match last_prompt {
                "Windows CMD fixture" | "Windows deny fixture" => {
                    Some(json!({"runtime":"windows-cmd","command":"echo host-cmd-ok && exit /b 7"}))
                }
                "Windows PowerShell fixture" => Some(
                    json!({"runtime":"windows-powershell","command":"Write-Output ('中文' + [System.Environment]::OSVersion.Platform)"}),
                ),
                "Windows full access fixture" => Some(
                    json!({"runtime":"windows-powershell","command":"Write-Output ('full-access-' + 42)"}),
                ),
                "Windows pwsh fixture" => Some(
                    json!({"runtime":"windows-pwsh","command":"Write-Output ('pwsh-' + $PSVersionTable.PSVersion.Major)","cwd":std::env::temp_dir(),"timeoutMs":15000}),
                ),
                "Windows direct version fixture" => {
                    Some(json!({"runtime":"windows-cmd","command":"ver"}))
                }
                "Windows memory fixture" | "Windows memory cwd fixture" => {
                    let mut args = json!({"runtime":"windows-powershell","command":"Get-CimInstance Win32_OperatingSystem | Select-Object TotalVisibleMemorySize,FreePhysicalMemory | ConvertTo-Json -Compress"});
                    if last_prompt == "Windows memory cwd fixture" {
                        args["cwd"] = json!(std::env::var("USERPROFILE").unwrap());
                    }
                    Some(args)
                }
                "Windows direct CPU fixture" => Some(
                    json!({"runtime":"windows-powershell","command":"Get-CimInstance Win32_Processor | Select-Object Name,LoadPercentage,NumberOfLogicalProcessors | ConvertTo-Json -Compress"}),
                ),
                "Windows direct ranking fixture" => Some(
                    json!({"runtime":"windows-powershell","command":"Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter 'IDProcess > 0' | Sort-Object PercentProcessorTime -Descending | Select-Object -First 10 Name,IDProcess,PercentProcessorTime | ConvertTo-Json -Compress"}),
                ),
                "Windows custom cwd fixture" => Some(
                    json!({"runtime":"windows-cmd","command":"ver","cwd":std::env::temp_dir()}),
                ),
                "/cmd echo direct-cmd && echo second" => Some(
                    json!({"runtime":"windows-cmd","command":"echo direct-cmd && echo second"}),
                ),
                "/powershell Write-Output 'line one'\nWrite-Output 'line two'" => Some(
                    json!({"runtime":"windows-powershell","command":"Write-Output 'line one'\nWrite-Output 'line two'"}),
                ),
                "/pwsh Write-Output $PSVersionTable.PSVersion.Major" => Some(
                    json!({"runtime":"windows-pwsh","command":"Write-Output $PSVersionTable.PSVersion.Major"}),
                ),
                "/cmd echo requested" => Some(
                    json!({"runtime":"windows-cmd","command":"echo requested && echo changed"}),
                ),
                "Windows default WSL fixture" => Some(json!({"command":"uname -s"})),
                _ => None,
            };
            let repeated_windows_call = body["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|m| m["content"] == "Windows repeated fixture")
                    && messages.iter().filter(|m| m["role"] == "tool").count() == 1
            });
            let messages = body["messages"].as_array().unwrap();
            let chart_kind = messages.iter().find_map(|message| {
                let text = message["content"].as_str()?;
                if message["role"] != "user" {
                    return None;
                }
                let (kind, _) = text.strip_prefix("chart fixture ")?.split_once('\n')?;
                matches!(kind, "line" | "bar").then_some(kind)
            });
            let delta = if messages
                .last()
                .is_some_and(|m| m["tool_call_id"] == "bounded-write")
            {
                json!({"role":"assistant","content":"已完成修正后的写入。"})
            } else if fs_step > 0
                && messages
                    .iter()
                    .any(|m| m["content"] == "oversized write fixture")
            {
                let repairing = last_prompt.contains("cohesive files by responsibility");
                let mut arguments = json!({"file_path":"/work/academic.js","content":""});
                let content = if repairing {
                    let overhead = arguments.to_string().len();
                    "x".repeat(MAX_TOOL_ARGUMENT_BYTES - overhead)
                } else {
                    "界".repeat(MAX_TOOL_ARGUMENT_BYTES.div_ceil(3))
                };
                arguments["content"] = json!(content);
                json!({"role":"assistant","tool_calls":[{"index":0,"id":if repairing {"bounded-write"} else {"large-write"},"type":"function",
                    "function":{"name":"write_file","arguments":arguments.to_string()}}]})
            } else if let Some(kind) = chart_kind {
                if has_tool_result {
                    if let Some((ready, release)) = gate.take() {
                        ready.notify_one();
                        release.notified().await;
                    }
                    json!({"role":"assistant","content":"线上 4 月最高（180），门店 3 月最高（110）。"})
                } else {
                    let arguments = json!({"kind":kind,"title":"月度销量","categories":["2026-01","2026-02","2026-03","2026-04"],
                        "series":[{"label":"线上销量","values":[120,150,135,180]},{"label":"门店销量","values":[90,95,110,105]}]});
                    json!({"role":"assistant","content":"销量概况。\n\n","tool_calls":[{"index":0,"id":"chart-test","type":"function",
                        "function":{"name":"render_chart","arguments":arguments.to_string()}}]})
                }
            } else if last_prompt == "plan mode fixture" {
                json!({"role":"assistant","content":"<proposed_plan>\n# 项目计划\n\n## 概述\n规划范围。\n## 关键实现变更\n复用现有入口。\n## 测试与验收\n验证新旧入口。\n## 假设与默认选择\n沿用现有配置。\n</proposed_plan>"})
            } else if last_prompt == "Windows repeated fixture" || repeated_windows_call {
                let args = json!({"runtime":"windows-powershell","command":"[guid]::NewGuid().ToString()",
                    "description":if repeated_windows_call { "再生成一个测试标识。" } else { "生成一个测试标识以检查重复执行。" }});
                json!({"role":"assistant","tool_calls":[{"index":0,"id":if repeated_windows_call {"host-second"} else {"host-first"},"type":"function","function":{"name":"execute","arguments":args.to_string()}}]})
            } else if let Some(mut args) = host_fixture {
                if let Some(object) = args.as_object_mut()
                    && object.contains_key("runtime")
                    && last_prompt != "Windows full access fixture"
                {
                    object.insert(
                        "description".into(),
                        json!(match last_prompt {
                            "Windows CMD fixture" | "Windows deny fixture" =>
                                "输出测试文本并返回退出码七。",
                            "Windows PowerShell fixture" => "显示本机操作系统的平台名称。",
                            "Windows pwsh fixture" => "读取 PowerShell 的主版本号。",
                            "/cmd echo requested" => "在原请求的文本后再输出一行测试文字。",
                            _ => "读取本机系统信息。",
                        }),
                    );
                }
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"host-fixture","type":"function","function":{"name":"execute","arguments":args.to_string()}}]})
            } else if last_prompt == "学习建议 fixture" {
                json!({"role":"assistant","content":"你希望学习哪个方向？"})
            } else if wait_for_question {
                let options = json!([{"label":"A","description":"first"},{"label":"B","description":"second"}]);
                let mut rows = vec![
                    json!({"question":"目标？","options":options,"recommendedIndex":0}),
                    json!({"question":"范围？","options":options,"recommendedIndex":1}),
                ];
                if interview {
                    rows.push(json!({"question":"基础？","options":options,"recommendedIndex":0}));
                }
                let questions = json!({"questions":rows});
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"clarify","type":"function","function":{
                    "name":"ask_user_question","arguments":questions.to_string()}}]})
            } else if let Some(delta) = memory_delta.or_else(|| context::delta(&body)) {
                delta
            } else if fs_fixture || review {
                let calls = if review {
                    &review_calls[..]
                } else {
                    &fs_calls[..]
                };
                match calls.get(fs_step) {
                    // Exercise the real host with two independent reads in the same model step.
                    Some(_) if fs_step == 0 => {
                        let batch: Vec<_> = calls
                            .iter()
                            .take(2)
                            .enumerate()
                            .map(|(index, (name, args))| {
                                json!({"index":index, "id":format!("fs-{index}"), "type":"function",
                                "function":{"name":name, "arguments":args.to_string()}})
                            })
                            .collect();
                        json!({"role":"assistant","tool_calls":batch})
                    }
                    Some((name, args)) => {
                        json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("fs-{fs_step}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
                    }
                    None if review => {
                        json!({"role":"assistant","content":"## 审查结果\n已检查 src/auth.ts。"})
                    }
                    None => json!({"role":"assistant","content":"done"}),
                }
            } else if recovery && last_prompt.starts_with("Reconcile the open todo list") {
                if body["messages"].as_array().unwrap().iter().any(|message| {
                    message["tool_call_id"] == "file-1" && message["content"].as_str().is_some_and(|text| text.contains("ai.task_writeback_unavailable"))
                }) {
                    json!({"role":"assistant","content":"项目写回需要本地 NTFS，验证未通过"})
                } else {
                    json!({"role":"assistant","tool_calls":[{"index":0,"id":"plan-done","type":"function","function":{"name":"write_todos","arguments":json!({"todos":[{"content":"核对 D17","status":"completed"}]}).to_string()}}]})
                }
            } else if recovery && !has_tool_result {
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"plan-1","type":"function","function":{"name":"write_todos","arguments":json!({"todos":[{"content":"核对 D17","status":"in_progress"}]}).to_string()}}]})
            } else if verify {
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"verify-1","type":"function","function":{"name":"execute","arguments":json!({"command":format!("test \"$(cat {report_path})\" = 'offline fixture'")}).to_string()}}]})
            } else if (tool
                || external
                    && body["messages"]
                        .as_array()
                        .unwrap()
                        .last()
                        .is_some_and(|m| m["role"] == "user"))
                && project_tool
            {
                json!({"role":"assistant", "tool_calls":[{"index":0,"id":"file-1","type":"function","function":{
                    "name":"write_file","arguments":json!({"file_path":report_path,"content":"offline fixture"}).to_string()}}]})
            } else if tool && last_prompt.contains("每天早上9点定时查询日期") {
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"schedule-1","type":"function","function":{"name":"create_scheduled_task","arguments":json!({"prompt":"query date","rule":{"kind":"daily","time":"09:00"}}).to_string()}}]})
            } else if tool {
                json!({"role":"assistant", "tool_calls":[{"index":0,"id":"date-1","type":"function","function":{"name":"current_datetime","arguments":"{\"timezone\":\"UTC\"}"}}]})
            } else {
                json!({"role":"assistant", "content":format!("Reply from {model}")})
            };
            let first = json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":delta,"finish_reason":null}]});
            let last = json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":if delta.get("tool_calls").is_some() {"tool_calls"} else {"stop"}}],"usage":{"prompt_tokens":100,"completion_tokens":10,"total_tokens":110}});
            let response = format!("data: {first}\n\ndata: {last}\n\ndata: [DONE]\n\n");
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.len()
            );
            if stream.write_all(headers.as_bytes()).await.is_ok() {
                let _ = stream.write_all(response.as_bytes()).await;
            }
        }
    });
    (base, requests, worker)
}

#[tokio::test]
#[ignore = "requires bundled Agent sidecar and loopback chart provider"]
async fn agent_chart_csv_streams_and_reopens_from_sqlite() {
    let csv = include_str!("../../../../test/fixtures/agent-chart/sales.csv");
    for kind in ["line", "bar"] {
        let ready = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let (base, requests, provider) =
            gated_provider(Some((ready.clone(), release.clone()))).await;
        let (_root, chat, ai, model, _) = fixture(&base).await;
        let conversation = conversation(&chat, true, &model.id).await;
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = events.clone();
        let request = request(&conversation.id, &format!("chart fixture {kind}\n{csv}"));
        let task = chat
            .start_generation(
                ai,
                None,
                request,
                Channel::new(move |body| {
                    if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                        captured.lock().push(serde_json::from_str(&raw).unwrap());
                    }
                    Ok(())
                }),
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), ready.notified())
            .await
            .expect("model received committed tool receipt");

        let streamed = events
            .lock()
            .iter()
            .find_map(|e| {
                (e["payload"]["type"] == "replySurfaceSnapshot")
                    .then(|| e["payload"]["replySurfaces"][0].clone())
            })
            .expect("chart must stream before the final model response");
        let chart = &streamed["surface"]["createSurface"]["dataModel"]["chart"];
        assert_eq!(chart["kind"], kind);
        assert_eq!(
            chart["categories"],
            json!(["2026-01", "2026-02", "2026-03", "2026-04"])
        );
        assert_eq!(
            chart["series"][0]["values"],
            json!([120.0, 150.0, 135.0, 180.0])
        );
        assert_eq!(
            chart["series"][1]["values"],
            json!([90.0, 95.0, 110.0, 105.0])
        );
        assert_eq!(
            streamed["textOffsetUtf16"],
            "销量概况。\n\n".encode_utf16().count()
        );
        assert_eq!(
            chat.message(&task.assistant_message_id)
                .await
                .unwrap()
                .status,
            AiChatMessageStatus::Streaming
        );
        let captured = events.clone();
        chat.subscribe(
            SubscribeAiChatTaskRequest {
                conversation_id: conversation.id.clone(),
            },
            Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                    captured.lock().push(serde_json::from_str(&raw).unwrap());
                }
                Ok(())
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            events
                .lock()
                .iter()
                .filter(|e| e["payload"]["type"] == "replySurfaceSnapshot")
                .count(),
            2
        );

        release.notify_one();
        let done = terminal_message(&chat, &task).await;
        assert_eq!(done.status, AiChatMessageStatus::Completed);
        assert!(done.content.contains("180") && done.content.contains("110"));
        assert_eq!(json!(done.reply_surfaces), json!([streamed]));
        let history = chat
            .messages(ListAiChatMessagesRequest {
                conversation_id: conversation.id,
                before_sequence: None,
                limit: 10,
            })
            .await
            .unwrap();
        let reopened = history
            .items
            .iter()
            .find(|message| message.id == task.assistant_message_id)
            .unwrap();
        assert_eq!(reopened.reply_surfaces, done.reply_surfaces);
        let requests = requests.lock();
        assert!(
            requests[0]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "render_chart")
        );
        assert!(
            requests[1]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["role"] == "tool"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains("surfaceId")))
        );
        drop(requests);
        chat.shutdown();
        chat.wait_for_shutdown().await;
        provider.abort();
        let _ = provider.await;
    }
}

#[tokio::test]
async fn collection_can_resume_without_a_directory_and_create_storage_later() {
    let (_root, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let collection = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            name: "资料".into(),
            existing_group_id: None,
            parent_directory: String::new(),
            create_directory: false,
        })
        .await
        .unwrap();
    assert!(collection.project_directory.is_none());
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            title: None,
            model_config_id: Some(model.id),
            group_id: Some(collection.id.clone()),
            agent_mode: true,
        })
        .await
        .unwrap();
    let entry = chat
        .prepare_project(PrepareAiProjectRequest {
            project_id: collection.id.clone(),
            preferred_conversation_id: None,
            agent_only: true,
            view_id: uuid::Uuid::new_v4().to_string(),
        })
        .await
        .unwrap();
    assert_eq!(entry.resume.unwrap().id, conversation.id);
    assert!(
        !chat
            .inner
            .attachment_root
            .with_file_name("ai-chat-projects")
            .exists()
    );
    let managed = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            name: collection.name,
            existing_group_id: Some(collection.id.clone()),
            parent_directory: String::new(),
            create_directory: true,
        })
        .await
        .unwrap();
    assert_eq!(managed.id, collection.id);
    assert!(
        Path::new(&managed.project_directory.unwrap())
            .join(".toolbox-project")
            .is_file()
    );
    assert_eq!(
        chat.conversation(&conversation.id).await.unwrap().group_id,
        Some(managed.id.clone())
    );
    assert!(
        chat.detach_project_directory(&managed.id)
            .await
            .unwrap()
            .project_directory
            .is_none()
    );
    let attached = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            name: managed.name,
            existing_group_id: Some(managed.id.clone()),
            parent_directory: String::new(),
            create_directory: true,
        })
        .await
        .unwrap();
    assert!(attached.project_directory.is_some());
    assert_eq!(
        chat.conversation(&conversation.id).await.unwrap().group_id,
        Some(managed.id)
    );
}

#[tokio::test]
async fn project_creation_binds_the_picked_directory_without_changing_its_files() {
    let (dir, chat, _ai, _, _) = fixture("http://127.0.0.1:1").await;
    let root = dir.path().join("Existing code");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("app.py"), b"original").unwrap();
    let selected = chat
        .select_existing_project_directory(root.clone())
        .await
        .unwrap();
    let mut request = CreateAiChatGroupRequest {
        name: "Blog".into(),
        existing_directory: Some(selected.clone()),
        parent_directory: String::new(),
        create_directory: false,
        existing_group_id: None,
    };
    let group = chat.create_group(request.clone()).await.unwrap();
    assert_eq!(group.name, "Blog");
    assert_eq!(group.project_directory.as_deref(), Some(selected.as_str()));
    let bound = AiScopeRepository(chat.pool().unwrap())
        .directory(&group.id)
        .await
        .unwrap()
        .unwrap();
    ProjectRun::prepare_selected(&root, bound.identity.as_deref().unwrap()).unwrap();
    request.name = "Other".into();
    assert!(chat.create_group(request.clone()).await.is_err()); // consumed picker grant
    chat.select_existing_project_directory(root.clone())
        .await
        .unwrap();
    assert_eq!(
        chat.create_group(request).await.unwrap_err().code,
        "ai.project_directory_in_use"
    );
    chat.delete_group(&group.id).await.unwrap();
    assert_eq!(std::fs::read(root.join("app.py")).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
}

#[tokio::test]
async fn attaching_an_existing_directory_checks_picker_purpose_and_identity() {
    let (dir, chat, _ai, _, _) = fixture("http://127.0.0.1:1").await;
    let mut request = CreateAiChatGroupRequest {
        name: "Collection".into(),
        existing_directory: None,
        parent_directory: String::new(),
        create_directory: false,
        existing_group_id: None,
    };
    let group = chat.create_group(request.clone()).await.unwrap();
    request.existing_group_id = Some(group.id.clone());
    let path = dir.path().join("source");
    std::fs::create_dir(&path).unwrap();
    request.existing_directory = Some(chat.select_project_parent(path.clone()).unwrap());
    assert_eq!(
        chat.create_group(request.clone()).await.unwrap_err().code,
        "ai.project_parent_required"
    );
    chat.select_existing_project_directory(path.clone())
        .await
        .unwrap();
    std::fs::rename(&path, dir.path().join("original")).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(
        chat.create_group(request.clone()).await.unwrap_err().code,
        "ai.project_directory_invalid"
    );
    assert!(
        chat.group(&group.id)
            .await
            .unwrap()
            .project_directory
            .is_none()
    );
    chat.select_existing_project_directory(path.clone())
        .await
        .unwrap();
    assert_eq!(chat.create_group(request).await.unwrap().id, group.id);
    assert_eq!(std::fs::read_dir(path).unwrap().count(), 0);
}

#[tokio::test]
async fn project_legacy_binding_preserves_conversations_and_requires_a_picker_grant() {
    let (directory, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO ai_chat_groups(id,name,sort_order,created_at,updated_at) VALUES(?,'Legacy',0,'now','now')")
        .bind(&id).execute(chat.pool().unwrap()).await.unwrap();
    let old = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            group_id: Some(id.clone()),
            title: None,
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let create = |parent_directory: String| CreateAiChatGroupRequest {
        existing_directory: None,
        create_directory: false,
        name: "Legacy".into(),
        parent_directory,
        existing_group_id: Some(id.clone()),
    };
    let selected = chat
        .select_project_parent(directory.path().to_owned())
        .unwrap();
    assert!(
        chat.create_group(create(format!("{selected}-other")))
            .await
            .is_err()
    );
    assert!(chat.group(&id).await.unwrap().project_directory.is_none());
    let project = chat.create_group(create(selected.clone())).await.unwrap();
    assert_eq!(project.id, id);
    assert_eq!(
        chat.conversation(&old.id)
            .await
            .unwrap()
            .group_id
            .as_deref(),
        Some(id.as_str())
    );
    let root = PathBuf::from(project.project_directory.unwrap());
    assert!(root.is_dir());
    let view = uuid::Uuid::new_v4().to_string();
    let enter = |preferred| PrepareAiProjectRequest {
        agent_only: false,
        project_id: id.clone(),
        view_id: view.clone(),
        preferred_conversation_id: preferred,
    };
    let outside = conversation(&chat, false, old.model_config_id.as_ref().unwrap()).await;
    assert_eq!(
        chat.prepare_project(enter(Some(outside.id)))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        old.id
    );
    std::fs::write(root.join("config.toml"), "version=1\nrestore_session=false").unwrap();
    assert!(
        chat.prepare_project(enter(Some(old.id.clone())))
            .await
            .unwrap()
            .resume
            .is_none()
    );
    std::fs::write(root.join("config.toml"), "version=99").unwrap();
    assert_eq!(
        chat.prepare_project(enter(None)).await.err().unwrap().code,
        "ai.project_config_invalid"
    );
    chat.release_project(&view).await;
    assert!(chat.create_group(create(selected)).await.is_err());
    chat.delete_group(&id).await.unwrap();
    assert!(root.is_dir());
    assert!(chat.conversation(&old.id).await.unwrap().group_id.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime; local fixture only"]
async fn project_agent_stages_and_verifies_native_writes() {
    let (base, requests, server) = mock_provider().await;
    let (parent, chat, ai, model, _) = fixture(&base).await;
    let group = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            create_directory: false,
            parent_directory: chat
                .select_project_parent(parent.path().to_owned())
                .expect("parent"),
            name: "Project".into(),
            existing_group_id: None,
        })
        .await
        .expect("project");
    let view = uuid::Uuid::new_v4().to_string();
    let enter = |preferred| PrepareAiProjectRequest {
        view_id: view.clone(),
        project_id: group.id.clone(),
        agent_only: false,
        preferred_conversation_id: preferred,
    };
    let directory = parent.path().join("Project");
    std::fs::write(
        directory.join("AGENTS.md"),
        "use the offline fixture convention",
    )
    .unwrap();
    assert!(
        chat.prepare_project(enter(None))
            .await
            .unwrap()
            .resume
            .is_none()
    );
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: None,
            group_id: Some(group.id.clone()),
            model_config_id: Some(model.id),
        })
        .await
        .expect("conversation");
    assert_eq!(
        chat.prepare_project(enter(None))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        conversation.id
    );
    assert!(requests.lock().is_empty());
    let task = chat
        .start_generation(
            ai.clone(),
            None,
            request(&conversation.id, "write report"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("start");
    let message = terminal_message(&chat, &task).await;

    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{message:?}"
    );
    let written = message
        .tool_calls
        .iter()
        .find(|call| call.name == "write_file")
        .unwrap();
    let changes = written.change_summary.as_ref().unwrap();
    assert_eq!((changes.files, changes.added, changes.removed), (1, 1, 0));
    assert!(
        requests.lock()[0]["messages"]
            .to_string()
            .contains("offline fixture convention")
    );
    assert_eq!(
        std::fs::read(directory.join("report.md")).expect("artifact"),
        b"offline fixture"
    );
    assert_eq!(
        std::fs::read_dir(directory).expect("project files").count(),
        3,
        "only marker, rules and output survive the turn"
    );
    let other = parent.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let selected = projects::Selection::open(&other).unwrap();
    AiScopeRepository(chat.pool().unwrap())
        .set_additional(&conversation.id, Some((&selected.path, &selected.identity)))
        .await
        .unwrap();
    drop(selected);
    std::fs::write(other.join("source.txt"), "extra").unwrap();
    let next = chat
        .start_generation(
            ai,
            None,
            request(&conversation.id, "write external report"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let answer = terminal_message(&chat, &next).await;
    server.abort();
    let _ = server.await;
    assert_eq!(answer.status, AiChatMessageStatus::Completed, "{answer:?}");
    assert_eq!(
        std::fs::read(other.join("report.md")).unwrap(),
        b"offline fixture"
    );
    assert_eq!(
        chat.conversation(&conversation.id)
            .await
            .unwrap()
            .group_id
            .as_deref(),
        Some(group.id.as_str())
    );
}

#[tokio::test]
async fn ordinary_chat_questions_answer_and_resume_on_the_same_task() {
    for prompt in ["了解大模型，向我提出 3 个问题", "学习建议 fixture"] {
        let (base, requests, server) = mock_provider().await;
        let (_dir, chat, ai, model, _) = fixture(&base).await;
        let conv = conversation(&chat, false, &model.id).await;
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        let sink = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                let event: Value = serde_json::from_str(&raw).unwrap();
                if event["payload"]["type"] == "questionPanel"
                    && event["payload"]["batch"].is_object()
                {
                    tx.try_send(event["payload"]["batch"].clone()).unwrap();
                }
            }
            Ok(())
        });
        let task = chat
            .start_generation(ai, None, request(&conv.id, prompt), sink)
            .await
            .unwrap();
        let form = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if prompt.contains("3 个问题") {
            assert_eq!(form["questions"].as_array().unwrap().len(), 3);
        }
        let control = |action| ControlAgentRequest {
            conversation_id: conv.id.clone(),
            task_id: task.task_id.clone(),
            action,
        };
        assert!(
            chat.control_agent(control(AgentAction::Pause))
                .await
                .is_err()
        );
        chat.control_agent(control(AgentAction::SkipQuestions {
            id: form["id"].as_str().unwrap().into(),
        }))
        .await
        .unwrap();
        let final_message = terminal_message(&chat, &task).await;
        assert_eq!(
            final_message.content, "Reply from model-one",
            "{final_message:?}"
        );
        assert_eq!(final_message.tool_calls.len(), 1);
        let sent = requests.lock();
        let resumed = sent
            .iter()
            .position(|body| {
                body["messages"]
                    .as_array()
                    .and_then(|m| m.last())
                    .is_some_and(|m| m["tool_call_id"] == "clarify")
            })
            .unwrap();
        let forced = &sent[resumed - 1];
        assert_eq!(
            forced["tool_choice"]["function"]["name"],
            "ask_user_question"
        );
        let next = sent[resumed]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        assert_eq!(next["tool_call_id"], "clarify");
        assert!(next["content"].as_str().unwrap().contains("skipped"));
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled Agent runtime and one real 60-second clarification deadline"]
async fn agent_questions_reconnect_and_timeout_resume_the_same_model_turn() {
    let (base, requests, server) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let (send, mut recv) = tokio::sync::mpsc::channel(4);
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "questionPanel" {
                let _ = send.try_send(event["payload"]["batch"].clone());
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "clarification fixture"),
            channel,
        )
        .await
        .unwrap();
    let form = tokio::time::timeout(Duration::from_secs(20), recv.recv())
        .await
        .unwrap()
        .unwrap();
    let id = form["id"].as_str().unwrap();
    let action = || AgentAction::AnswerQuestion {
        id: id.to_owned(),
        index: 0,
        answer: super::super::agent_questions::AgentQuestionAnswer::Custom("自定义范围".into()),
    };
    let control = |task_id: String| ControlAgentRequest {
        conversation_id: conv.id.clone(),
        task_id,
        action: action(),
    };
    assert_eq!(
        chat.control_agent(control("wrong".into()))
            .await
            .unwrap_err()
            .code,
        "ai.agent_task_mismatch"
    );
    chat.control_agent(control(task.task_id.clone()))
        .await
        .unwrap();
    let (send, mut recv) = tokio::sync::mpsc::channel(4);
    chat.subscribe(
        SubscribeAiChatTaskRequest {
            conversation_id: conv.id.clone(),
        },
        Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                let event: Value = serde_json::from_str(&raw).unwrap();
                if event["payload"]["type"] == "questionPanel" {
                    let _ = send.try_send(event["payload"]["batch"].clone());
                }
            }
            Ok(())
        }),
    )
    .await
    .unwrap();
    let replay = recv.recv().await.unwrap();
    assert_eq!(replay["id"], id);
    assert_eq!(replay["expiresAtMs"], form["expiresAtMs"]);
    assert_eq!(replay["answers"][0]["custom"], "自定义范围");
    assert!(
        tokio::time::timeout(Duration::from_secs(65), recv.recv())
            .await
            .unwrap()
            .unwrap()
            .is_null()
    );
    let message = terminal_message(&chat, &task).await;
    server.abort();
    let _ = server.await;
    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{message:?}"
    );
    let requests = requests.lock();
    let result = requests.last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_call_id"] == "clarify")
        .unwrap();
    let output: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
    assert_eq!(output["answers"][0]["answer"], "自定义范围");
    assert_eq!(output["answers"][1]["source"], "timeout_recommendation");
    assert_eq!(output["answers"][1]["answer"], "B");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime; no external API calls"]
async fn agent_runtime_round_trip_model_switch_pause_resume_and_normal_chat() {
    let (base, requests, server) = mock_provider().await;
    let (_directory, chat, ai, first, second) = fixture(&base).await;
    let agent = conversation(&chat, true, &first.id).await;
    let task = chat
        .start_generation(
            ai.clone(),
            None,
            request(&agent.id, "query date"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("start");
    chat.control_agent(ControlAgentRequest {
        conversation_id: agent.id.clone(),
        task_id: task.task_id.clone(),
        action: AgentAction::Pause,
    })
    .await
    .expect("pause request");
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let status = chat
                .inner
                .active
                .lock()
                .get(&agent.id)
                .map(|active| *active.status.borrow());
            if status == Some(AiChatTaskStatus::Paused) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("pause acknowledged");
    assert!(
        requests.lock().is_empty(),
        "initial pause must be observed before model invocation"
    );
    let wrong = chat
        .control_agent(ControlAgentRequest {
            conversation_id: agent.id.clone(),
            task_id: "stale-task".into(),
            action: AgentAction::Resume,
        })
        .await
        .expect_err("stale task rejected");
    assert_eq!(wrong.code, "ai.agent_task_mismatch");
    chat.control_agent(ControlAgentRequest {
        conversation_id: agent.id.clone(),
        task_id: task.task_id.clone(),
        action: AgentAction::Resume,
    })
    .await
    .expect("resume");
    let message = terminal_message(&chat, &task).await;
    assert_eq!(message.status, AiChatMessageStatus::Completed);
    assert_eq!(message.content, "Reply from model-one");
    assert_eq!(message.tool_calls.len(), 1);
    assert_eq!(message.tool_calls[0].status, AgentToolStatus::Completed);
    assert!(
        message.tool_calls[0]
            .output
            .as_ref()
            .expect("tool output")
            .contains("iso8601")
    );
    chat.update_conversation(&agent.id, None, None, None, Some(Some(second.id.clone())))
        .await
        .expect("switch model");
    let next = chat
        .start_generation(
            ai.clone(),
            None,
            request(&agent.id, "query date again"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("next turn");
    assert_eq!(
        terminal_message(&chat, &next).await.content,
        "Reply from model-two"
    );
    let normal = conversation(&chat, false, &first.id).await;
    let normal_task = chat
        .start_generation(
            ai.clone(),
            None,
            request(&normal.id, "normal hello"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("normal start");
    let normal_message = terminal_message(&chat, &normal_task).await;
    assert_eq!(normal_message.content, "Reply from model-one");
    assert!(normal_message.tool_calls.is_empty());
    let captured = requests.lock().clone();
    assert_eq!(captured.len(), 5);
    assert_eq!(captured[0]["temperature"], 0.2);
    assert_eq!(captured[2]["temperature"], 0.8);
    assert!(captured[2]["messages"].to_string().contains("iso8601"));
    assert_eq!(captured[4]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(
        captured[4]["tools"][0]["function"]["name"],
        "ask_user_question"
    );
    assert!(!captured[4]["messages"].to_string().contains("query date"));
    // Switch the existing Agent conversation in place. Native chat keeps its
    // history (including past tool results) but does not expose Agent tools.
    chat.set_conversation_mode(SetAiChatConversationModeRequest {
        conversation_id: agent.id.clone(),
        agent_mode: false,
    })
    .await
    .expect("switch same conversation to normal");
    let resumed = chat
        .start_generation(
            ai.clone(),
            None,
            request(&agent.id, "continue in ordinary mode"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("ordinary continuation");
    assert_eq!(
        terminal_message(&chat, &resumed).await.content,
        "Reply from model-two"
    );
    let ordinary = requests.lock().last().expect("ordinary request").clone();
    assert_eq!(ordinary["tools"], captured[4]["tools"]);
    assert!(ordinary["messages"].to_string().contains("iso8601"));
    chat.set_conversation_mode(SetAiChatConversationModeRequest {
        conversation_id: agent.id.clone(),
        agent_mode: true,
    })
    .await
    .expect("switch same conversation back to Agent");
    let resumed = chat
        .start_generation(
            ai.clone(),
            None,
            request(&agent.id, "query date after switching back"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect("Agent continuation");
    let message = terminal_message(&chat, &resumed).await;
    assert_eq!(message.conversation_id, agent.id);
    assert_eq!(message.tool_calls.len(), 1);
    let resumed_request = requests.lock()[6].clone();
    assert!(resumed_request.get("tools").is_some());
    assert!(
        resumed_request["messages"]
            .to_string()
            .contains("continue in ordinary mode")
    );
    assert!(chat.inner.active.lock().is_empty());
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime; no external API calls"]
async fn agent_plan_mode_injects_prompt_and_preserves_the_mode_on_regeneration() {
    let (base, requests, server) = mock_provider().await;
    let (_directory, chat, ai, first, _) = fixture(&base).await;
    let agent = conversation(&chat, false, &first.id).await;
    let empty = chat
        .start_desktop_generation(
            ai.clone(),
            None,
            request(&agent.id, "/计划模式 \n "),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect_err("plan mode needs a goal");
    assert_eq!(empty.code, "ai.plan_mode_invalid_request");
    assert!(requests.lock().is_empty());

    let mut planning = request(&agent.id, "/计划模式\nplan mode fixture");
    planning
        .mcp_plugin_ids
        .push(uuid::Uuid::new_v4().to_string());
    let task = chat
        .start_desktop_generation(ai.clone(), None, planning, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    let report = terminal_message(&chat, &task).await;
    assert!(!task.agent_execution);
    assert_eq!(report.status, AiChatMessageStatus::Completed);
    assert!(report.content.starts_with("<proposed_plan>\n"));
    assert!(report.content.ends_with("</proposed_plan>"));
    assert_eq!(
        chat.message(&task.user_message_id).await.unwrap().content,
        "/计划模式\nplan mode fixture"
    );

    let mut retry = request(&agent.id, "");
    retry.regenerate_assistant_message_id = Some(task.assistant_message_id);
    let repeated = chat
        .start_desktop_generation(ai.clone(), None, retry, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert!(!repeated.agent_execution);
    assert_eq!(
        terminal_message(&chat, &repeated).await.content,
        report.content
    );

    let normal = chat
        .start_desktop_generation(
            ai,
            None,
            request(&agent.id, "plain benchmark fixture"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    assert!(normal.agent_execution);
    assert_eq!(
        terminal_message(&chat, &normal).await.status,
        AiChatMessageStatus::Completed
    );
    let captured = requests.lock().clone();
    assert_eq!(captured.len(), 3);
    let prompt = include_str!("../../../../docs/ts-agent/计划模式.md");
    for body in &captured[..2] {
        let history = body["messages"].as_array().unwrap();
        assert!(history[0]["content"].as_str().unwrap().starts_with(prompt));
        assert_eq!(history.last().unwrap()["content"], "plan mode fixture");
        let tools: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(tools, ["ask_user_question", "read_evidence"]);
    }
    assert!(
        !captured[2]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains(prompt)
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime; no external API calls"]
async fn agent_security_review_reads_the_project_and_preserves_the_requested_scope() {
    let (base, requests, server) = mock_provider().await;
    let (directory, chat, ai, first, _) = fixture(&base).await;
    let unbound = conversation(&chat, true, &first.id).await;
    let missing = chat
        .start_generation(
            ai.clone(),
            None,
            request(&unbound.id, "/代码安全审查"),
            Channel::new(|_| Ok(())),
        )
        .await
        .expect_err("project required");
    assert_eq!(missing.code, "ai.security_review_project_required");
    assert!(requests.lock().is_empty());

    let project = directory.path().join("review-fixture");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("src/auth.ts"),
        "const marker = 'actual-project-source';\n",
    )
    .unwrap();
    std::fs::write(project.join(".env"), "local-credential-marker").unwrap();
    std::fs::write(
        directory.path().join("outside.txt"),
        "outside-project-marker",
    )
    .unwrap();
    let group = chat.bind_scope(project).await.unwrap();
    let agent = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("Review fixture".into()),
            group_id: Some(group.id),
            model_config_id: Some(first.id.clone()),
        })
        .await
        .unwrap();

    let mut invalid = request(&agent.id, "/代码安全审查");
    invalid.web_search_enabled = true;
    let error = chat
        .start_generation(ai.clone(), None, invalid, Channel::new(|_| Ok(())))
        .await
        .expect_err("web search is unavailable to the review");
    assert_eq!(error.code, "ai.security_review_invalid_request");

    for content in ["/代码安全审查", "/代码安全审查 src/auth.ts 检查认证逻辑"] {
        let mut review = request(&agent.id, content);
        review.mcp_plugin_ids.push(uuid::Uuid::new_v4().to_string());
        let task = chat
            .start_generation(ai.clone(), None, review, Channel::new(|_| Ok(())))
            .await
            .unwrap();
        let report = terminal_message(&chat, &task).await;
        assert_eq!(
            report.status,
            AiChatMessageStatus::Completed,
            "{:?}",
            report.agent_failure_code
        );
        assert!(report.content.starts_with("## 审查结果"));
        assert_eq!(report.tool_calls.len(), 3);
        assert_eq!(report.tool_calls[1].status, AgentToolStatus::Completed);
        assert_eq!(report.tool_calls[2].status, AgentToolStatus::Failed);
        assert!(
            !report.tool_calls[1]
                .output
                .as_deref()
                .unwrap()
                .contains("actual-project-source")
        );
    }

    let mut regenerate = request(&agent.id, "");
    let last: String = sqlx::query_scalar(
        "SELECT id FROM ai_chat_messages WHERE conversation_id=? ORDER BY sequence DESC LIMIT 1",
    )
    .bind(&agent.id)
    .fetch_one(chat.pool().unwrap())
    .await
    .unwrap();
    regenerate.regenerate_assistant_message_id = Some(last);
    let repeated = chat
        .start_generation(ai, None, regenerate, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert_eq!(
        terminal_message(&chat, &repeated).await.status,
        AiChatMessageStatus::Completed
    );

    let captured = requests.lock().clone();
    assert_eq!(captured.len(), 9);
    for (round, bodies) in captured.chunks_exact(3).enumerate() {
        let messages = bodies[0]["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("# Code security review")
        );
        let focus = messages[1]["content"].as_str().unwrap();
        if round == 0 {
            assert!(focus.contains("请审查当前项目"));
        } else {
            assert!(focus.contains("src/auth.ts 检查认证逻辑"));
        }
        assert!(bodies[1]["messages"].to_string().contains("src"));
        assert!(
            bodies[1]["messages"]
                .to_string()
                .contains("actual-project-source")
        );
        assert!(
            bodies[2]["messages"]
                .to_string()
                .contains("ai.security_review_path_invalid")
        );
        let data = serde_json::to_string(bodies).unwrap();
        assert!(
            !data.contains("outside-project-marker") && !data.contains("local-credential-marker")
        );
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime; no external API calls"]
async fn agent_runtime_cancel_terminate_and_shutdown_release_tasks() {
    let (_directory, chat, ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    for action in 0..3 {
        let agent = conversation(&chat, true, &model.id).await;
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&agent.id, "hello"),
                Channel::new(|_| Ok(())),
            )
            .await
            .expect("start");
        chat.control_agent(ControlAgentRequest {
            conversation_id: agent.id.clone(),
            task_id: task.task_id.clone(),
            action: AgentAction::Pause,
        })
        .await
        .expect("pause");
        let error = chat
            .set_conversation_mode(SetAiChatConversationModeRequest {
                conversation_id: agent.id.clone(),
                agent_mode: false,
            })
            .await
            .expect_err("active Agent cannot switch modes");
        assert_eq!(error.code, "ai.chat_task_active");
        // Cancellation during sidecar startup must also reap the child, even before its first event.
        match action {
            0 => chat.cancel_conversation(&agent.id).await.expect("cancel"),
            1 => {
                chat.control_agent(ControlAgentRequest {
                    conversation_id: agent.id.clone(),
                    task_id: task.task_id.clone(),
                    action: AgentAction::Terminate,
                })
                .await
                .expect("terminate");
            }
            _ => {
                chat.shutdown();
                chat.wait_for_shutdown().await;
            }
        }
        assert_eq!(
            terminal_message(&chat, &task).await.status,
            AiChatMessageStatus::Cancelled
        );
        assert!(!chat.inner.active.lock().contains_key(&agent.id));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "two paused Agent processes, isolated database and local provider only"]
async fn agent_runtime_capacity_disconnect_and_release() {
    let (base, requests, server) = mock_provider().await;
    let (_directory, chat, ai, model, _) = fixture(&base).await;
    let mut held = Vec::new();
    for _ in 0..2 {
        let conv = conversation(&chat, true, &model.id).await;
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&conv.id, "pause"),
                Channel::new(|_| Ok(())),
            )
            .await
            .expect("reserve an Agent slot");
        chat.control_agent(ControlAgentRequest {
            conversation_id: conv.id.clone(),
            task_id: task.task_id.clone(),
            action: AgentAction::Pause,
        })
        .await
        .expect("request pause");
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if chat
                    .inner
                    .active
                    .lock()
                    .get(&conv.id)
                    .is_some_and(|active| *active.status.borrow() == AiChatTaskStatus::Paused)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("slot owner acknowledged pause");
        held.push(task);
    }
    let third = conversation(&chat, true, &model.id).await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "failed" {
                tx.try_send(event["payload"]["code"].clone()).unwrap();
            }
        }
        Ok(())
    });
    let busy = chat
        .start_generation(ai.clone(), None, request(&third.id, "busy"), sink)
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap(),
        "ai.agent_busy"
    );
    assert_eq!(
        terminal_message(&chat, &busy).await.status,
        AiChatMessageStatus::Failed
    );
    assert!(requests.lock().is_empty());
    for task in held {
        chat.cancel_conversation(&task.conversation_id)
            .await
            .unwrap();
        assert_eq!(
            terminal_message(&chat, &task).await.status,
            AiChatMessageStatus::Cancelled
        );
    }
    let disconnected = chat
        .start_generation(
            ai.clone(),
            None,
            request(&third.id, "disconnect"),
            Channel::new(|_| Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into())),
        )
        .await
        .unwrap();
    assert_eq!(
        terminal_message(&chat, &disconnected).await.status,
        AiChatMessageStatus::Completed
    );
    let recovered = chat
        .start_generation(
            ai,
            None,
            request(&third.id, "plain benchmark fixture"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    assert_eq!(
        terminal_message(&chat, &recovered).await.status,
        AiChatMessageStatus::Completed
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert!(chat.inner.active.lock().is_empty());
    server.abort();
    let _ = server.await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicit same-host Agent benchmark; local provider only"]
async fn benchmark_agent_chat_entry() {
    let (base, requests, server) = mock_provider().await;
    let (_directory, chat, ai, first, _) = fixture(&base).await;
    for prompt in ["plain benchmark fixture", "query date"] {
        let agent = conversation(&chat, true, &first.id).await;
        let first_text = Arc::new(Mutex::new(None));
        let terminal = Arc::new(Mutex::new(None));
        let delivered = Arc::new(tokio::sync::Notify::new());
        let before = requests.lock().len();
        let started = std::time::Instant::now();
        let sink = {
            let first_text = first_text.clone();
            let terminal = terminal.clone();
            let delivered = delivered.clone();
            Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                    let event: Value =
                        serde_json::from_str(&raw).expect("serialized Channel event");
                    let payload = &event["payload"];
                    let ms = started.elapsed().as_secs_f64() * 1000.;
                    if payload["type"] == "textDelta"
                        && payload["delta"].as_str().is_some_and(|s| !s.is_empty())
                    {
                        first_text.lock().get_or_insert((ms, "textDelta"));
                    }
                    if payload["type"] == "completed" {
                        *terminal.lock() = Some(ms);
                        if payload["message"]["content"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty())
                        {
                            first_text.lock().get_or_insert((ms, "completed"));
                        }
                        delivered.notify_one();
                    }
                }
                Ok(())
            })
        };
        let task = chat
            .start_generation(ai.clone(), None, request(&agent.id, prompt), sink)
            .await
            .expect("start");
        let message = terminal_message(&chat, &task).await;
        tokio::time::timeout(Duration::from_secs(5), delivered.notified())
            .await
            .expect("completion reached the Channel subscriber");
        assert_eq!(message.status, AiChatMessageStatus::Completed);
        assert_eq!(message.content, "Reply from model-one");
        let expected = usize::from(prompt == "query date");
        assert_eq!(message.tool_calls.len(), expected);
        assert_eq!(requests.lock().len() - before, expected + 1);
        let (first_ms, first_event) = first_text.lock().expect("first content");
        println!(
            "AGENT_SAMPLE {}",
            json!({"scenario": if expected == 0 { "plain" } else { "clock" },
            "firstTextMs": first_ms, "firstEvent": first_event,
            "completedMs": terminal.lock().expect("terminal event"), "requests": expected + 1})
        );
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert!(chat.inner.active.lock().is_empty());
    server.abort();
    let _ = server.await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicit live Responses timing sample, isolated Windows host"]
async fn benchmark_responses_clock_from_send() {
    assert_eq!(
        std::env::var("TOOLS_DESKTOP_LANGSMITH_TEST_KIND").as_deref(),
        Ok("live-test")
    );
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").expect("isolated key"));
    let (directory, chat, ai, model, _) = model_fixture(
        &std::env::var("OPENAI_BASE_URL").expect("model endpoint"),
        &key,
        &std::env::var("MODEL").expect("model"),
        AiApiFormat::Responses,
        Arc::new(crate::infrastructure::protection::UserDataProtector),
    )
    .await;
    let group = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            create_directory: false,
            parent_directory: chat
                .select_project_parent(directory.path().to_owned())
                .unwrap(),
            name: "test".into(),
            existing_group_id: None,
        })
        .await
        .unwrap();
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            group_id: Some(group.id),
            title: None,
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let request = request(&conversation.id, "现在几点了");
    let (tx, rx) = tokio::sync::oneshot::channel();
    let terminal = Mutex::new(Some(tx));
    let first_tool = Mutex::new(None);
    let started = std::time::Instant::now();
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let now = started.elapsed().as_millis();
            let event: Value = serde_json::from_str(&raw).unwrap();
            let payload = &event["payload"];
            match payload["type"].as_str() {
                Some("toolCalls") => {
                    if payload["calls"].as_array().unwrap().iter().any(|call| {
                        call["name"] == "current_datetime" && call["status"] == "running"
                    }) {
                        first_tool.lock().get_or_insert(now);
                    }
                }
                Some("completed" | "failed" | "cancelled") => {
                    if let Some(sender) = terminal.lock().take() {
                        let _ = sender.send((*first_tool.lock(), now));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(ai, None, request, sink)
        .await
        .unwrap();
    println!("RESPONSES_TASK {}", task.task_id);
    let timing = tokio::time::timeout(Duration::from_secs(90), rx).await;
    let message = chat.message(&task.assistant_message_id).await.unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let (tool_ms, completed_ms) = timing.expect("terminal event deadline").unwrap();
    assert_eq!(message.status, AiChatMessageStatus::Completed);
    assert!(!message.content.trim().is_empty());
    assert_eq!(message.tool_calls.len(), 1);
    assert_eq!(message.tool_calls[0].status, AgentToolStatus::Completed);
    println!(
        "RESPONSES_SAMPLE {}",
        json!({"task":task.task_id, "toolStartMs":tool_ms.expect("clock started"), "completedMs":completed_ms})
    );
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Live model and LangSmith integration on isolated Windows SQLite"]
async fn agent_trace_windows_live() {
    assert_eq!(
        std::env::var("TOOLS_DESKTOP_LANGSMITH_TEST_KIND").as_deref(),
        Ok("live-test")
    );
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").expect("isolated model key"));
    let base = std::env::var("OPENAI_BASE_URL").expect("isolated endpoint");
    let model = std::env::var("MODEL").expect("isolated model");
    let (directory, chat, ai, first, _) = model_fixture(
        &base,
        &key,
        &model,
        AiApiFormat::ChatCompletions,
        Arc::new(crate::infrastructure::protection::UserDataProtector),
    )
    .await;
    let scope_path = directory.path().join("scope-fixture");
    std::fs::create_dir(&scope_path).unwrap();
    let marker = format!("SCOPE-{}", uuid::Uuid::new_v4().simple());
    std::fs::write(
        scope_path.join("AGENTS.md"),
        format!("本项目的验收代号是 {marker}。"),
    )
    .unwrap();
    let group = chat.bind_scope(scope_path.clone()).await.unwrap();
    let mut traces = Vec::new();
    for (case_name, prompt, use_clock) in [
        (
            "direct",
            "只回复 PHASE-ONE-OK。这是文本回显，无需工具。",
            false,
        ),
        (
            "clock",
            "请实际调用 current_datetime 获取 UTC 时间，然后只回复工具给出的 UTC 日期（YYYY-MM-DD）。",
            true,
        ),
        ("natural-clock", "现在几点了", true),
        (
            "scope",
            "只回复当前工作范围的项目规则指定的验收代号。",
            false,
        ),
    ] {
        let conversation = if case_name == "scope" {
            chat.create_conversation(CreateAiChatConversationRequest {
                agent_mode: true,
                group_id: Some(group.id.clone()),
                model_config_id: Some(first.id.clone()),
                title: Some("Scope trace fixture".into()),
            })
            .await
            .unwrap()
        } else {
            conversation(&chat, true, &first.id).await
        };
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&conversation.id, prompt),
                Channel::new(|_| Ok(())),
            )
            .await
            .expect("accept task");
        println!("LANGSMITH_CASE {case_name} {}", task.task_id);
        let message = tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                let message = chat
                    .message(&task.assistant_message_id)
                    .await
                    .expect("read message");
                if message.status != AiChatMessageStatus::Streaming {
                    break message;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("model deadline");
        assert_eq!(message.status, AiChatMessageStatus::Completed);
        if use_clock {
            assert_eq!(message.tool_calls.len(), 1);
            let call = &message.tool_calls[0];
            assert_eq!(call.name, "current_datetime");
            assert_eq!(call.status, AgentToolStatus::Completed);
            let data: Value = serde_json::from_str(call.output.as_deref().expect("clock output"))
                .expect("clock JSON");
            if case_name == "clock" {
                assert_eq!(data["timezone"], "UTC");
            }
            let iso = data["iso8601"].as_str().expect("actual tool time");
            if case_name == "clock" {
                assert!(message.content.contains(&iso[..10]));
            } else {
                assert!(!message.content.trim().is_empty());
            }
        } else {
            assert!(message.tool_calls.is_empty());
            assert_eq!(
                message.content.trim(),
                if case_name == "scope" {
                    marker.as_str()
                } else {
                    "PHASE-ONE-OK"
                }
            );
        }
        traces.push((task.task_id, conversation.id, prompt, message));
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert_eq!(traces.len(), 4);
    assert_eq!(std::fs::read_dir(scope_path).unwrap().count(), 1);
    for (task, thread, prompt, message) in traces {
        crate::modules::ai::agent_trace::verify_live_task(&task, &thread, prompt, &message).await;
    }
}

#[tokio::test]
async fn agent_scope_reopens_identity_and_rejects_cross_scope_history() {
    let (fixture, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let a = fixture.path().join("a").join("workspace");
    let b = fixture.path().join("b").join("workspace");
    std::fs::create_dir_all(a.join(".git")).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    // A repository's existing config.toml is unrelated to the toolbox.
    std::fs::write(a.join("config.toml"), "version = 'unrelated'").unwrap();
    let first = chat.bind_scope(a.clone()).await.unwrap();
    let second = chat.bind_scope(b.clone()).await.unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(chat.bind_scope(a.clone()).await.unwrap().id, first.id);
    let make = |group: &AiChatGroup| CreateAiChatConversationRequest {
        title: None,
        group_id: Some(group.id.clone()),
        agent_mode: true,
        model_config_id: Some(model.id.clone()),
    };
    let a1 = chat.create_conversation(make(&first)).await.unwrap();
    let _a2 = chat.create_conversation(make(&first)).await.unwrap();
    let b1 = chat.create_conversation(make(&second)).await.unwrap();
    let enter = |group: &AiChatGroup, preferred: Option<String>| PrepareAiProjectRequest {
        agent_only: true,
        view_id: uuid::Uuid::new_v4().to_string(),
        project_id: group.id.clone(),
        preferred_conversation_id: preferred,
    };
    assert_eq!(
        chat.prepare_project(enter(&first, Some(a1.id.clone())))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        a1.id
    );
    assert_eq!(
        chat.prepare_project(enter(&second, Some(a1.id.clone())))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        b1.id
    );
    assert_eq!(
        chat.prepare_project(enter(&first, None))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        a1.id
    );
    let ordinary = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: false,
            ..make(&first)
        })
        .await
        .unwrap();
    let mut ordinary_entry = enter(&first, Some(ordinary.id.clone()));
    ordinary_entry.agent_only = false;
    assert_eq!(
        chat.prepare_project(ordinary_entry)
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        ordinary.id
    );
    assert_eq!(
        chat.prepare_project(enter(&first, Some(ordinary.id)))
            .await
            .unwrap()
            .resume
            .unwrap()
            .id,
        a1.id
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    std::fs::write(a.join("AGENTS.md"), "本项目规则。".repeat(1000)).unwrap();
    let original = projects::Selection::open(&a).unwrap().identity;
    assert!(
        ProjectRun::prepare_selected(&a, &original)
            .unwrap()
            .prompt
            .contains("code repository")
    );
    assert!(ProjectRun::prepare_selected(&b, &original).is_err());
    std::fs::rename(&a, fixture.path().join("moved")).unwrap();
    std::fs::create_dir(&a).unwrap();
    assert!(ProjectRun::prepare_selected(&a, &original).is_err());
    let replacement = chat.bind_scope(a.clone()).await.unwrap();
    assert_ne!(replacement.id, first.id);
    assert!(
        chat.group(&first.id)
            .await
            .unwrap()
            .project_directory
            .is_none()
    );
    assert_eq!(std::fs::read_dir(a).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled Node runtime and isolated SQLite; local provider only"]
async fn agent_reconnect_and_host_restart_resume_same_task_and_receipt() {
    let ready = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (base, requests, server) = gated_provider(Some((ready.clone(), release.clone()))).await;
    // Keep the original verification receipts in view across restart and regeneration.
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
    let group = chat
        .create_group(CreateAiChatGroupRequest {
            existing_directory: None,
            create_directory: false,
            parent_directory: chat.select_project_parent(root.path().to_owned()).unwrap(),
            existing_group_id: None,
            name: "Recovery".into(),
        })
        .await
        .unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("fixture".into()),
            group_id: Some(group.id),
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "T04 fixture"),
            Channel::new(|_| Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into())),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), ready.notified())
        .await
        .expect("final model call after committed tool receipt");
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let capture = events.clone();
    let subscribed = chat
        .subscribe(
            SubscribeAiChatTaskRequest {
                conversation_id: conv.id.clone(),
            },
            Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(s) = body {
                    capture.lock().push(serde_json::from_str(&s).unwrap());
                }
                Ok(())
            }),
        )
        .await
        .unwrap();
    assert_eq!(subscribed.task_id, task.task_id);
    {
        let snapshots = events.lock();
        assert!(
            snapshots
                .windows(2)
                .all(|w| w[1]["sequence"].as_u64() == w[0]["sequence"].as_u64().map(|n| n + 1))
        );
        assert!(
            snapshots
                .iter()
                .any(|e| e["payload"]["todos"][0]["content"] == "核对 D17")
        );
        assert!(snapshots.iter().any(|e| {
            e["payload"]["calls"]
                .as_array()
                .is_some_and(|calls| calls.len() == 3)
        }));
    }
    // Keep the committed bytes at the crash boundary, before the original owner finishes.
    let copy = tempfile::tempdir().unwrap();
    let database = copy.path().join("restart.sqlite");
    sqlx::query("VACUUM INTO ?")
        .bind(database.to_str().unwrap())
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
    release.notify_one();

    let persistence = Persistence::for_test(&database, Arc::new(TestDataProtector)).await;
    let fresh = AiChatService::new(
        &persistence,
        copy.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
        None,
    );
    let ai = Arc::new(AiService::new(AiRepository::from_persistence(&persistence)).unwrap());
    if !cfg!(windows) {
        // This fixture deliberately refuses required tool calls after the NTFS denial.
        let mut settings = fresh.agent_settings().await.unwrap();
        settings.parameters.insert("TOOL_CORRECTIONS".into(), 1);
        fresh.save_agent_settings(&ai, settings).await.unwrap();
    }
    fresh.recover_interrupted().await.unwrap();
    fresh.resume_agent_tasks(ai.clone()).await.unwrap();
    let message = terminal_message(&fresh, &task).await;
    assert_eq!(message.todos[0].content, "核对 D17");
    if cfg!(windows) {
        assert_eq!(
            message.status,
            AiChatMessageStatus::Completed,
            "{message:?}"
        );
        assert_eq!(message.content, "Reply from model-one");
        assert_eq!(
            message.todos[0].status,
            super::super::agent::TodoStatus::Completed
        );
        assert_eq!(message.tool_calls.len(), 4);
    } else {
        assert_eq!(message.status, AiChatMessageStatus::Failed, "{message:?}");
        assert_eq!(
            message.agent_failure_code.as_deref(),
            Some("ai.agent_todos_pending")
        );
        assert_eq!(message.content, "项目写回需要本地 NTFS，验证未通过");
        assert_eq!(
            message.todos[0].status,
            super::super::agent::TodoStatus::Pending
        );
        assert_eq!(message.tool_calls.len(), 3);
        assert!(
            message.tool_calls[1]
                .output
                .as_deref()
                .is_some_and(|text| text.contains("ai.task_writeback_unavailable"))
        );
    }
    let pool = fresh.pool().unwrap();
    let receipts: i32 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_agent_operations WHERE task_id=? AND name='sandbox.change' AND receipt IS NOT NULL",
    )
    .bind(&task.task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(receipts, 2);
    {
        let mut captured = execution_requests(&requests.lock(), 2);
        captured.retain(|body| {
            !body["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .is_some_and(|text| text.starts_with("Existing summary:"))
        });
        assert_eq!(captured.len(), 7);
        if !cfg!(windows) {
            for request in &captured[5..] {
                assert_eq!(request["tool_choice"], "required");
            }
        }
        let before = &captured[3]["messages"].as_array().unwrap()[1..];
        let after = &captured[4]["messages"].as_array().unwrap()[1..];
        assert_eq!(before.last().unwrap()["tool_call_id"], "verify-1");
        assert_eq!(before, after);
        assert!(
            captured[5]["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .starts_with("Reconcile the open todo list")
        );
    }
    let mut regenerate = request(&conv.id, "");
    regenerate.regenerate_assistant_message_id = Some(task.assistant_message_id.clone());
    let regenerated = fresh
        .start_generation(ai, None, regenerate, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert_ne!(regenerated.task_id, task.task_id);
    let new_message = terminal_message(&fresh, &regenerated).await;
    if cfg!(windows) {
        assert_eq!(
            new_message.status,
            AiChatMessageStatus::Completed,
            "{new_message:?}"
        );
        assert_eq!(
            new_message.tool_calls[1].status,
            AgentToolStatus::Completed,
            "{:?}",
            new_message.tool_calls
        );
        assert_eq!(
            std::fs::read(root.path().join("Recovery/report.md")).unwrap(),
            b"offline fixture"
        );
    } else {
        assert_eq!(
            new_message.status,
            AiChatMessageStatus::Failed,
            "{new_message:?}"
        );
        assert_eq!(
            new_message.agent_failure_code.as_deref(),
            Some("ai.agent_todos_pending")
        );
        assert!(!root.path().join("Recovery/report.md").exists());
    }
    fresh.shutdown();
    fresh.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled Node, isolated SQLite and local HTTP fixture"]
async fn model_timeout_recovers_same_task_without_duplicate_tool() {
    let (base, requests, server) = mock_provider().await;
    let (_dir, chat, mut ai, model, _) = fixture(&base).await;
    Arc::get_mut(&mut ai).unwrap().agent_model_timeout = Duration::from_millis(1200);
    let conv = conversation(&chat, true, &model.id).await;
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "model timeout after clock"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    let counts: (i64, i64, i64) =
        sqlx::query_as("SELECT attempts,model_calls,tool_calls FROM ai_agent_runs WHERE task_id=?")
            .bind(&task.task_id)
            .fetch_one(chat.pool().unwrap())
            .await
            .unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{message:?}"
    );
    assert_eq!(message.content, "Reply from model-one");
    assert_eq!(counts, (2, 3, 1));
    assert_eq!(
        message
            .tool_calls
            .iter()
            .filter(|c| c.name == "current_datetime")
            .count(),
        1
    );
    let captured = requests.lock();
    assert_eq!(captured.len(), 3);
    let before = &captured[1]["messages"].as_array().unwrap()[1..];
    let after = &captured[2]["messages"].as_array().unwrap()[1..];
    assert_eq!(before.last().unwrap()["tool_call_id"], "date-1");
    assert_eq!(before, after);
}

#[tokio::test]
async fn g06_process_loss_releases_conversation_lease_and_preserves_the_journal() {
    use crate::infrastructure::ai_agent_repository::StorageRequest;
    const ROOT: &str = "TOOLS_DESKTOP_G06_CHILD_DIR";
    const THREAD: &str = "TOOLS_DESKTOP_G06_CHILD_THREAD";
    const TASK: &str = "TOOLS_DESKTOP_G06_CHILD_TASK";
    if let Some(directory) = std::env::var_os(ROOT) {
        let root = PathBuf::from(directory);
        let thread = std::env::var(THREAD).unwrap();
        let id = std::env::var(TASK).unwrap();
        let persistence =
            Persistence::for_test(&root.join("agent.sqlite"), Arc::new(TestDataProtector)).await;
        let child = AiChatService::new(
            &persistence,
            &root,
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
            None,
        );
        let _lease = child.lock_agent_thread(&thread).await.unwrap().unwrap();
        let store = AgentJournal::new(child.pool().unwrap(), &thread, &id);
        let checkpoint = StorageRequest::Put {
            id: uuid::Uuid::new_v4().to_string(),
            parent: None,
            data: ("json".into(), "YQ==".into()),
            todos: None,
        };
        store.storage(checkpoint).await.unwrap();
        assert_eq!(store.admit_model().await.unwrap(), 1);
        assert!(
            store
                .begin_operation("sandbox-origin", "sandbox.origin", &json!({}))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .begin_operation("opaque", "fixture.write", &json!({"key":"D17"}))
                .await
                .unwrap()
                .is_none()
        );
        std::fs::write(root.join("ready"), b"before snapshot dispatch").unwrap();
        std::future::pending::<()>().await;
        return;
    }

    let (root, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conv = conversation(&chat, true, &model.id).await;
    let (user, assistant) = chat
        .create_generation_messages(&request(&conv.id, "isolated G06"), &[])
        .await
        .unwrap();
    let task = uuid::Uuid::new_v4().to_string();
    let store = AgentJournal::new(chat.pool().unwrap(), &conv.id, &task);
    let options: RunOptions = serde_json::from_value(json!({
        "model": model.id, "group": null, "trace_order": null, "plugins": [], "selections": []
    }))
    .unwrap();
    store
        .start(&user.id, &assistant.id, &options)
        .await
        .unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut child = tokio::process::Command::new(exe)
        .arg("g06_process_loss_releases_conversation_lease_and_preserves_the_journal")
        .env(ROOT, root.path())
        .env(THREAD, &conv.id)
        .env(TASK, &task)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while !root.path().join("ready").is_file() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "fixture child exited before the saved boundary"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(chat.lock_agent_thread(&conv.id).await.unwrap().is_none());
    child.kill().await.unwrap();
    let _lease = chat.lock_agent_thread(&conv.id).await.unwrap().unwrap();
    store.claim_resume(1, 3).await.unwrap();
    assert_eq!(store.admit_model().await.unwrap(), 2);
    assert_eq!(
        store
            .begin_operation("sandbox-origin", "sandbox.origin", &json!({}))
            .await
            .unwrap_err()
            .code,
        "ai.agent_operation_uncertain",
        "the old generic reservation path incorrectly blocked the read-only recovery"
    );
    assert!(store.sandbox_origin().await.unwrap().is_none());
    let bytes = serde_json::to_string(&super::super::sandbox::Snapshot::default()).unwrap();
    store
        .finish_operation("sandbox-origin", &bytes, false)
        .await
        .unwrap();
    assert_eq!(store.sandbox_origin().await.unwrap(), Some((bytes, false)));
    assert_eq!(
        store
            .begin_operation("opaque", "fixture.write", &json!({"key":"D17"}))
            .await
            .unwrap_err()
            .code,
        "ai.agent_operation_uncertain"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled agent and loopback provider, isolated SQLite"]
async fn agent_quota_failure_keeps_the_reason_without_a_duplicate_model_call() {
    let (base, requests, provider) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if matches!(
                event["payload"]["type"].as_str(),
                Some("completed" | "failed")
            ) {
                tx.try_send(event["payload"].clone()).unwrap();
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(ai, None, request(&conv.id, "quota failure fixture"), sink)
        .await
        .unwrap();
    let live = tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .unwrap()
        .unwrap();
    provider.abort();
    let _ = provider.await;
    assert_eq!(live["type"], "failed");
    assert_eq!(live["code"], "ai.insufficient_quota");
    let detail = live["message"].as_str().unwrap();
    assert!(
        detail.contains("第 1 次模型调用失败")
            && detail.contains("额度不足")
            && detail.contains("HTTP 429"),
        "{detail}"
    );
    assert!(!detail.contains("private-provider-text"));
    let history = chat
        .messages(ListAiChatMessagesRequest {
            conversation_id: conv.id.clone(),
            before_sequence: None,
            limit: 10,
        })
        .await
        .unwrap();
    let saved = history
        .items
        .iter()
        .find(|item| item.id == task.assistant_message_id)
        .unwrap();
    assert_eq!(saved.status, AiChatMessageStatus::Failed);
    assert_eq!(saved.agent_failure_message.as_deref(), Some(detail));
    assert_eq!(
        saved.agent_failure_code.as_deref(),
        Some("ai.insufficient_quota")
    );
    assert_eq!(requests.lock().len(), 1);
    let (_, retry) = chat
        .prepare_regeneration_message(&conv.id, &saved.id, AiChatGenerationKind::Chat)
        .await
        .unwrap();
    assert!(retry.agent_failure_message.is_none() && retry.agent_failure_code.is_none());
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled sidecar and isolated loopback model"]
async fn t11_network_exhaustion_preserves_the_failure_and_allows_regeneration() {
    let (base, requests, server) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            tx.send(event["payload"].clone()).unwrap();
        }
        Ok(())
    });
    let task = chat
        .start_generation(
            ai.clone(),
            None,
            request(&conv.id, "t11 offline fixture"),
            sink,
        )
        .await
        .unwrap();
    let (attempts, reply) = tokio::time::timeout(Duration::from_secs(45), async {
        let mut attempts = Vec::new();
        loop {
            let frame = rx.recv().await.unwrap();
            if frame["type"] == "reconnecting" {
                attempts.push(frame["attempt"].as_u64().unwrap());
            }
            if frame["type"] == "failed" {
                break (attempts, frame);
            }
            assert_ne!(frame["type"], "completed");
        }
    })
    .await
    .unwrap();
    assert_eq!(attempts, [1, 2, 3, 4, 5, 0]);
    assert_eq!(requests.lock().len(), 6);
    let saved = chat.message(&task.assistant_message_id).await.unwrap();
    assert_eq!(saved.status, AiChatMessageStatus::Failed);
    assert_eq!(
        saved.agent_failure_code.as_deref(),
        Some("ai.network_failed")
    );
    assert_eq!(
        saved.agent_failure_message.as_deref(),
        reply["message"].as_str()
    );
    let mut retry = request(&conv.id, "");
    retry.regenerate_assistant_message_id = Some(saved.id.clone());
    let next = chat
        .start_generation(ai, None, retry, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert_ne!(next.task_id, task.task_id);
    assert_eq!(next.assistant_message_id, saved.id);
    let recovered = terminal_message(&chat, &next).await;
    assert_eq!(recovered.status, AiChatMessageStatus::Completed);
    assert!(recovered.agent_failure_code.is_none() && !recovered.content.is_empty());
    assert_eq!(requests.lock().len(), 7);
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn terminal_todo_readback_preserves_unfinished_work() {
    use crate::modules::ai::agent::TodoStatus;

    let (_dir, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conversation = conversation(&chat, true, &model.id).await;
    let (_, message) = chat
        .create_generation_messages(&request(&conversation.id, "fixture"), &[])
        .await
        .unwrap();
    let raw = json!([
        {"content":"已核验", "status":"completed"},
        {"content":"验收浏览器", "status":"in_progress"},
        {"content":"交付资料", "status":"pending"},
    ]);
    sqlx::query("UPDATE ai_chat_messages SET todos_json=? WHERE id=?")
        .bind(raw.to_string())
        .bind(&message.id)
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(
        chat.message(&message.id).await.unwrap().todos[1].status,
        TodoStatus::InProgress,
    );
    chat.finish_assistant(&message.id, "部分已验收", "completed")
        .await
        .unwrap();
    let saved = chat.message(&message.id).await.unwrap();
    assert_eq!(saved.status, AiChatMessageStatus::Completed);
    assert_eq!(
        saved
            .todos
            .into_iter()
            .map(|todo| todo.status)
            .collect::<Vec<_>>(),
        [
            TodoStatus::Completed,
            TodoStatus::Pending,
            TodoStatus::Pending
        ],
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled sidecar and isolated loopback model"]
async fn next_turn_uses_its_captured_model_and_rejects_a_deleted_selection() {
    let (base, requests, server) = mock_provider().await;
    let (_dir, chat, ai, first, second) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128_000,
        512,
    )
    .await;
    let conversation = conversation(&chat, true, &first.id).await;

    let mut queued = request(&conversation.id, "plain benchmark fixture");
    queued.model_config_id = Some(second.id.clone());
    let task = chat
        .start_generation(ai.clone(), None, queued, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert_eq!(task.model_config_id.as_deref(), Some(second.id.as_str()));
    assert_eq!(
        terminal_message(&chat, &task).await.status,
        AiChatMessageStatus::Completed
    );
    assert_eq!(requests.lock()[0]["model"], second.model_id);
    assert_eq!(
        chat.conversation(&conversation.id)
            .await
            .unwrap()
            .model_config_id
            .as_deref(),
        Some(first.id.as_str()),
    );

    let mut missing = request(&conversation.id, "missing queued model");
    missing.model_config_id = Some(uuid::Uuid::new_v4().to_string());
    let error = chat
        .start_generation(ai, None, missing, Channel::new(|_| Ok(())))
        .await
        .unwrap_err();
    assert_eq!(error.code, "ai.model_not_found");
    assert_eq!(requests.lock().len(), 1);

    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled sidecar and isolated loopback model"]
async fn oversized_write_is_corrected_in_the_original_graph_with_prior_tool_receipt() {
    let (base, requests, server) = bounded_provider(None, 3 * 1024 * 1024).await;
    let (_dir, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        1_000_000,
        512,
    )
    .await;
    let conv = conversation(&chat, true, &model.id).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "oversized write fixture"),
            Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                    let event: Value = serde_json::from_str(&raw).unwrap();
                    let _ = tx.send(event["payload"].clone());
                }
                Ok(())
            }),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let event = rx.recv().await.unwrap();
            assert_ne!(event["type"], "failed");
            if event["type"] == "completed" {
                break;
            }
        }
    })
    .await
    .unwrap();
    let saved = terminal_message(&chat, &task).await;
    assert_eq!(saved.status, AiChatMessageStatus::Completed);
    assert!(saved.content.contains("已完成修正后的写入"));
    assert!(saved.agent_failure_code.is_none());
    assert_eq!(saved.tool_calls.len(), 2);
    assert_eq!(saved.tool_calls[0].name, "current_datetime");
    assert_eq!(saved.tool_calls[0].status, AgentToolStatus::Completed);
    assert_eq!(saved.tool_calls[1].name, "write_file");
    assert_eq!(saved.tool_calls[1].status, AgentToolStatus::Completed);
    assert_eq!(saved.tool_calls[1].id, "bounded-write");
    assert_eq!(saved.tool_calls[1].arguments.len(), MAX_TOOL_ARGUMENT_BYTES);
    {
        let captured = requests.lock();
        let requests: Vec<_> = captured
            .iter()
            .filter(|body| {
                body["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty())
            })
            .collect();
        assert_eq!(requests.len(), 4);
        assert!(
            requests[2]
                .to_string()
                .contains("cohesive files by responsibility")
        );
        assert!(
            requests[2]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["tool_call_id"] == "date-1")
        );
        assert!(
            requests[3]
                .to_string()
                .contains("Large historical tool arguments were omitted")
        );
        assert!(
            requests[3]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["tool_call_id"] == "bounded-write")
        );
        assert!(!requests[2].to_string().contains("界界"));
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn steering_preserves_turn_order_and_serializes_final_admission() {
    use crate::infrastructure::ai_agent_repository::StorageRequest;
    let (_dir, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conv = conversation(&chat, true, &model.id).await;
    let (user, assistant) = chat
        .create_generation_messages(&request(&conv.id, "first"), &[])
        .await
        .unwrap();
    let mut compression = request(&conv.id, "/压缩");
    compression.context_compression = true;
    let (compression_user, compression_reply) = chat
        .create_generation_messages(&compression, &[])
        .await
        .unwrap();
    sqlx::query("UPDATE ai_chat_messages SET status='completed' WHERE id IN (?, ?)")
        .bind(&assistant.id)
        .bind(&compression_reply.id)
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    chat.prepare_regeneration_message(&conv.id, &assistant.id, AiChatGenerationKind::Chat)
        .await
        .unwrap();
    let store = AgentJournal::new(
        chat.pool().unwrap(),
        &conv.id,
        &uuid::Uuid::new_v4().to_string(),
    );
    let options = RunOptions {
        scheduled: None,
        model: model.id,
        group: None,
        directories: None,
        trace_order: None,
        plugins: vec![],
        selections: vec![],
        recover_tool_traces: false,
        steering_closed: false,
        command_permission: Default::default(),
    };
    store
        .start(&user.id, &assistant.id, &options)
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let wrong = AgentJournal::new(chat.pool().unwrap(), "other", &store.task);
    assert!(
        wrong
            .append_steering(&id, "update", 2000, || (4, 1))
            .await
            .is_err()
    );
    let active = ActiveChatTask::new(
        AiChatTask {
            model_config_id: None,
            conversation_id: conv.id.clone(),
            task_id: store.task.clone(),
            user_message_id: user.id.clone(),
            assistant_message_id: assistant.id.clone(),
            generation_kind: AiChatGenerationKind::Chat,
            agent_execution: true,
            context_compression: false,
            status: AiChatTaskStatus::Running,
        },
        CancellationToken::new(),
        None,
    );
    active.text.lock().push_str("先🔎看");
    active.publish_agent_tool(
        serde_json::from_value(
            json!({"id":"read", "name":"read_file", "arguments":"{}", "status":"running"}),
        )
        .unwrap(),
        None,
    );
    chat.inner
        .active
        .lock()
        .insert(conv.id.clone(), active.clone());
    let steer = || ControlAgentRequest {
        conversation_id: conv.id.clone(),
        task_id: store.task.clone(),
        action: AgentAction::Steer {
            id: id.clone(),
            content: "update".into(),
        },
    };
    chat.control_agent(steer()).await.unwrap();
    active.text.lock().push_str("后续");
    chat.control_agent(steer()).await.unwrap();
    assert!(
        store
            .append_steering(&id, "different", 2000, || (4, 1))
            .await
            .is_err()
    );
    assert!(!user.is_steering && !assistant.is_steering);
    let inserted = chat.message(&id).await.unwrap();
    assert!(inserted.is_steering);
    assert_eq!(inserted.sequence, user.sequence + 1);
    let fork = chat
        .branch_conversation(BranchAiChatRequest {
            source_conversation_id: conv.id.clone(),
            through_message_id: None,
        })
        .await
        .unwrap();
    let history = chat
        .messages(ListAiChatMessagesRequest {
            conversation_id: fork.id,
            before_sequence: None,
            limit: 10,
        })
        .await
        .unwrap();
    let flags: Vec<_> = history
        .items
        .iter()
        .map(|message| message.is_steering)
        .collect();
    assert_eq!(flags, [false, true, false, false, false]);
    let positions = &history.items[2].steering_positions;
    assert_eq!(positions.len(), 1);
    assert_eq!(positions[0].sequence, inserted.sequence);
    assert_eq!(positions[0].text_offset_utf16, 4);
    assert_eq!(positions[0].tool_count, 1);
    assert_eq!(
        chat.message(&assistant.id).await.unwrap().sequence,
        user.sequence + 2
    );
    for compression in [compression_user, compression_reply] {
        let moved = chat.message(&compression.id).await.unwrap();
        assert!(moved.context_compression);
        assert_eq!(moved.sequence, compression.sequence + 1);
    }
    assert_eq!(
        store
            .storage(StorageRequest::Steering {
                seen: 0,
                finish: true
            })
            .await
            .unwrap()
            .reply,
        json!([[id, "update"]])
    );
    let late = uuid::Uuid::new_v4().to_string();
    let (close, send) = tokio::join!(
        store.storage(StorageRequest::Steering {
            seen: 1,
            finish: true
        }),
        store.append_steering(&late, "late", 2000, || (4, 1))
    );
    let received = close.unwrap().reply;
    if send.is_ok() {
        assert_eq!(received, json!([[late, "late"]]));
        store
            .storage(StorageRequest::Steering {
                seen: 2,
                finish: true,
            })
            .await
            .unwrap();
    } else {
        assert_eq!(received, json!([]));
    }
    let err = store
        .append_steering(&uuid::Uuid::new_v4().to_string(), "closed", 2000, || (4, 1))
        .await
        .unwrap_err();
    assert_eq!(err.code, "ai.agent_steering_closed");
}

#[tokio::test]
async fn journal_scopes_receipts_pending_writes_and_valid_plans_to_the_attempt() {
    use crate::infrastructure::ai_agent_repository::StorageRequest;
    let (_dir, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conv = conversation(&chat, true, &model.id).await;
    let (user, assistant) = chat
        .create_generation_messages(&request(&conv.id, "fixture"), &[])
        .await
        .unwrap();
    let next = || {
        AgentJournal::new(
            chat.pool().unwrap(),
            &conv.id,
            &uuid::Uuid::new_v4().to_string(),
        )
    };
    let journal = next();
    let options = RunOptions {
        scheduled: None,
        steering_closed: false,
        command_permission: Default::default(),
        directories: None,
        trace_order: None,
        recover_tool_traces: false,
        model: model.id,
        group: None,
        plugins: vec![],
        selections: vec![],
    };
    journal
        .start(&user.id, &assistant.id, &options)
        .await
        .unwrap();
    assert!(journal.claim_worker_recovery(1, 0).await.is_err());
    assert!(!journal.claim_worker_recovery(1, 3).await.unwrap());
    assert!(journal.claim_worker_recovery(1, 3).await.is_err());
    assert!(journal.claim_worker_recovery(2, 1).await.is_err());
    let checkpoint = uuid::Uuid::new_v4().to_string();
    let put = |id: &str, todos: Value| {
        serde_json::from_value::<StorageRequest>(
            json!({"op":"put","id":id,"data":["json","YQ=="],"todos":todos}),
        )
        .unwrap()
    };
    let list = json!([{"content":"A","status":"completed"},{"content":"A","status":"pending"}]);
    assert_eq!(
        journal
            .storage(put(&checkpoint, list.clone()))
            .await
            .unwrap()
            .todos
            .unwrap()
            .len(),
        2
    );
    assert!(
        journal
            .storage(put(&checkpoint, list.clone()))
            .await
            .unwrap()
            .todos
            .is_none()
    );
    assert!(
        journal
            .storage(put(
                &uuid::Uuid::new_v4().to_string(),
                json!([{"content":"A","status":"unknown"}])
            ))
            .await
            .unwrap()
            .todos
            .is_none()
    );
    assert_eq!(chat.message(&assistant.id).await.unwrap().todos.len(), 2);
    let writes = |path, task, data| {
        serde_json::from_value::<StorageRequest>(json!({"op":"writes","task":task,"path":path,"id":checkpoint,"rows":[[0,"messages",["json",data]]]})).unwrap()
    };
    journal.storage(writes("b", "t1", "Yg==")).await.unwrap();
    journal.storage(writes("a", "t2", "YQ==")).await.unwrap();
    journal.storage(writes("a", "t2", "Yw==")).await.unwrap();
    let get =
        || serde_json::from_value::<StorageRequest>(json!({"op":"get","id":checkpoint})).unwrap();
    let unrelated = AgentJournal::new(
        chat.pool().unwrap(),
        &uuid::Uuid::new_v4().to_string(),
        &journal.task,
    );
    assert!(unrelated.storage(get()).await.is_err());
    let result = journal.storage(get()).await.unwrap();
    assert_eq!(
        result.reply["writes"],
        json!([
            ["t2", "messages", ["json", "YQ=="]],
            ["t1", "messages", ["json", "Yg=="]]
        ])
    );
    assert!(
        journal
            .begin_operation("op", "tool", &json!({"n":1}))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        journal
            .begin_operation("op", "tool", &json!({"n":1}))
            .await
            .unwrap_err()
            .code,
        "ai.agent_operation_uncertain"
    );
    journal.finish_operation("op", "D17", false).await.unwrap();
    assert_eq!(
        journal
            .begin_operation("op", "tool", &json!({"n":1}))
            .await
            .unwrap(),
        Some(("D17".into(), false))
    );
    assert_eq!(
        journal
            .begin_operation("op", "tool", &json!({"n":2}))
            .await
            .unwrap_err()
            .code,
        "ai.agent_checkpoint_invalid"
    );
    assert!(journal.claim_worker_recovery(2, 3).await.unwrap());
    assert!(journal.claim_resume(3, 3).await.is_ok());
    assert_eq!(
        journal.claim_worker_recovery(4, 3).await.unwrap_err().code,
        "ai.agent_recovery_unavailable"
    );
    let mut args = json!({"target": "fixture", "value": ""});
    let overhead = args.to_string().len();
    let tool = "mcp__fixture__write";
    args["value"] = json!("x".repeat(MAX_TOOL_ARGUMENT_BYTES + 1 - overhead));
    assert_eq!(
        journal
            .begin_mcp_operation("oversized-mcp-call", tool, &args)
            .await
            .unwrap_err()
            .code,
        "ai.agent_tool_arguments_too_large",
    );
    args["value"] = json!("x".repeat(MAX_TOOL_ARGUMENT_BYTES - overhead));
    assert!(
        journal
            .begin_mcp_operation("first-dispatch", tool, &args)
            .await
            .unwrap()
            .is_none()
    );
    let reopened = AgentJournal::new(chat.pool().unwrap(), &conv.id, &journal.task);
    assert_eq!(
        reopened
            .begin_mcp_operation("changed-provider-id", tool, &args)
            .await
            .unwrap_err()
            .code,
        "ai.agent_operation_uncertain",
    );
    journal
        .finish_operation("first-dispatch", "verified receipt", false)
        .await
        .unwrap();
    assert_eq!(
        reopened
            .begin_mcp_operation("first-dispatch", tool, &args)
            .await
            .unwrap(),
        Some(("verified receipt".into(), false)),
    );
    use sha2::{Digest, Sha256};
    let call = "visible-screenshot";
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{}\0{call}", journal.task).as_bytes())
    );
    let key = format!("skill-browse-{digest}");
    journal
        .begin_operation(&key, "skills.browse", &json!({"screenshot":true}))
        .await
        .unwrap();
    assert_eq!(journal.screenshot(&digest).await.unwrap(), None);
    journal
        .finish_operation(&key, r#"{"png":"YWJj"}"#, false)
        .await
        .unwrap();
    assert_eq!(
        chat.agent_reply_screenshot(&conv.id, &assistant.id, call)
            .await
            .unwrap(),
        Some("YWJj".into())
    );
    assert_eq!(
        chat.agent_reply_screenshot(&uuid::Uuid::new_v4().to_string(), &assistant.id, call)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        chat.agent_reply_screenshot(&conv.id, &assistant.id, "wrong-call")
            .await
            .unwrap(),
        None
    );
    assert!(unrelated.screenshot(&digest).await.is_err());
    let cancel = tokio_util::sync::CancellationToken::new();
    let scope = crate::modules::ai::sandbox::Scope {
        project: None,
        store: &journal,
        slots: Arc::new(Semaphore::new(1)),
        cancellation: &cancel,
    };
    let mut sandbox = crate::modules::ai::sandbox::Sandbox::default();
    for (path, expected) in [
        (
            format!("/screenshots/{digest}.png"),
            json!({"error":null,"data":"YWJj"}),
        ),
        (
            format!("/screenshots/../{digest}.png"),
            json!({"error":"file_not_found"}),
        ),
        (
            format!("/screenshots/{digest}.jpg"),
            json!({"error":"file_not_found"}),
        ),
    ] {
        let result = sandbox
            .call(
                &scope,
                "read_file",
                "inspect",
                json!({"operation":"download","path":path}),
            )
            .await
            .unwrap();
        assert_eq!(result, expected);
    }
    let regenerated = next();
    regenerated
        .start(&user.id, &assistant.id, &options)
        .await
        .unwrap();
    assert_eq!(
        chat.agent_reply_screenshot(&conv.id, &assistant.id, call)
            .await
            .unwrap(),
        None
    );
    assert_eq!(regenerated.screenshot(&digest).await.unwrap(), None);
    assert!(regenerated.storage(get()).await.unwrap().reply.is_null());
    assert_eq!(
        regenerated
            .begin_operation("new", "tool", &json!({"n":1}))
            .await
            .unwrap(),
        Some(("D17".into(), false))
    );
}

#[path = "agent_swe_tests.rs"]
mod swe;

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled Windows Agent runtime, WSL and loopback fixture"]
async fn windows_execute_through_chat_and_original_wsl_default() {
    for (prompt, decision, expected, status) in [
        (
            "Windows CMD fixture",
            Some(0),
            "host-cmd-ok",
            AgentToolStatus::Failed,
        ),
        (
            "Windows PowerShell fixture",
            Some(0),
            "中文Win32NT",
            AgentToolStatus::Completed,
        ),
        (
            "Windows full access fixture",
            None,
            "full-access-42",
            AgentToolStatus::Completed,
        ),
        (
            "Windows pwsh fixture",
            Some(0),
            "pwsh-7",
            AgentToolStatus::Completed,
        ),
        (
            "Windows deny fixture",
            Some(1),
            "ai.windows_command_declined",
            AgentToolStatus::Failed,
        ),
        (
            "/cmd echo direct-cmd && echo second",
            None,
            "second",
            AgentToolStatus::Completed,
        ),
        (
            "/powershell Write-Output 'line one'\nWrite-Output 'line two'",
            None,
            "line two",
            AgentToolStatus::Completed,
        ),
        (
            "/pwsh Write-Output $PSVersionTable.PSVersion.Major",
            None,
            "7",
            AgentToolStatus::Completed,
        ),
        (
            "/cmd echo requested",
            Some(1),
            "ai.windows_command_declined",
            AgentToolStatus::Failed,
        ),
        (
            "Windows direct version fixture",
            None,
            "Microsoft Windows",
            AgentToolStatus::Completed,
        ),
        (
            "Windows repeated fixture",
            Some(0),
            "reused",
            AgentToolStatus::Completed,
        ),
        (
            "Windows memory fixture",
            None,
            "FreePhysicalMemory",
            AgentToolStatus::Completed,
        ),
        (
            "Windows memory cwd fixture",
            None,
            "FreePhysicalMemory",
            AgentToolStatus::Completed,
        ),
        (
            "Windows direct CPU fixture",
            None,
            "LoadPercentage",
            AgentToolStatus::Completed,
        ),
        (
            "Windows direct ranking fixture",
            None,
            "PercentProcessorTime",
            AgentToolStatus::Completed,
        ),
        (
            "Windows custom cwd fixture",
            Some(1),
            "ai.windows_command_declined",
            AgentToolStatus::Failed,
        ),
        (
            "Windows default WSL fixture",
            None,
            "Linux",
            AgentToolStatus::Completed,
        ),
    ] {
        if (prompt == "Windows pwsh fixture" || prompt.starts_with("/pwsh "))
            && crate::modules::terminal::profiles::executable_for(
                crate::contracts::ShellKind::PowerShell7,
            )
            .is_none()
        {
            continue;
        }
        eprintln!("Windows execute chat case: {prompt}");
        let (base, requests, server) = mock_provider().await;
        let (_temp, chat, ai, model, _) = fixture(&base).await;
        let conversation = conversation(&chat, true, &model.id).await;
        let (send, mut recv) = tokio::sync::mpsc::channel(2);
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                let event: Value = serde_json::from_str(&raw).unwrap();
                if event["payload"]["type"] == "questionPanel"
                    && event["payload"]["batch"].is_object()
                {
                    let _ = send.try_send(event["payload"]["batch"].clone());
                }
            }
            Ok(())
        });
        let mut request = request(&conversation.id, prompt);
        if prompt == "Windows full access fixture" {
            request.command_permission = super::AgentCommandPermission::FullAccess;
        }
        let task = chat
            .start_generation(ai.clone(), None, request, channel)
            .await
            .unwrap();
        if let Some(index) = decision {
            let batch = tokio::select! {
                next = recv.recv() => match next {
                    Some(batch) => batch,
                    None => { let message = chat.message(&task.assistant_message_id).await.unwrap(); panic!("command UI closed for {prompt}; requests: {}; message: {message:?}", requests.lock().len()) },
                },
                message = terminal_message(&chat, &task) => panic!("missing command confirmation for {prompt}: {message:?}"),
            };
            let title = batch["questions"][0]["question"].as_str().unwrap();
            let details = batch["commandDetails"].as_str().unwrap();
            assert!(!title.contains("工作目录") && !title.contains("解释器"));
            assert!(title.contains("智能体说明") || title.contains("Windows 版本"));
            assert!(details.contains("工作目录") && details.contains("超时"));
            if prompt == "Windows repeated fixture" {
                assert!(title.contains("生成一个测试标识") && details.contains("NewGuid"));
            }
            chat.control_agent(ControlAgentRequest {
                conversation_id: conversation.id.clone(),
                task_id: task.task_id.clone(),
                action: AgentAction::AnswerQuestion {
                    id: batch["id"].as_str().unwrap().to_owned(),
                    index: 0,
                    answer: super::super::agent_questions::AgentQuestionAnswer::Choice(index),
                },
            })
            .await
            .unwrap();
        }
        let message = tokio::select! {
            biased;
            Some(_) = recv.recv() => panic!("unexpected confirmation panel for {prompt}"),
            message = terminal_message(&chat, &task) => message,
        };
        assert_eq!(
            message.status,
            AiChatMessageStatus::Completed,
            "{message:?}"
        );
        if prompt == "Windows repeated fixture" {
            assert_eq!(message.tool_calls.len(), 2);
            let receipts: Vec<Value> = message
                .tool_calls
                .iter()
                .map(|call| serde_json::from_str(call.output.as_deref().unwrap()).unwrap())
                .collect();
            assert_eq!(receipts[0]["stdout"], receipts[1]["stdout"]);
            assert_eq!(receipts[1]["reused"], true);
        } else {
            assert_eq!(message.tool_calls.len(), 1, "{message:?}");
        }
        let call = message.tool_calls.last().unwrap();
        assert_eq!(call.status, status, "{call:?}");
        assert!(
            call.output.as_deref().unwrap().contains(expected),
            "{call:?}"
        );
        if prompt == "Windows CMD fixture" {
            let receipt: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
            assert_eq!(receipt["exitCode"], 7);
        }
        if prompt.starts_with("Windows memory ") {
            let receipt: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
            let memory: Value = serde_json::from_str(receipt["stdout"].as_str().unwrap()).unwrap();
            let total = memory["TotalVisibleMemorySize"].as_u64().unwrap();
            assert!(total > 0 && memory["FreePhysicalMemory"].as_u64().unwrap() <= total);
            if prompt == "Windows memory cwd fixture" {
                assert_eq!(receipt["cwd"], std::env::var("USERPROFILE").unwrap());
            }
        }
        if prompt == "Windows direct CPU fixture" || prompt == "Windows direct ranking fixture" {
            let receipt: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
            assert_eq!(receipt["exitCode"], 0);
            let data: Value = serde_json::from_str(receipt["stdout"].as_str().unwrap()).unwrap();
            let rows = data
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(&data));
            assert!(!rows.is_empty());
            if prompt == "Windows direct CPU fixture" {
                assert!(rows.iter().all(|row| {
                    row["LoadPercentage"].as_u64().is_some_and(|n| n <= 100)
                        && row["NumberOfLogicalProcessors"]
                            .as_u64()
                            .is_some_and(|n| n > 0)
                }));
            } else {
                assert!(rows.len() <= 10);
                assert!(
                    rows.iter()
                        .all(|row| row["IDProcess"].as_u64().is_some_and(|id| id > 0)
                            && row["PercentProcessorTime"].is_number())
                );
            }
        }
        let captured = requests.lock();
        let body = captured.last().unwrap();
        let tools: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["function"]["name"] == "execute")
            .collect();
        assert_eq!(tools.len(), 1);
        assert!(
            tools[0]["function"]["parameters"]["properties"]
                .get("runtime")
                .is_some()
        );
        assert!(body["messages"].as_array().unwrap().iter().any(|m| {
            m["role"] == "tool"
                && m["content"]
                    .to_string()
                    .contains(if prompt == "Windows repeated fixture" {
                        "沿用此前"
                    } else {
                        expected
                    })
        }));
        drop(captured);
        server.abort();
        let _ = server.await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a bundled Agent and an isolated Responses fixture"]
async fn agent_selected_hosted_images_roundtrip() {
    let port: u16 = std::env::var("TOOLBOX_IMAGE_FIXTURE_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let fixture: Value = serde_json::from_slice(
        &std::fs::read(std::env::var_os("TOOLBOX_IMAGE_FIXTURE_CONFIG").unwrap()).unwrap(),
    )
    .unwrap();
    let expected_saved = fixture["expectedSaved"].as_u64().unwrap_or(2) as usize;
    let expected_failure = fixture["expectedFailureCode"].as_str();
    let model_name = fixture["model"].as_str().unwrap();
    let (_directory, chat, ai, model, _) = model_fixture(
        &format!("http://127.0.0.1:{port}/v1"),
        "fixture-only",
        model_name,
        AiApiFormat::Responses,
        Arc::new(TestDataProtector),
    )
    .await;
    ai.update_model(crate::modules::ai::domain::UpdateAiModelRequest {
        id: model.id.clone(),
        provider_id: model.provider_id,
        model_id: model.model_id,
        display_name: model.display_name,
        icon: None,
        category: AiModelCategory::Multimodal,
        is_default: true,
        config: serde_json::from_value(fixture["config"].clone()).unwrap(),
    })
    .await
    .unwrap();
    let conversation = conversation(&chat, true, &model.id).await;
    let mut input = request(&conversation.id, "生成2张苹果手机的1:1尺寸的高清图片");
    input.extra_body_selections = serde_json::from_value(fixture["selections"].clone()).unwrap();
    let task = chat
        .start_generation(ai, None, input, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(620), async {
        loop {
            let message = chat.message(&task.assistant_message_id).await.unwrap();
            if message.status != AiChatMessageStatus::Streaming {
                break message;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        message.status,
        if expected_failure.is_some() {
            AiChatMessageStatus::Failed
        } else {
            AiChatMessageStatus::Completed
        },
        "{:?}",
        message.agent_failure_message,
    );
    assert_eq!(message.agent_failure_code.as_deref(), expected_failure);
    let completed = message
        .tool_calls
        .iter()
        .filter(|call| call.name == "image_generation" && call.status == AgentToolStatus::Completed)
        .count();
    assert_eq!(
        completed,
        expected_saved,
        "tool records: {:?}",
        message
            .tool_calls
            .iter()
            .map(|c| (&c.name, &c.status))
            .collect::<Vec<_>>()
    );
    assert_eq!(message.attachments.len(), expected_saved);
    for (index, attachment) in message.attachments.iter().enumerate() {
        let preview = chat.read_attachment_preview(&attachment.id).await.unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(preview.data_base64)
            .unwrap();
        assert_eq!(
            validate_attachment(&preview.media_type, &bytes).unwrap().0,
            AiChatAttachmentKind::Image
        );
        if let Some(dir) = std::env::var_os("TOOLBOX_IMAGE_FIXTURE_OUTPUT") {
            let ext = preview.media_type.strip_prefix("image/").unwrap();
            let path = PathBuf::from(dir).join(format!("iphone-{}.{ext}", index + 1));
            use std::io::Write;
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        }
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

#[cfg(windows)]
#[path = "mcp_live_tests.rs"]
mod mcp_live_tests;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled Node, isolated SQLite and local HTTP fixture"]
async fn saved_runtime_parameters_apply_on_next_start_and_do_not_change_the_active_run() {
    let (base, requests, server) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let mut settings = chat.agent_settings().await.unwrap();
    settings.parameters.insert("MAX_SUBAGENTS".into(), 0);
    settings.parameters.insert("MAX_MODEL_CALLS".into(), 1);
    chat.save_agent_settings(&ai, settings.clone())
        .await
        .unwrap();
    let start = |text: &str| {
        chat.start_generation(
            ai.clone(),
            None,
            request(&conv.id, text),
            Channel::new(|_| Ok(())),
        )
    };
    let first = start("ask for the clock").await.unwrap();
    settings.parameters.clear();
    settings.parameters.insert("MAX_SUBAGENTS".into(), 3);
    chat.save_agent_settings(&ai, settings).await.unwrap();
    let limited = terminal_message(&chat, &first).await;
    let next = start("plain benchmark fixture").await.unwrap();
    let completed = terminal_message(&chat, &next).await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
    assert_eq!(limited.status, AiChatMessageStatus::Failed, "{limited:?}");
    assert_eq!(
        limited.agent_failure_code.as_deref(),
        Some("ai.agent_step_limit")
    );
    assert_eq!(
        completed.status,
        AiChatMessageStatus::Completed,
        "{completed:?}"
    );
    let captured = requests.lock();
    assert_eq!(captured.len(), 2);
    let delegated = |body: &Value| {
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "task")
    };
    assert!(!delegated(&captured[0]));
    assert!(delegated(&captured[1]));
    assert!(
        captured[1]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("at most 3 subtask")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled Node, isolated SQLite and local HTTP fixture"]
async fn configured_agent_deadline_drains_the_worker_without_cancelling_the_conversation() {
    let (base, _, server) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let mut settings = chat.agent_settings().await.unwrap();
    settings.parameters.insert("TASK_TIMEOUT_S".into(), 1);
    chat.save_agent_settings(&ai, settings).await.unwrap();
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "t11 offline fixture"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
    assert_eq!(message.status, AiChatMessageStatus::Failed, "{message:?}");
    assert_eq!(
        message.agent_failure_code.as_deref(),
        Some("ai.agent_timeout"),
        "{message:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the bundled TypeScript Agent runtime and a local loopback server"]
async fn agent_pdf_reaches_loopback() {
    let (base, requests, server) = mock_provider().await;
    let (_directory, chat, ai, mut model, _) = fixture(&base).await;
    model.config.capabilities.supports_vision = true;
    ai.update_model(crate::modules::ai::domain::UpdateAiModelRequest {
        id: model.id.clone(),
        provider_id: model.provider_id,
        model_id: model.model_id,
        display_name: model.display_name,
        icon: None,
        category: AiModelCategory::Multimodal,
        is_default: true,
        config: model.config,
    })
    .await
    .unwrap();
    let conversation = conversation(&chat, true, &model.id).await;
    let data = base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.7\n%%EOF");
    let attachment = chat
        .upload_attachment(UploadAiChatAttachmentRequest {
            conversation_id: conversation.id.clone(),
            file_name: "report.pdf".into(),
            media_type: "application/pdf".into(),
            data_base64: data.clone(),
        })
        .await
        .unwrap();
    let mut input = request(&conversation.id, "Read the PDF");
    input.attachment_ids.push(attachment.id);
    let task = chat
        .start_generation(ai, None, input, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    server.abort();
    let _ = server.await;
    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{:?} {:?}",
        message.agent_failure_code,
        message.agent_failure_message
    );
    let captured = requests.lock();
    let file = captured[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .flat_map(|message| message["content"].as_array().into_iter().flatten())
        .find(|part| part["type"] == "file")
        .unwrap();
    assert_eq!(file["file"]["filename"], "report.pdf");
    assert_eq!(
        file["file"]["file_data"],
        format!("data:application/pdf;base64,{data}")
    );
}
