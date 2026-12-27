use super::*;

const PARENT: &str = "CTX_PARENT_CAPTURE";
const CHILD: &str = "CTX_CHILD_CAPTURE";
const FORK_PARENT: &str = "CHECK_FORK_PARENT_V1";
const FORK_READ: &str = "CHECK_FORK_READ_V1";
const RECALL: &str = "CTX_RECALL";
const REFERENCE: &str = "DELEGATED_REF=";
const PREVIEW: &str = "CTX_CHILD_PREVIEW";

// Read both IDs from the model-visible text so a missing or damaged reference fails the test.
fn reference(text: &str) -> Option<(&str, &str)> {
    let value = text.split_once(REFERENCE)?.1;
    let (source, tail) = value.split_once('/')?;
    uuid::Uuid::parse_str(source).ok()?;
    let call = tail.get(.."context-reader:".len() + 36)?;
    uuid::Uuid::parse_str(call.strip_prefix("context-reader:")?).ok()?;
    Some((source, call))
}

pub(super) fn delta(body: &Value) -> Option<Value> {
    let messages = body["messages"].as_array()?;
    let current = messages.iter().rev().find(|m| m["role"] == "user")?["content"].as_str()?;
    let last = messages.last()?;
    let answer = |s: String| json!({"role":"assistant","content":s});
    let tool = |id: &str, name: &str, args: Value| {
        json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function",
            "function":{"name":name,"arguments":args.to_string()}}]})
    };
    if current == FORK_READ {
        return Some(if last["role"] == "user" {
            tool(
                "fork-read-file",
                "read",
                json!({"path":"/project/fork.txt"}),
            )
        } else if last["content"].to_string().contains("LOCAL_CHILD_EVIDENCE") {
            answer("verified-branch".into())
        } else {
            answer("reader-failed".into())
        });
    }
    if current == FORK_PARENT {
        return Some(if last["role"] == "user" {
            tool(
                "fork-assignment",
                "spawn_agent",
                json!({
                    "name":"核对分支证据","description":"读取已授权项目文件",
                    "role":"context-reader","context":{"mode":"fork"},"prompt":FORK_READ
                }),
            )
        } else {
            answer("parent-observed".into())
        });
    }
    if current.contains("verified-branch") && body.to_string().contains(FORK_PARENT) {
        return Some(answer("parent-observed".into()));
    }
    if body.get("tools").is_none() && current.contains("END_DATA_JSON") && current.contains(PARENT)
    {
        let (source, call) = reference(current)?;
        return Some(answer(format!(
            "<summary>\n任务概览：检查日志\n当前状态：已登记\n重要发现：证据已归档\n下一步：按引用核对\n需要保留的上下文：{REFERENCE}{source}/{call}\n</summary>"
        )));
    }
    match current {
        PARENT if last["role"] == "user" => Some(tool(
            "delegate",
            "task",
            json!({
                "subagent_type": "context-reader", "description": CHILD,
            }),
        )),
        PARENT => reference(last["content"].as_str()?).map(|_| answer("captured".into())),
        CHILD if last["role"] == "user" => Some(tool(
            "read-log",
            "read_file",
            json!({
                "file_path":"/project/events.log","limit":300
            }),
        )),
        CHILD => {
            let content = last["content"].as_str()?;
            let pointer: Value =
                serde_json::from_str(content.strip_prefix("read_evidence ")?.lines().next()?)
                    .ok()?;
            Some(answer(format!(
                "{REFERENCE}{}/{}",
                pointer["source"].as_str()?,
                pointer["call"].as_str()?
            )))
        }
        RECALL if last["role"] == "user" => {
            let (source, call) = messages
                .iter()
                .filter_map(|m| m["content"].as_str())
                .find_map(reference)?;
            Some(tool(
                "verify-page",
                "read_evidence",
                json!({"source":source,"call":call,"offset":0,"limit":2048}),
            ))
        }
        RECALL => {
            let page: Value = serde_json::from_str(last["content"].as_str()?).ok()?;
            let target = page["text"]
                .as_str()?
                .split_once("CTX_OBSERVED=")?
                .1
                .get(..36)?;
            uuid::Uuid::parse_str(target).ok()?;
            Some(answer(target.into()))
        }
        _ => None,
    }
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled desktop runtime; isolated SQLite and loopback provider"]
async fn delegated_receipt_survives_host_summary_and_memory_projection() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, mut ai, model, _) = fixture(&base).await;
    Arc::get_mut(&mut ai).unwrap().test_legacy_tools = true;
    let project = root.path().join("context-reader-project");
    std::fs::create_dir(&project).unwrap();
    let hidden = uuid::Uuid::new_v4().to_string();
    let log = format!(
        "{PREVIEW}\n{}CTX_OBSERVED={hidden}\n{}",
        "ordinary row\n".repeat(60),
        "long observation per row\n".repeat(200)
    );
    std::fs::write(project.join("events.log"), log).unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("Delegation recall".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let send = async |text: &str, compress: bool| {
        let mut req = request(&conv.id, text);
        req.context_compression = compress;
        let task = chat
            .start_generation(ai.clone(), None, req, Channel::new(|_| Ok(())))
            .await
            .unwrap();
        let msg = terminal_message(&chat, &task).await;
        assert_eq!(msg.status, AiChatMessageStatus::Completed, "{msg:?}");
        (task, msg)
    };
    let (_, saved) = send("记住本项目使用两空格缩进。", false).await;
    assert_eq!(saved.content, "已记住当前项目缩进：两空格。");
    let (first, msg) = send(PARENT, false).await;
    assert_eq!(msg.content, "captured");
    let persisted = chat.message(&first.assistant_message_id).await.unwrap();
    let child = persisted
        .tool_calls
        .iter()
        .find(|c| c.name == "read_file")
        .unwrap();
    assert_eq!(child.status, AgentToolStatus::Completed);
    assert!(child.output.as_deref().unwrap().contains(&hidden));
    let task = persisted
        .tool_calls
        .iter()
        .find(|c| c.name == "task")
        .unwrap();
    assert_eq!(task.status, AgentToolStatus::Completed);
    assert_eq!(
        reference(task.output.as_deref().unwrap()),
        Some((first.task_id.as_str(), child.id.as_str()))
    );
    {
        let captured = requests.lock();
        assert_eq!(captured.len(), 4);
        let parent_system = &captured[0]["messages"][0]["content"];
        assert!(parent_system.as_str().unwrap().contains("缩进 = 两空格"));
        assert!(!captured[1].to_string().contains("缩进 = 两空格"));
        assert!(!captured[1].to_string().contains(PARENT));
        assert!(captured[2].to_string().contains(PREVIEW));
        assert!(!captured[3].to_string().contains(PREVIEW));
        assert!(!captured[3].to_string().contains(&hidden));
    }
    // The host keeps the newest exchange intact. Add a newer turn so the delegated turn is summarized.
    for (role, text) in [
        (AiChatRole::User, "准备交接"),
        (AiChatRole::Assistant, "已准备"),
    ] {
        chat.insert_message(
            &conv.id,
            role,
            AiChatGenerationKind::Chat,
            text,
            "completed",
        )
        .await
        .unwrap();
    }
    let (_, summary) = send("/压缩", true).await;
    assert_eq!(
        reference(&summary.content),
        Some((first.task_id.as_str(), child.id.as_str()))
    );
    let (_, reply) = send(RECALL, false).await;
    assert_eq!(reply.content, hidden);
    assert_eq!(reply.tool_calls.len(), 1);
    assert_eq!(reply.tool_calls[0].name, "read_evidence");
    {
        let captured = requests.lock();
        let summary_input = captured
            .iter()
            .find(|body| body.to_string().contains("END_DATA_JSON"))
            .unwrap();
        assert!(!summary_input.to_string().contains(PREVIEW));
        assert!(!summary_input.to_string().contains(&hidden));
        let recall_input = &captured[captured.len() - 2];
        assert!(
            recall_input["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("缩进 = 两空格")
        );
        assert!(!recall_input.to_string().contains(PREVIEW));
        assert!(!recall_input.to_string().contains(&hidden));
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
#[ignore = "requires bundled desktop runtime; isolated SQLite and loopback provider"]
async fn subagent_fork_uses_authorized_reader_and_persists_result() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = fixture(&base).await;
    let project = root.path().join("fork-project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("fork.txt"), "LOCAL_CHILD_EVIDENCE").unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("Branch leases".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let task = chat
        .start_generation(
            ai.clone(),
            None,
            request(&conv.id, FORK_PARENT),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let msg = terminal_message(&chat, &task).await;
    server.abort();
    let _ = server.await;
    assert_eq!(msg.status, AiChatMessageStatus::Completed, "{msg:?}");
    let saved = chat.message(&task.assistant_message_id).await.unwrap();
    let spawn = saved
        .tool_calls
        .iter()
        .find(|c| c.name == "spawn_agent")
        .unwrap();
    assert_eq!(spawn.status, AgentToolStatus::Completed);
    let read = saved
        .tool_calls
        .iter()
        .find(|c| c.name == "read_file")
        .unwrap();
    assert_eq!(read.parent_call_id.as_deref(), Some(spawn.id.as_str()));
    assert_eq!(read.status, AgentToolStatus::Completed, "{read:?}");
    assert!(
        read.output
            .as_deref()
            .unwrap()
            .contains("LOCAL_CHILD_EVIDENCE")
    );
    let listing = crate::infrastructure::ai_agent_repository::subagent_ui(
        chat.pool().unwrap(),
        &conv.id,
        "list",
        json!({}),
    )
    .await
    .unwrap();
    let rows = listing["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["parentCallId"], spawn.id);
    assert_eq!(rows[0]["name"], "核对分支证据");
    assert_eq!(rows[0]["context"]["mode"], "fork");
    assert_eq!(rows[0]["state"], "succeeded", "{listing}");
    assert_eq!(rows[0]["result"], "verified-branch");
    assert_eq!(rows[0]["delivered"], true);
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let captured = requests.lock();
    let fork = captured
        .iter()
        .find(|r| {
            r["messages"]
                .as_array()
                .is_some_and(|m| m.last().is_some_and(|last| last["content"] == FORK_READ))
        })
        .unwrap();
    assert!(fork.to_string().contains(FORK_PARENT));
    assert_eq!(fork["model"], captured[0]["model"]);
    let parent = captured
        .iter()
        .find(|r| r.to_string().contains("verified-branch"))
        .unwrap();
    assert!(!parent.to_string().contains("LOCAL_CHILD_EVIDENCE"));
}
