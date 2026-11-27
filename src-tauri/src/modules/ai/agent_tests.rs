use super::*;
use crate::infrastructure::ai_repository::{AiModelInput, AiRepository};
use crate::infrastructure::protection::TestDataProtector;
use crate::modules::ai::agent::{AgentAction, AgentToolStatus, ControlAgentRequest};
use crate::modules::ai::domain::{
    AiApiFormat, AiModel, AiModelCategory, AiModelConfig, GenerationDefaults,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn fixture(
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

async fn conversation(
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

fn request(conversation_id: &str, content: &str) -> StartAiChatGenerationRequest {
    StartAiChatGenerationRequest {
        conversation_id: conversation_id.into(),
        content: content.into(),
        attachment_ids: vec![],
        regenerate_assistant_message_id: None,
        web_search_enabled: false,
        generation_kind: AiChatGenerationKind::Chat,
        context_compression: false,
        extra_body_selections: vec![],
        mcp_plugin_ids: Vec::new(),
        image_generation_options: None,
    }
}

async fn terminal_message(chat: &AiChatService, task: &AiChatTask) -> AiChatMessage {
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
pub(crate) async fn project_mcp_roundtrip(
    base_url: &str,
    services: McpPluginService,
    selected: Vec<String>,
) -> AiChatMessage {
    let (directory, mut chat, ai, model, _) = fixture(base_url).await;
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
                chat.request_history(&conversation.id)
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
        .request_history(&agent.id)
        .await
        .expect("agent history");
    let text = format!("{history:?}");
    assert!(text.contains("UTC datetime"));
    assert!(!text.contains("ordinary secret marker"));
    assert!(
        !format!(
            "{:?}",
            chat.request_history(&normal.id)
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

    let history = chat.request_history(&agent.id).await.unwrap();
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

#[cfg(windows)]
#[path = "agent_memory_tests.rs"]
mod memory;

async fn mock_provider() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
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
        // Test-only server: bounded connections, request size, and lifetime.
        for _ in 0..12 {
            let Ok(Ok((mut stream, _))) =
                tokio::time::timeout(Duration::from_secs(30), listener.accept()).await
            else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 8192];
            let body = loop {
                let size = stream.read(&mut buffer).await.expect("read request");
                if size == 0 {
                    return;
                }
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
                .is_some_and(|message| message["content"] == "quota failure fixture")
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
            let tool = body.get("tools").is_some()
                && (!has_tool_result || (recovery && after_plan))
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
            let delta = if let Some(delta) = memory_delta.or_else(|| context::delta(&body)) {
                delta
            } else if fs_fixture || review {
                let calls = if review {
                    &review_calls[..]
                } else {
                    &fs_calls[..]
                };
                match calls.get(fs_step) {
                    Some((name, args)) => {
                        json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("fs-{fs_step}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
                    }
                    None if review => {
                        json!({"role":"assistant","content":"## 审查结果\n已检查 src/auth.ts。"})
                    }
                    None => json!({"role":"assistant","content":"done"}),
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
    assert!(captured[4].get("tools").is_none());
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
    assert!(ordinary.get("tools").is_none());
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
    assert_eq!(captured.len(), 12);
    for (round, bodies) in captured.chunks_exact(4).enumerate() {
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
            bodies[2]["messages"]
                .to_string()
                .contains("actual-project-source")
        );
        assert!(
            bodies[3]["messages"]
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
    let (root, chat, ai, model, _) = fixture(&base).await;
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
    fresh.recover_interrupted().await.unwrap();
    fresh.resume_agent_tasks(ai.clone()).await.unwrap();
    let message = terminal_message(&fresh, &task).await;
    assert_eq!(
        message.status,
        AiChatMessageStatus::Completed,
        "{message:?}"
    );
    assert_eq!(message.content, "Reply from model-one");
    assert_eq!(message.todos[0].content, "核对 D17");
    assert_eq!(message.tool_calls.len(), 3);
    let pool = fresh.pool().unwrap();
    let receipts: i32 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_agent_operations WHERE task_id=? AND name='sandbox.change' AND receipt IS NOT NULL",
    )
    .bind(&task.task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(receipts, 2);
    assert_eq!(requests.lock().len(), 5);
    let mut regenerate = request(&conv.id, "");
    regenerate.regenerate_assistant_message_id = Some(task.assistant_message_id.clone());
    let regenerated = fresh
        .start_generation(ai, None, regenerate, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    assert_ne!(regenerated.task_id, task.task_id);
    let new_message = terminal_message(&fresh, &regenerated).await;
    assert_eq!(
        new_message.status,
        AiChatMessageStatus::Completed,
        "{new_message:?}"
    );
    assert_eq!(new_message.tool_calls[1].status, AgentToolStatus::Completed);
    assert_eq!(
        std::fs::read(root.path().join("Recovery/report.md")).unwrap(),
        b"offline fixture"
    );
    fresh.shutdown();
    fresh.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled agent and loopback provider, isolated SQLite"]
async fn agent_failure_reason_survives_delivery_history_and_regeneration() {
    let (base, _requests, provider) = mock_provider().await;
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let conv = conversation(&chat, true, &model.id).await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let sink = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "failed" {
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
    assert_eq!(saved.agent_failure_message.as_deref(), Some(detail));
    assert_eq!(saved.agent_failure_code.as_deref(), live["code"].as_str());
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
async fn t11_network_exhaustion_releases_task_and_regenerates_empty_reply() {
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
    let (attempts, failure) = tokio::time::timeout(Duration::from_secs(45), async {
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
    assert_eq!(failure["code"], "ai.network_failed");
    assert_eq!(requests.lock().len(), 6);
    let saved = chat.message(&task.assistant_message_id).await.unwrap();
    assert_eq!(saved.status, AiChatMessageStatus::Failed);
    assert!(saved.content.is_empty());
    assert_eq!(
        saved.agent_failure_message.as_deref(),
        failure["message"].as_str()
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
    let regenerated = next();
    regenerated
        .start(&user.id, &assistant.id, &options)
        .await
        .unwrap();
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
