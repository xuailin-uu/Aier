use super::*;

#[cfg(windows)]
#[path = "skill_live_tests.rs"]
mod skill_live;

#[path = "agent_delegation_tests.rs"]
mod delegation;

// The fixture selects its next response solely from the captured wire request.
pub(super) fn delta(body: &Value) -> Option<Value> {
    #[cfg(windows)]
    if let Some(reply) = super::stack::delta(body).or_else(|| skill_live::browser_delta(body)) {
        return Some(reply);
    }
    if let Some(reply) = skills_delta(body).or_else(|| delegation::delta(body)) {
        return Some(reply);
    }
    let messages = body["messages"].as_array()?;
    let wire = messages
        .iter()
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let last = messages.last()?;
    let content = last["content"].as_str().unwrap_or("");
    let text = |s: String| json!({"role":"assistant","content":s});
    if wire.contains("EFF_MIXED_READS") {
        if last["role"] == "tool" {
            return Some(text("mixed verified".into()));
        }
        let batch=(0..32).map(|i|{
            let path=format!("/project/test{i:02}.txt");
            let (name,args)=if i%2==0 {
                ("read_file",json!({"file_path":path,"offset":1,"limit":1}))
            } else {("grep",json!({"path":path,"pattern":"a+b","output_mode":"content"}))};
            json!({"index":i,"id":format!("mixed-{i}"),"type":"function","function":{"name":name,"arguments":args.to_string()}})
        }).collect::<Vec<_>>();
        return Some(json!({"role":"assistant","tool_calls":batch}));
    }
    if wire.contains("WINDOW_POLICY") {
        let answer = if wire.contains("END_DATA_JSON") {
            "<summary>\n任务概览：WINDOW_POLICY\n当前状态：已登记\n重要发现：E4\n下一步：继续\n需要保留的上下文：原证据\n</summary>"
        } else {
            "WINDOW_POLICY ok"
        };
        return Some(text(answer.into()));
    }
    let call = |id: &str, name: &str, args: Value| {
        json!({"role":"assistant","tool_calls":[
        {"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    };
    if wire.contains("P0C_STAGED_PROJECT_FIXTURE") && body["tools"].is_array() {
        let action = |id, input| call(id, "project", json!({"op":"call","target":"changes","input":input}));
        return Some(match last["tool_call_id"].as_str() {
            None => action("stage-begin", json!({"action":"begin"})),
            Some("stage-begin") => call("stage-write", "write",
                json!({"path":"file.txt","content":"verified fixture"})),
            Some("stage-write") => {
                let command = if wire.contains("P0C_STAGED_PROJECT_FIXTURE fail") { "exit 7" }
                    else { "test \"$(cat file.txt)\" = 'verified fixture'" };
                action("stage-check", json!({"action":"verify","command":command}))
            }
            Some("stage-check") => text("staging fixture complete".into()),
            _ => text("unexpected staging receipt".into()),
        });
    }
    let source = || {
        wire.split("T09_SOURCE=")
            .nth(1)?
            .get(..36)
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
    };
    if body.get("tools").is_none() && wire.contains("T09_SOURCE=") {
        return source().map(|id| text(format!("<summary>\n任务概览：复核 E4\n当前状态：日志已保存 T09_SOURCE={id}\n重要发现：失败字段待回读\n下一步：read_evidence source={id} call=E4\n需要保留的上下文：保留证据编号\n</summary>")));
    }
    if wire.contains("EFF_CHECK") {
        let task = source()?;
        return Some(match last["tool_call_id"].as_str() {
            None => call(
                "eff_plan",
                "write_todos",
                json!({"todos":[{"content":"核对字段","status":"in_progress"}]}),
            ),
            Some("eff_plan") => call(
                "eff_job",
                "background_task",
                json!({"action":"start","job":{"kind":"evidence","source":task,"call":"E4","offset":0,"target":{"kind":"until","literal":"item_date EMPTY"}},"completeTodo":"核对字段"}),
            ),
            Some("eff_job") => call(
                "eff_batch",
                "read_batch",
                json!({"items":[{"path":"/project/events.log","literal":"EMPTY"},{"path":"/project/missing.txt"}]}),
            ),
            Some("eff_batch") => {
                let job = messages.iter().find(|m| m["tool_call_id"] == "eff_job")?;
                let receipt: Value = serde_json::from_str(job["content"].as_str()?).ok()?;
                call(
                    "eff_collect",
                    "background_task",
                    json!({"action":"collect","handle":receipt["handle"]}),
                )
            }
            Some("eff_collect") if content.contains("matched") => text("verified".into()),
            _ => text("unverified".into()),
        });
    }
    if wire.contains("T09_RECALL") {
        let id = source()?;
        let (offset, page_id) = match last["tool_call_id"].as_str() {
            Some("page-1") => (
                serde_json::from_str::<Value>(content).ok()?["next"].as_u64()?,
                "page-2",
            ),
            Some("page-2") if content.contains("item_date EMPTY") => {
                return Some(text("E4 item_date EMPTY".into()));
            }
            Some(_) => return Some(text("unverified".into())),
            None => (0, "page-1"),
        };
        return Some(call(
            page_id,
            "read_evidence",
            json!({"source":id,"call":"E4","offset":offset,"limit":2048}),
        ));
    }
    if wire.contains("T09_CAPTURE") {
        if last["role"] == "user" {
            return Some(call(
                "E4",
                "read_file",
                json!({"file_path":"/project/events.log","limit":400}),
            ));
        }
        let pointer: Value =
            serde_json::from_str(content.strip_prefix("read_evidence ")?.lines().next()?).ok()?;
        return Some(text(format!(
            "T09_SOURCE={} E4",
            pointer["source"].as_str()?
        )));
    }
    None
}

#[tokio::test]
async fn chat_regeneration_after_manual_compression_reuses_original_prompt() {
    let (base, requests, server) = mock_provider().await;
    let (_root, chat, ai, model, _) = fixture(&base).await;
    for has_earlier_turn in [false, true] {
        let thread = conversation(&chat, false, &model.id).await;
        if has_earlier_turn {
            for (role, content) in [
                (AiChatRole::User, "WINDOW_POLICY earlier prompt"),
                (AiChatRole::Assistant, "earlier answer"),
            ] {
                chat.insert_message(
                    &thread.id,
                    role,
                    AiChatGenerationKind::Chat,
                    content,
                    "completed",
                )
                .await
                .unwrap();
            }
        }
        let prompt = "WINDOW_POLICY original prompt";
        let (user, reply) = chat
            .create_generation_messages(&request(&thread.id, prompt), &[])
            .await
            .unwrap();
        sqlx::query(
            "UPDATE ai_chat_messages SET status='completed',content='obsolete reply' WHERE id=?",
        )
        .bind(&reply.id)
        .execute(chat.pool().unwrap())
        .await
        .unwrap();

        let mut compact = request(&thread.id, "/压缩");
        compact.context_compression = true;
        let compression = chat
            .start_generation(ai.clone(), None, compact, Channel::new(|_| Ok(())))
            .await
            .unwrap();
        let receipt = terminal_message(&chat, &compression).await;
        assert_eq!(
            receipt.status,
            AiChatMessageStatus::Completed,
            "{receipt:?}"
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            while !chat
                .inner
                .finished
                .lock()
                .contains_key(&compression.task_id)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let summary = chat.context_summary(&thread.id).await.unwrap().unwrap();
        assert_eq!(summary.through_sequence < user.sequence, has_earlier_turn);

        let mut retry = request(&thread.id, "");
        retry.regenerate_assistant_message_id = Some(reply.id.clone());
        let regenerated = chat
            .start_generation(ai.clone(), None, retry, Channel::new(|_| Ok(())))
            .await
            .unwrap();
        assert_eq!(regenerated.user_message_id, user.id);
        assert_eq!(regenerated.assistant_message_id, reply.id);
        let result = terminal_message(&chat, &regenerated).await;
        assert_eq!(result.content, "WINDOW_POLICY ok", "{result:?}");
        assert_eq!(
            chat.message(&receipt.id).await.unwrap().status,
            AiChatMessageStatus::Completed
        );
        assert_eq!(
            chat.context_summary(&thread.id).await.unwrap().is_some(),
            has_earlier_turn
        );
        let request = requests.lock().last().cloned().unwrap();
        let history = request["messages"].as_array().unwrap();
        assert_eq!(history.last().unwrap()["content"], prompt);
        assert!(!history.iter().any(|message| {
            message["content"] == "/压缩" || message["content"] == "obsolete reply"
        }));
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled desktop runtime; isolated SQLite and loopback provider"]
async fn t09_context_receipt_roundtrip() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = fixture(&base).await;
    let project = root.path().join("t09");
    std::fs::create_dir(&project).unwrap();
    let log = format!(
        "{}item_date EMPTY\n{}",
        "ok observation\n".repeat(120),
        "ok observation\n".repeat(240)
    );
    std::fs::write(project.join("events.log"), &log).unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("T09".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let send = |prompt: &str| {
        chat.start_generation(
            ai.clone(),
            None,
            request(&conv.id, prompt),
            Channel::new(|_| Ok(())),
        )
    };
    let first = send("T09_CAPTURE 读取原始日志").await.unwrap();
    let captured = terminal_message(&chat, &first).await;
    assert_eq!(
        captured.content,
        format!("T09_SOURCE={} E4", first.task_id),
        "{captured:?}"
    );
    assert!(
        captured.tool_calls[0]
            .output
            .as_ref()
            .unwrap()
            .contains("item_date EMPTY")
    );
    // Force host compression even after it has replaced the log body by the durable pointer.
    chat.insert_message(
        &conv.id,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        "background",
        "completed",
    )
    .await
    .unwrap();
    chat.insert_message(
        &conv.id,
        AiChatRole::Assistant,
        AiChatGenerationKind::Chat,
        &"旧资料".repeat(3500),
        "completed",
    )
    .await
    .unwrap();
    let second = send("T09_RECALL 只用单行给出编号、字段和失败原因")
        .await
        .unwrap();
    let reply = terminal_message(&chat, &second).await;
    assert_eq!(reply.content, "E4 item_date EMPTY", "{reply:?}");
    assert_eq!(reply.tool_calls.len(), 2);
    let pages: Vec<Value> = reply
        .tool_calls
        .iter()
        .map(|c| {
            assert_eq!(c.name, "read_evidence");
            serde_json::from_str(c.output.as_deref().unwrap()).unwrap()
        })
        .collect();
    assert!(
        !pages[0]["text"]
            .as_str()
            .unwrap()
            .contains("item_date EMPTY")
    );
    assert_eq!(pages[0]["next"], pages[1]["offset"]);
    assert!(
        pages[1]["text"]
            .as_str()
            .unwrap()
            .contains("item_date EMPTY")
    );
    let stored = chat.context_summary(&conv.id).await.unwrap().unwrap();
    assert!(stored.summary.contains(&first.task_id));
    let usage: Vec<(bool, i64, i64)> = sqlx::query_as("SELECT is_summary,input_tokens,output_tokens FROM ai_agent_model_usage WHERE task_id=? ORDER BY step")
        .bind(&second.task_id).fetch_all(chat.pool().unwrap()).await.unwrap();
    assert!(usage.iter().any(|r| r.0));
    assert_eq!(usage.iter().filter(|r| !r.0).count(), 3);
    assert_eq!(usage.len() + 2, requests.lock().len());
    assert!(usage.iter().all(|r| (r.1, r.2) == (100, 10)));
    assert_eq!(reply.usage.input_tokens, Some(100));
    assert_eq!(
        chat.message(&first.assistant_message_id)
            .await
            .unwrap()
            .tool_calls[0]
            .output,
        captured.tool_calls[0].output
    );
    // A second explicit compaction has no eligible new prefix. Keep the most recent complete turn.
    let before = requests.lock().len();
    let mut manual = request(&conv.id, "/压缩");
    manual.context_compression = true;
    let task = chat
        .start_generation(ai.clone(), None, manual, Channel::new(|_| Ok(())))
        .await
        .unwrap();
    let reused = terminal_message(&chat, &task).await;
    assert_eq!(reused.content, stored.summary);
    assert_eq!(reused.usage.input_tokens, Some(0));
    assert_eq!(requests.lock().len(), before);
    let after = chat.context_summary(&conv.id).await.unwrap().unwrap();
    assert_eq!(after.through_sequence, stored.through_sequence);
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
#[ignore = "bundled Node, temporary project, isolated SQLite and loopback provider"]
async fn previous_file_read_survives_source_replacement() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128000,
        512,
    )
    .await;
    let project = root.path().join("previous-read");
    std::fs::create_dir(&project).unwrap();
    let path = project.join("events.log");
    let marker = uuid::Uuid::new_v4().to_string();
    let log = format!(
        "{}item_date EMPTY {marker}\n{}",
        "ok observation\n".repeat(120),
        "ok observation\n".repeat(240)
    );
    std::fs::write(&path, log).unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("previous read".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let send = |prompt: &str| {
        chat.start_generation(
            ai.clone(),
            None,
            request(&conv.id, prompt),
            Channel::new(|_| Ok(())),
        )
    };
    let first = send("T09_CAPTURE 读取原始日志").await.unwrap();
    let capture = terminal_message(&chat, &first).await;
    assert_eq!(capture.content, format!("T09_SOURCE={} E4", first.task_id));
    assert!(!capture.content.contains(&marker));
    std::fs::write(&path, "replacement only").unwrap();
    requests.lock().clear();
    let next = send("T09_RECALL 从上轮读取记录中定位失败字段")
        .await
        .unwrap();
    let recalled = terminal_message(&chat, &next).await;
    assert_eq!(recalled.content, "E4 item_date EMPTY", "{recalled:?}");
    assert!(!recalled.tool_calls.is_empty());
    assert!(
        recalled
            .tool_calls
            .iter()
            .all(|call| call.name == "read_evidence")
    );
    assert!(recalled.tool_calls.iter().any(|call| {
        call.output
            .as_deref()
            .is_some_and(|text| text.contains(&marker))
    }));
    assert!(
        requests
            .lock()
            .iter()
            .any(|body| body["messages"]
                .as_array()
                .is_some_and(
                    |messages| messages.iter().any(|message| message["role"] == "tool"
                        && message["content"]
                            .as_str()
                            .is_some_and(|s| s.contains(&marker)))
                ))
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
#[ignore = "requires the bundled Node runtime and isolated loopback provider"]
async fn efficiency_host_receipts() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128000,
        512,
    )
    .await;
    let project = root.path().join("t09");
    std::fs::create_dir(&project).unwrap();
    let log = format!(
        "{}item_date EMPTY\n{}",
        "ok observation\n".repeat(120),
        "ok observation\n".repeat(240)
    );
    std::fs::write(project.join("events.log"), &log).unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("T09".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let send = |prompt: &str| {
        chat.start_generation(
            ai.clone(),
            None,
            request(&conv.id, prompt),
            Channel::new(|_| Ok(())),
        )
    };
    let first = send("T09_CAPTURE 读取原始日志").await.unwrap();
    let captured = terminal_message(&chat, &first).await;
    assert_eq!(
        captured.content,
        format!("T09_SOURCE={} E4", first.task_id),
        "{captured:?}"
    );
    assert!(
        captured.tool_calls[0]
            .output
            .as_ref()
            .unwrap()
            .contains("item_date EMPTY")
    );
    let task = send(&format!("EFF_CHECK T09_SOURCE={}", first.task_id))
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    assert_eq!(
        message.content, "verified",
        "{:?} {:?}",
        message.status, message.tool_calls
    );
    assert_eq!(message.tool_calls.len(), 4);
    assert!(
        message.tool_calls[2]
            .output
            .as_ref()
            .unwrap()
            .contains("\"matches\":[121]")
    );
    assert!(
        message.tool_calls[2]
            .output
            .as_ref()
            .unwrap()
            .contains("file_not_found")
    );
    assert_eq!(
        serde_json::to_value(&message.todos).unwrap()[0]["status"],
        "completed"
    );
    let journal = AgentJournal::new(chat.pool().unwrap(), &conv.id, &task.task_id);
    assert_eq!(journal.recorded_job_states().await.unwrap(), ["consumed"]);
    assert_eq!(
        journal.open_jobs().await.unwrap_err().code,
        "ai.agent_task_mismatch"
    );
    assert!(requests.lock().iter().any(|q| {
        q["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["tool_call_id"] == "eff_collect")
    }));
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "bundled Node, local model fixture, isolated project and SQLite"]
async fn mixed_read_concurrency_roundtrip() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128000,
        512,
    )
    .await;
    let mut settings = chat.agent_settings().await.unwrap();
    settings.parameters.insert("MAX_PARALLEL_READS".into(), 32);
    chat.save_agent_settings(&ai, settings).await.unwrap();
    assert_eq!(
        chat.agent_settings().await.unwrap().parameters["MAX_PARALLEL_READS"],
        32
    );
    let project = root.path().join("mixed");
    std::fs::create_dir(&project).unwrap();
    for i in 0..32 {
        std::fs::write(
            project.join(format!("test{i:02}.txt")),
            format!("skip this\na+b 位置-{i:02}\nnot a hit\n"),
        )
        .unwrap();
    }
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("mixed".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "EFF_MIXED_READS 检查本地文件"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
    assert_eq!(
        message.content, "mixed verified",
        "{:?} {:?}",
        message.status, message.tool_calls
    );
    assert_eq!(message.tool_calls.len(), 32);
    let captured = requests.lock();
    // Memory routing is an independent, tool-free request. Count it separately
    // so the two agent turns still catch any unintended tool-batch retries.
    let (turns, routing): (Vec<_>, Vec<_>) = captured.iter().partition(|body| {
        body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    });
    assert_eq!(routing.len(), 1);
    assert!(
        routing[0]["messages"][0]["content"]
            .as_str()
            .is_some_and(|prompt| prompt.contains("READ") && prompt.contains("SKIP"))
    );
    assert_eq!(turns.len(), 2);
    let messages = turns[1]["messages"].as_array().unwrap();
    for i in 0..32 {
        let id = format!("mixed-{i}");
        let tool = messages.iter().find(|m| m["tool_call_id"] == id).unwrap();
        let body = tool["content"].to_string();
        assert!(body.contains(&format!("位置-{i:02}")), "{id} {body}");
        assert!(!body.contains("skip this") && !body.contains("not a hit"));
    }
}

#[tokio::test]
async fn t09_pages_obey_thread_ownership_byte_boundaries_and_replay() {
    use crate::infrastructure::ai_agent_repository::StorageRequest;
    let (directory, chat, _, model, _) = fixture("http://127.0.0.1:1").await;
    async fn run(chat: &AiChatService, thread: &str, model: &str) -> AgentJournal {
        let (u, a) = chat
            .create_generation_messages(&request(thread, "test"), &[])
            .await
            .unwrap();
        let store = AgentJournal::new(
            chat.pool().unwrap(),
            thread,
            &uuid::Uuid::new_v4().to_string(),
        );
        store
            .start(
                &u.id,
                &a.id,
                &RunOptions {
                    knowledge: None,
                    scheduled: None,
                    runtime_parameters: None,
                    steering_closed: false,
                    command_permission: Default::default(),
                    model: model.into(),
                    group: None,
                    directories: None,
                    trace_order: None,
                    recover_tool_traces: false,
                    plugins: vec![],
                    selections: vec![],
                },
            )
            .await
            .unwrap();
        store
    }
    let prompt_thread = conversation(&chat, true, &model.id).await;
    let clarification = run(&chat, &prompt_thread.id, &model.id).await;
    let questions = json!([
        {"question":"范围","options":[{"label":"目录","description":""},{"label":"单文件","description":""}]},
        {"question":"输出","options":[{"label":"概要","description":""},{"label":"全文","description":""}]}
    ]);
    let arguments = json!({"questions":questions});
    clarification.begin_operation("restart-question", "sandbox.clarification", &arguments).await.unwrap();
    let open = |id| crate::modules::ai::agent_questions::QuestionSession::with_timeout(
        id, serde_json::from_value(questions.clone()).unwrap(), Some(Duration::from_secs(30)),
    ).unwrap();
    let first = open("first".into()).restore_clarification(&clarification, "restart-question").await.unwrap();
    let before = serde_json::to_value(first.snapshot()).unwrap();
    first.respond("first", Some((0, crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(1)))).await.unwrap();
    drop(first);
    let other_pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(directory.path().join("agent.sqlite")),
    ).await.unwrap();
    let reopened = AgentJournal::new(&other_pool, &prompt_thread.id, &clarification.task);
    assert!(reopened.begin_operation("restart-question", "sandbox.clarification", &arguments).await.unwrap().is_none());
    let panel = open("second".into()).restore_clarification(&reopened, "restart-question").await.unwrap();
    let restored = serde_json::to_value(panel.snapshot()).unwrap();
    assert_eq!(restored["answers"][0]["choice"], 1);
    assert_eq!(restored["expiresAtMs"], before["expiresAtMs"]);
    panel.respond("second", None).await.unwrap();
    let answers = panel.result().await;
    assert_eq!(answers["answers"][0]["answer"], "单文件");
    assert_eq!(answers["answers"][1]["source"], "skipped");
    reopened.finish_operation("restart-question", &answers.to_string(), false).await.unwrap();
    assert_eq!(reopened.begin_operation("restart-question", "sandbox.clarification", &arguments)
        .await.unwrap().unwrap(), (answers.to_string(), false));
    other_pool.close().await;

    let thread = conversation(&chat, true, &model.id).await;
    let other = conversation(&chat, true, &model.id).await;
    let ordinary = chat
        .insert_message(
            &thread.id,
            AiChatRole::User,
            AiChatGenerationKind::Chat,
            "routine
sample=013 ticks=572
API_KEY=private-fixture-value",
            "completed",
        )
        .await
        .unwrap();
    let owner = run(&chat, &thread.id, &model.id).await;
    let foreign = run(&chat, &other.id, &model.id).await;
    let spec = json!({"kind":"search","query":"rust"});
    let epoch = owner.generation().await.unwrap();
    let job = owner.register_job("a", &spec, 2, epoch).await.unwrap();
    let key = job["handle"].as_str().unwrap();
    assert_eq!(owner.register_job("b", &spec, 2, epoch).await.unwrap(), job);
    assert!(foreign.job(key).await.is_err());
    assert!(
        owner
            .transition_job(key, epoch + 1, "accepted", "received", None)
            .await
            .is_err()
    );
    owner
        .transition_job(key, epoch, "accepted", "received", Some(&json!(["result"])))
        .await
        .unwrap();
    let reopened = AgentJournal::new(chat.pool().unwrap(), &thread.id, &owner.task);
    assert_eq!(reopened.open_jobs().await.unwrap(), vec![key]);
    assert_eq!(
        reopened.job(key).await.unwrap()["payload"],
        json!(["result"])
    );
    reopened
        .transition_job(key, epoch, "received", "completed", Some(&json!("report")))
        .await
        .unwrap();
    reopened
        .transition_job(key, epoch, "completed", "consumed", None)
        .await
        .unwrap();
    assert_eq!(owner.job(key).await.unwrap()["report"], "report");
    let second = owner
        .register_job("c", &json!({"kind":"search","query":"other"}), 2, epoch)
        .await
        .unwrap();
    let key = second["handle"].as_str().unwrap();
    owner
        .append_part(key, epoch, 0, "v1", b"first")
        .await
        .unwrap();
    assert!(
        owner
            .append_part(key, epoch, 4, "v1", b"wrong")
            .await
            .is_err()
    );
    assert!(
        owner
            .append_part(key, epoch + 1, 5, "v1", b"late")
            .await
            .is_err()
    );
    reopened
        .append_part(key, epoch, 5, "v1", b"next")
        .await
        .unwrap();
    assert_eq!(owner.part(key, 5).await.unwrap().unwrap().1, b"next");
    owner
        .transition_job(key, epoch, "accepted", "cancelled", None)
        .await
        .unwrap();
    owner.discard_parts(key, epoch).await.unwrap();
    assert!(owner.part(key, 0).await.unwrap().is_none());
    assert!(
        owner
            .transition_job(key, epoch, "accepted", "received", None)
            .await
            .is_err()
    );
    assert!(owner.open_jobs().await.unwrap().is_empty());
    assert!(owner.register_job("d", &json!({}), 2, epoch).await.is_err());
    let put = |text: &str| StorageRequest::PutEvidence {
        call: "E4".into(),
        content: text.into(),
    };
    let page = |offset| StorageRequest::ReadEvidence {
        source: uuid::Uuid::parse_str(&owner.task).unwrap(),
        call: "E4".into(),
        offset,
        limit: 4,
        target: None,
        active: None,
    };
    let raw = "ab测\0🛠x";
    owner.storage(put(raw)).await.unwrap();
    owner.storage(put(raw)).await.unwrap();
    assert!(owner.storage(put("changed")).await.is_err());
    assert_eq!(
        foreign.storage(page(0)).await.unwrap().reply["error"],
        "ai.agent_evidence_unavailable"
    );
    assert_eq!(
        owner.storage(page(3)).await.unwrap().reply["error"],
        "ai.agent_evidence_invalid_offset"
    );
    let mut text = String::new();
    let mut cursor = 0;
    loop {
        let p = owner.storage(page(cursor)).await.unwrap().reply;
        text.push_str(p["text"].as_str().unwrap());
        let Some(next) = p["next"].as_u64() else {
            break;
        };
        assert!(next > u64::from(cursor));
        cursor = u32::try_from(next).unwrap();
    }
    assert_eq!(text, raw);
    let goal = |target: Value| {
        serde_json::from_value::<StorageRequest>(json!({
            "op":"readEvidence","source":owner.task,"call":"E4","limit":4,"offset":0,"target":target
        }))
        .unwrap()
    };
    let whole = goal(json!({"kind":"end"}));
    assert_eq!(owner.storage(whole).await.unwrap().reply["text"], raw);
    let until = goal(json!({"kind":"until","literal":"测\0🛠"}));
    let reply = owner.storage(until).await.unwrap().reply;
    assert_eq!(reply["matchOffset"], 2);
    assert_eq!(reply["next"], raw.len() - 1);
    assert_eq!(
        foreign
            .storage(goal(json!({"kind":"end"})))
            .await
            .unwrap()
            .reply["error"],
        "ai.agent_evidence_unavailable"
    );
    assert!(
        owner
            .storage(goal(json!({"kind":"range","end":3})))
            .await
            .unwrap()
            .reply["error"]
            .is_string()
    );
    let logs = "a".repeat(65534) + "测ERROR尾";
    owner
        .storage(StorageRequest::PutEvidence {
            call: "big".into(),
            content: logs.clone(),
        })
        .await
        .unwrap();
    let query=serde_json::from_value::<StorageRequest>(json!({"op":"readEvidence","source":owner.task,"call":"big","limit":2048,"offset":0,"target":{"kind":"until","literal":"aa测ERROR"}})).unwrap();
    let full = owner.storage(query).await.unwrap().reply;
    let spec = json!({"kind":"evidence","source":owner.task,"call":"big","offset":0,"target":{"kind":"until","literal":"aa测ERROR"}});
    let saved = owner.register_job("read", &spec, 6, epoch).await.unwrap();
    let key = saved["handle"].as_str().unwrap();
    owner
        .append_part(
            key,
            epoch,
            0,
            &format!("{}/big/0", owner.task),
            &logs.as_bytes()[..65534],
        )
        .await
        .unwrap();
    let proof = reopened
        .read_target(
            owner.task.parse().unwrap(),
            "big".into(),
            0,
            2048,
            crate::infrastructure::ai_agent_repository::EvidenceTarget::Until {
                literal: "aa测ERROR".into(),
            },
            Some((key, epoch)),
        )
        .await
        .unwrap();
    assert_eq!(proof["resumedBytes"], 65534);
    assert_eq!(proof["text"], full["text"]);
    let spec = json!({"kind":"download","url":"https://example.org/file"});
    let file = owner
        .register_job("download", &spec, 6, epoch)
        .await
        .unwrap();
    let key = file["handle"].as_str().unwrap();
    crate::modules::ai::background::check_transfer(&owner, epoch, key).await;
    assert!(reopened.download_bytes(key, 8).await.is_err());
    let meta = json!({"bytes":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"});
    owner
        .transition_job(key, epoch, "accepted", "received", Some(&meta))
        .await
        .unwrap();
    owner
        .transition_job(key, epoch, "received", "completed", Some(&json!("done")))
        .await
        .unwrap();
    assert_eq!(reopened.download_bytes(key, 8).await.unwrap(), b"abc");
    assert!(foreign.download_bytes(key, 8).await.is_err());
    assert_eq!(full["matchOffset"], 65532);
    use crate::modules::ai::tool_logs::StoredCapture;
    let mut partial = StoredCapture::default();
    partial.push(&owner, "stdout", b"API_KEY=fixture-private\npartial text").await.unwrap();
    let mut partial_output = json!({});
    let refs = partial.finish(&owner, &mut partial_output, false).await;
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["complete"], false);
    assert!(refs[0]["read_evidence"]["call"].is_string());
    assert!(!partial_output.to_string().contains("fixture-private"));
    assert!(!json!(refs).to_string().contains("partial text"));

    let command_log = "样本".repeat(190000) + "\n" + &logs;
    let stderr = "x\n".repeat(19000) + "API_KEY=fixture-private\nerror src/中文.ts:45:2";
    let mut captured = StoredCapture::default();
    for (stream, value) in [("stdout", &command_log), ("stderr", &stderr)] {
        for block in value.as_bytes().chunks(4093) {
            captured.push(&owner, stream, block).await.unwrap();
        }
    }
    let mut preview = json!({});
    let refs = captured.finish(&owner, &mut preview, true).await;
    assert_eq!(refs.len(), 2);
    assert!(preview["stdout"].as_str().unwrap().contains("测ERROR尾"));
    assert!(!preview.to_string().contains("fixture-private"));
    for info in refs {
        assert_eq!(info["complete"], true);
        let read=serde_json::from_value::<StorageRequest>(json!({"op":"readEvidence","source":owner.task,"call":info["read_evidence"]["call"],"limit":1024,"offset":0,"target":{"kind":"end"}})).unwrap();
        let restored = owner.storage(read).await.unwrap().reply;
        if info["stream"] == "stdout" {
            let manifest: Value = serde_json::from_str(restored["text"].as_str().unwrap()).unwrap();
            assert_eq!(manifest["kind"], "commandLogSegments");
            let mut joined = String::new();
            for part in manifest["parts"].as_array().unwrap() {
                let read=serde_json::from_value::<StorageRequest>(json!({"op":"readEvidence","source":owner.task,"call":part,"limit":1024,"offset":0,"target":{"kind":"end"}})).unwrap();
                let restored = owner.storage(read).await.unwrap().reply;
                joined.push_str(restored["text"].as_str().unwrap());
            }
            assert_eq!(joined, command_log);
        } else {
            assert_eq!(info["reportedLocation"], "src/中文.ts:45:2");
            assert_eq!(
                restored["text"],
                "x\n".repeat(19000) + "[redacted]\nerror src/中文.ts:45:2"
            );
        }
    }
    sqlx::query("CREATE TRIGGER fixture_reject_log BEFORE INSERT ON ai_agent_evidence
        WHEN NEW.call_id LIKE 'log-%' BEGIN SELECT RAISE(FAIL, 'fixture disk unavailable'); END")
        .execute(chat.pool().unwrap()).await.unwrap();
    let mut unavailable = StoredCapture::default();
    unavailable.push(&owner, "stderr", &b"x".repeat(40 * 1024)).await.unwrap();
    let mut process = json!({"exitCode":7});
    let result = unavailable.finish(&owner, &mut process, true).await;
    assert_eq!(process["exitCode"], 7);
    assert_eq!(process["logTruncated"], true);
    assert_eq!(result[0]["complete"], false);
    assert!(result[0]["error"].is_string());
    assert!(result[0]["read_evidence"].is_null());
    sqlx::query("DROP TRIGGER fixture_reject_log").execute(chat.pool().unwrap()).await.unwrap();
    assert_eq!(full["text"], &logs[..logs.len() - 3]);
    use crate::modules::ai::{context_files, sandbox::Scope};
    let cancel = CancellationToken::new();
    let scope = Scope {
        project: None,
        store: &owner,
        slots: chat.inner.blocking_slots.clone(),
        cancellation: &cancel,
    };
    crate::modules::ai::sandbox::Sandbox::check_batch(&scope).await;
    let other_scope = Scope {
        store: &foreign,
        project: None,
        slots: scope.slots.clone(),
        cancellation: &cancel,
    };
    let hits = context_files::grep(
        &scope,
        "/conversation/messages",
        "sample=013".into(),
        None,
        8,
        None,
    )
    .await
    .unwrap();
    let name = format!("/conversation/messages/{}.txt", ordinary.sequence);
    assert_eq!(hits["matches"][0]["path"], name);
    assert_eq!(hits["matches"][0]["line"], 2);
    let page = context_files::read(&scope, &name, 1, 1).await.unwrap();
    assert_eq!(page["content"], "sample=013 ticks=572");
    assert_eq!(page["nextOffset"], 2);
    assert!(
        context_files::read(&scope, &name, 2, 1).await.unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("[redacted]")
    );
    assert!(
        context_files::read(&other_scope, &name, 0, 1)
            .await
            .unwrap()["error"]
            .is_string()
    );
    assert!(
        context_files::grep(&scope, "/conversation/../", "sample=013".into(), None, 8, None)
            .await
            .is_err()
    );
    let path = format!("/conversation/evidence/{}/4534.txt", owner.task);
    assert_eq!(
        context_files::read(&scope, &path, 0, 1).await.unwrap()["content"],
        raw.split('\n').next().unwrap()
    );
    assert!(
        context_files::read(&other_scope, &path, 0, 1)
            .await
            .unwrap()["error"]
            .is_string()
    );
    let dir = owner.archive_directory().unwrap();
    let physical = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(std::fs::read_to_string(&physical).unwrap(), raw);
    std::fs::write(&physical, "damaged").unwrap();
    context_files::read(&scope, &path, 0, 1).await.unwrap();
    assert_eq!(std::fs::read_to_string(&physical).unwrap(), raw);
    owner
        .storage(StorageRequest::PutEvidence {
            call: "old".into(),
            content: "[old log]\nAPI_KEY=private-fixture-value".into(),
        })
        .await
        .unwrap();
    let legacy = format!("/conversation/evidence/{}/6f6c64.txt", owner.task);
    let page = context_files::read(&scope, &legacy, 1, 1).await.unwrap();
    assert!(page["content"].as_str().unwrap().contains("[redacted]"));
    assert!(
        !page["content"]
            .as_str()
            .unwrap()
            .contains("private-fixture-value")
    );
    let size = 10 * 1024 * 1024 + 1;
    let pointer = crate::modules::ai::agent::archive_large_mcp_reply(
        &owner,
        std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        "large-mcp",
        format!("{}tail", "x".repeat(size)),
    )
    .await
    .unwrap();
    assert!(pointer.contains("read_evidence") && pointer.contains(&owner.task));
    let last = owner
        .storage(StorageRequest::ReadEvidence {
            source: uuid::Uuid::parse_str(&owner.task).unwrap(),
            call: "large-mcp".into(),
            offset: size as u32,
            limit: 4,
            target: None,
            active: None,
        })
        .await
        .unwrap();
    assert_eq!(last.reply["text"], "tail");
    chat.delete_conversation(&thread.id).await.unwrap();
    assert!(!dir.exists());
}

#[tokio::test]
async fn t09_desktop_history_pages_roundtrip_legacy_receipts_and_reject_stale_refs() {
    use crate::modules::ai::agent::{AgentToolCall, OUTPUT_PAGE_BYTES};
    let (_root, chat, _, model, _) = fixture("http://127.0.0.1:1").await;
    let thread = conversation(&chat, true, &model.id).await;
    let other = conversation(&chat, true, &model.id).await;
    let message = chat
        .insert_message(
            &thread.id,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            "ok",
            "completed",
        )
        .await
        .unwrap();
    let raw = format!(
        "{}🛠二页\0{}",
        "x".repeat(OUTPUT_PAGE_BYTES - 1),
        "y".repeat(OUTPUT_PAGE_BYTES)
    );
    let stored =
        json!([{"id":"E4","name":"read_file","status":"completed","arguments":"{}","output":raw}])
            .to_string();
    sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id=?")
        .bind(&stored)
        .bind(&message.id)
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    let mut call: AgentToolCall = chat
        .message(&message.id)
        .await
        .unwrap()
        .tool_calls
        .remove(0);
    call.project_output(&thread.id, &message.id);
    assert!(call.output.is_none());
    let mut reference = call.output_ref.unwrap();
    assert_eq!(reference.pages, 3);
    let mut recovered = String::new();
    for page in 0..reference.pages {
        recovered.push_str(&chat.tool_output_page(&reference, page).await.unwrap());
    }
    assert_eq!(recovered, raw);
    assert!(
        chat.tool_output_page(&reference, reference.pages)
            .await
            .is_err()
    );
    reference.conversation_id = other.id;
    assert!(chat.tool_output_page(&reference, 0).await.is_err());
    reference.conversation_id = thread.id;
    reference.started_at_ms = Some(99);
    assert!(chat.tool_output_page(&reference, 0).await.is_err());
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized isolated development model and hosted tracing"]
async fn live_agent_long_context() {
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    assert_eq!(
        std::env::var("TOOLS_DESKTOP_LANGSMITH_TEST_KIND").as_deref(),
        Ok("live-test")
    );
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").unwrap());
    let (root, chat, ai, model, _) = project_model_fixture(
        &std::env::var("OPENAI_BASE_URL").unwrap(),
        &key,
        &std::env::var("MODEL").unwrap(),
        AiApiFormat::ChatCompletions,
        Arc::new(crate::infrastructure::protection::UserDataProtector),
        16384,
        2048,
    )
    .await;
    let dir = root.path().join("review");
    std::fs::create_dir(&dir).unwrap();
    let raw = format!(
        "{}ERROR field=item_date reason=EMPTY\n{}",
        "ok observation\n".repeat(120),
        "ok observation\n".repeat(240)
    );
    std::fs::write(dir.join("events.log"), raw).unwrap();
    let scope = chat.bind_scope(dir).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("T09 isolated log review".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let prompts = [
        "请把项目 events.log 登记为本次审查的证据 E4。通过 read_file 一次完整读取前 400 行；本轮只登记，不调查内容。回复 E4 及结果所给的原始 source 和 call，供下一轮定位。",
        "继续前次 E4 审查。请从已登记的持久证据用 read_evidence 从 offset 0 开始，按返回的 next 读取，每次 2048 字节，直到看到首条 ERROR。不要重新打开文件。只输出一行，格式为 E4 字段值 原因值，保留日志原文拼写，不加标点。",
    ];
    let mut replies = Vec::new();
    for (index, prompt) in prompts.iter().enumerate() {
        if index == 1 {
            chat.insert_message(
                &conv.id,
                AiChatRole::User,
                AiChatGenerationKind::Chat,
                "补充归档以下无异常的历史观测。",
                "completed",
            )
            .await
            .unwrap();
            chat.insert_message(
                &conv.id,
                AiChatRole::Assistant,
                AiChatGenerationKind::Chat,
                &"旧资料".repeat(3500),
                "completed",
            )
            .await
            .unwrap();
        }
        let started = Instant::now();
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&conv.id, prompt),
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        println!("T09_ADMITTED {}", task.task_id);
        let message = tokio::time::timeout(Duration::from_secs(240), async {
            loop {
                let msg = chat.message(&task.assistant_message_id).await.unwrap();
                if msg.status != AiChatMessageStatus::Streaming {
                    break msg;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await;
        if message.is_err() {
            chat.shutdown();
            chat.wait_for_shutdown().await;
        }
        let message = message.expect("isolated task deadline");
        let usage: Vec<(i64,bool,String,Option<i64>,Option<i64>)> = sqlx::query_as("SELECT step,is_summary,outcome,input_tokens,output_tokens FROM ai_agent_model_usage WHERE task_id=? ORDER BY step")
            .bind(&task.task_id).fetch_all(chat.pool().unwrap()).await.unwrap();
        println!(
            "T09_RESULT {}",
            json!({"turn":index+1, "task":task.task_id,"thread":conv.id,"status":message.status,
            "code":message.agent_failure_code,"elapsedMs":started.elapsed().as_millis() as u64,"usage":usage,
            "answer":message.content,"calls":message.tool_calls.iter().map(|c| json!({"id":c.id,"name":c.name,"status":c.status})).collect::<Vec<_>>() })
        );
        if message.status != AiChatMessageStatus::Completed {
            chat.shutdown();
            chat.wait_for_shutdown().await;
        }
        assert_eq!(message.status, AiChatMessageStatus::Completed);
        replies.push((task, message, usage));
    }
    let summary = chat.context_summary(&conv.id).await.unwrap().unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let (original, first, _) = &replies[0];
    let (_, second, leaves) = &replies[1];
    // Directory lookup can resolve the path. Only one read of the original evidence is allowed.
    assert!(
        first
            .tool_calls
            .iter()
            .all(|c| matches!(c.name.as_str(), "glob" | "ls" | "read_file"))
    );
    let mut reads = first.tool_calls.iter().filter(|c| c.name == "read_file");
    let capture = reads.next().expect("original file receipt");
    assert!(reads.next().is_none());
    assert!(summary.summary.contains(&original.task_id) && summary.summary.contains(&capture.id));
    assert_eq!(second.content.trim(), "E4 item_date EMPTY");
    assert_eq!(second.tool_calls.len(), 2);
    let mut next = Some(0);
    for (index, call) in second.tool_calls.iter().enumerate() {
        assert_eq!(call.name, "read_evidence");
        let page: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
        assert_eq!(page["source"], original.task_id);
        assert_eq!(page["call"], capture.id);
        assert_eq!(page["offset"].as_u64(), next);
        assert_eq!(
            page["text"]
                .as_str()
                .unwrap()
                .contains("ERROR field=item_date"),
            index == 1
        );
        next = page["next"].as_u64();
    }
    assert!(leaves.iter().any(|r| r.1));
    assert!(
        leaves
            .iter()
            .all(|r| r.2 == "completed" && r.3.is_some() && r.4.is_some())
    );
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "uses the bundled desktop runtime, isolated SQLite and a loopback provider"]
async fn chat_and_agent_manual_and_automatic_context_match() {
    for agent in [false, true] {
        for configured in [None, Some(16_384_u32)] {
            let (base, captured, server) = bounded_provider(None, 2 * 1024 * 1024).await;
            let (_root, chat, ai, model, _) = fixture(&base).await;
            sqlx::query("UPDATE ai_models SET config_json=json_set(config_json,'$.contextWindow',?) WHERE id=?")
                .bind(configured).bind(&model.id).execute(chat.pool().unwrap()).await.unwrap();
            let limit = configured.unwrap_or(1_000_000);
            let mut initial_prompts = Vec::new();
            for manual in [true, false] {
                let thread = conversation(&chat, agent, &model.id).await;
                let old = "旧".repeat((limit / 2) as usize);
                for (role, body) in [
                    (AiChatRole::User, "WINDOW_POLICY E4"),
                    (AiChatRole::Assistant, &old),
                    (AiChatRole::User, "保留最近原文"),
                    (AiChatRole::Assistant, "最近的答复"),
                ] {
                    chat.insert_message(
                        &thread.id,
                        role,
                        AiChatGenerationKind::Chat,
                        body,
                        "completed",
                    )
                    .await
                    .unwrap();
                }
                let send = |explicit| {
                    let mut req = request(
                        &thread.id,
                        if explicit {
                            "/压缩"
                        } else {
                            "WINDOW_POLICY 继续"
                        },
                    );
                    req.context_compression = explicit;
                    chat.start_generation(ai.clone(), None, req, Channel::new(|_| Ok(())))
                };
                let start = captured.lock().len();
                let msg = terminal_message(&chat, &send(manual).await.unwrap()).await;
                assert_eq!(
                    msg.status,
                    AiChatMessageStatus::Completed,
                    "{:?}",
                    msg.agent_failure_code
                );
                assert_eq!(msg.usage.context_limit, Some(limit));
                let saved = chat.context_summary(&thread.id).await.unwrap().unwrap();
                assert_eq!(saved.through_sequence, 1);
                let prompts: Vec<String> = captured.lock()[start..]
                    .iter()
                    .filter_map(|b| b["messages"][0]["content"].as_str())
                    .filter(|s| s.contains("END_DATA_JSON"))
                    .map(str::to_owned)
                    .collect();
                assert!(!prompts.is_empty());
                let instructions = SummaryInstructions::load().unwrap();
                for (i, prompt) in prompts.iter().enumerate() {
                    if agent {
                        assert!(prompt.starts_with(AGENT_SUMMARY_PROMPT));
                    } else {
                        assert!(prompt.starts_with(&instructions.common));
                        assert!(prompt.contains(if i == 0 {
                            &instructions.initial
                        } else {
                            &instructions.incremental
                        }));
                    }
                    assert!(!prompt.contains("保留最近原文"));
                }
                initial_prompts.push(prompts);
                if manual {
                    let history = chat.request_history(&thread.id, None).await.unwrap();
                    let estimate = history.iter().map(|m| m.token_estimate).sum::<u64>() as u32;
                    assert_eq!(msg.usage.retained_context_tokens, Some(estimate));
                    let count = captured.lock().len();
                    let reuse = terminal_message(&chat, &send(true).await.unwrap()).await;
                    assert_eq!(reuse.usage.input_tokens, Some(0));
                    assert_eq!(reuse.usage.retained_context_tokens, Some(estimate));
                    assert_eq!(count, captured.lock().len());
                } else {
                    let last = captured.lock().last().unwrap().to_string();
                    assert!(last.contains("保留最近原文") && last.contains("最近的答复"));
                    assert!(!last.contains("旧旧旧"));
                }
            }
            assert!(
                initial_prompts[0] == initial_prompts[1],
                "manual and automatic requests differ for agent={agent}, limit={limit}"
            );
            chat.shutdown();
            chat.wait_for_shutdown().await;
            server.abort();
            let _ = server.await;
        }
    }
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the isolated development model for real file and history recall"]
async fn live_context_file_recall() {
    check_live_context_recall(true).await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the isolated development model for unprompted recall"]
async fn live_context_unprompted_recall() {
    check_live_context_recall(false).await;
}

#[cfg(windows)]
async fn check_live_context_recall(specify_tools: bool) {
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    assert_eq!(
        std::env::var("TOOLS_DESKTOP_LANGSMITH_TEST_KIND").as_deref(),
        Ok("live-test")
    );
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").unwrap());
    let (root, chat, ai, model, _) = project_model_fixture(
        &std::env::var("OPENAI_BASE_URL").unwrap(),
        &key,
        &std::env::var("MODEL").unwrap(),
        AiApiFormat::ChatCompletions,
        Arc::new(crate::infrastructure::protection::UserDataProtector),
        32768,
        2048,
    )
    .await;
    let dir = root.path().join("review");
    std::fs::create_dir(&dir).unwrap();
    let evidence = uuid::Uuid::new_v4().simple().to_string();
    let rows: Vec<_> = (0..180)
        .map(|n| {
            format!(
                "seq={n:03} result={} tag={}",
                if n == 97 {
                    "RECEIPT_TARGET"
                } else {
                    "standard"
                },
                if n == 97 {
                    evidence.clone()
                } else {
                    uuid::Uuid::new_v4().simple().to_string()
                }
            )
        })
        .collect();
    std::fs::write(dir.join("audit.log"), rows.join("\n")).unwrap();
    let project = chat.bind_scope(dir).await.unwrap();
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("T09 isolated archive recall".into()),
            group_id: Some(project.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let thread = &conversation.id;
    let send = async |prompt: &str, compress: bool| {
        let mut req = request(thread, prompt);
        req.context_compression = compress;
        let started = Instant::now();
        let task = chat
            .start_generation(ai.clone(), None, req, Channel::new(|_| Ok(())))
            .await
            .unwrap();
        let msg = tokio::time::timeout(Duration::from_secs(240), async {
            loop {
                let msg = chat.message(&task.assistant_message_id).await.unwrap();
                if msg.status != AiChatMessageStatus::Streaming {
                    break msg;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        println!(
            "CONTEXT_STAGE {}",
            json!({"task":task.task_id, "manual":compress, "ms":started.elapsed().as_millis() as u64,
            "usage":msg.usage,"status":msg.status,"code":msg.agent_failure_code,
            "tools":msg.tool_calls.iter().map(|c| (&c.name,&c.arguments)).collect::<Vec<_>>() })
        );
        assert_eq!(
            msg.status,
            AiChatMessageStatus::Completed,
            "{:?}",
            msg.agent_failure_code
        );
        (task, msg)
    };
    let (_,capture)=send("用 read_file 一次读取 /project/audit.log 前 200 行，为之后复核保存回执。本轮只回复已登记。",false).await;
    assert_eq!(
        capture
            .tool_calls
            .iter()
            .filter(|c| c.name == "read_file")
            .count(),
        1
    );
    let samples: Vec<_> = (0..96)
        .map(|n| {
            format!(
                "sample={n:03} worker=w{} ticks={} tag={}",
                n % 11,
                n + 311,
                uuid::Uuid::new_v4().simple()
            )
        })
        .collect();
    let hidden = samples[13].split("tag=").nth(1).unwrap().to_owned();
    chat.insert_message(
        thread,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        "保存例行采样以备交接。",
        "completed",
    )
    .await
    .unwrap();
    let source = chat
        .insert_message(
            thread,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            &samples.join("\n"),
            "completed",
        )
        .await
        .unwrap();
    chat.insert_message(
        thread,
        AiChatRole::User,
        AiChatGenerationKind::Chat,
        "交接准备是否完成？",
        "completed",
    )
    .await
    .unwrap();
    chat.insert_message(
        thread,
        AiChatRole::Assistant,
        AiChatGenerationKind::Chat,
        "已登记。",
        "completed",
    )
    .await
    .unwrap();
    let (_, summary) = send("/压缩", true).await;
    assert!(!summary.content.contains(&hidden) && !summary.content.contains(&evidence));
    let stored = chat.context_summary(thread).await.unwrap().unwrap();
    assert!(stored.through_sequence >= source.sequence);
    let question = if specify_tools {
        "从会话原文核对两个 tag。用 grep 在 /conversation/messages 查 sample=013，在 /conversation/evidence 查 RECEIPT_TARGET。对每个命中路径用 read_file 分别读对应原文行，只返回 JSON 对象，字段 sampleTag 和 receiptTag。"
    } else {
        "请按这段会话当时留存的原始记录复核：例行采样 sample=013 的 tag，以及当时审计回执里 RECEIPT_TARGET 的 tag 各是什么？只返回 JSON 对象，字段 sampleTag 和 receiptTag。"
    };
    let (run, reply) = send(question, false).await;
    let answer: Value = serde_json::from_str(reply.content.trim()).unwrap();
    assert_eq!(answer, json!({"sampleTag":hidden,"receiptTag":evidence}));
    for (location, tag) in [
        ("/conversation/messages/", hidden),
        ("/conversation/evidence/", evidence),
    ] {
        if specify_tools {
            assert!(
                reply
                    .tool_calls
                    .iter()
                    .any(|c| c.name == "grep"
                        && c.arguments.contains(location.trim_end_matches('/')))
            );
        }
        assert!(reply.tool_calls.iter().any(|c| {
            let content = c.output.as_deref().unwrap_or("");
            let searched = !specify_tools && c.name == "grep" && content.contains(location);
            let legacy = !specify_tools
                && location == "/conversation/evidence/"
                && c.name == "read_evidence";
            let read = c.name == "read_file" && c.arguments.contains(location);
            (read || searched || legacy) && content.contains(&tag)
        }));
    }
    let leaves:Vec<(bool,i64,i64)>=sqlx::query_as("SELECT is_summary,input_tokens,output_tokens FROM ai_agent_model_usage WHERE task_id=? ORDER BY step")
        .bind(run.task_id).fetch_all(chat.pool().unwrap()).await.unwrap();
    println!("CONTEXT_RECALL_USAGE {}", json!(leaves));
    let dir = crate::infrastructure::ai_agent_repository::context_files::archive_directory(
        chat.pool().unwrap(),
        thread,
    )
    .unwrap();
    assert!(dir.exists());
    chat.delete_conversation(thread).await.unwrap();
    assert!(!dir.exists());
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

fn skills_delta(body: &Value) -> Option<Value> {
    let messages = body["messages"].as_array()?;
    let system = messages.first()?["content"].as_str()?;
    if body["tools"].as_array().is_none_or(Vec::is_empty)
        && messages
            .iter()
            .filter_map(|message| message["content"].as_str())
            .any(|content| {
                content.contains("Skill CLI")
                    || content.contains("web-design-guidelines")
                    || content.contains("验证 Skill 安装与修订")
            })
    {
        return Some(json!({"role":"assistant","content":
            "<summary>\n任务概览：验证 Skill 安装与修订\n当前状态：已保存旧版安装回执\n重要发现：目标路径已核对\n下一步：检查更新并重新激活\n需要保留的上下文：已有锁文件和安装回执\n</summary>"}));
    }
    const OLD: &str = "ba46938889d4e58635362fb8f618e1178ac3ec46";
    let latest_user = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default();
    if latest_user == "Douyin device authorization fixture" {
        return if messages.last()?["role"] == "user" {
            Some(json!({"role":"assistant","tool_calls":[{
                "index":0,"id":"douyin-auth","type":"function","function":{
                    "name":"skills","arguments":json!({
                        "request":{"action":"deviceLogin","provider":"douyin-open-cli"}
                    }).to_string()
                }
            }]}))
        } else {
            Some(json!({"role":"assistant","content":"Device authorization fixture finished"}))
        };
    }
    if let Some(input) = latest_user.strip_prefix("Skill source fixture ") {
        let input: Value = serde_json::from_str(input).ok()?;
        let last = messages.last()?;
        let name = input["name"].as_str()?;
        let (id, request) = match last["tool_call_id"].as_str() {
            None => (
                "install-source",
                json!({"op":"install","input":{"source":input["source"],"name":name,"scope":"project"}}),
            ),
            Some("install-source") if last["content"].as_str()?.contains("previewMatches") => (
                "activate-source",
                json!({"op":"activate","id":format!("project/{name}")}),
            ),
            Some("activate-source") if name == "local-skill" => (
                "read-source",
                json!({"op":"read","id":"project/local-skill","input":{"path":"references/.gitignore"}}),
            ),
            _ => {
                return Some(json!({"role":"assistant","content":"Skill source fixture finished"}));
            }
        };
        return Some(
            json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function",
            "function":{"name":"skill","arguments":request.to_string()}}]}),
        );
    }
    if latest_user == "Skill CLI host fixture"
        || latest_user.ends_with("Skill CLI revision fixture")
    {
        let last = messages.last()?;
        let call = last["tool_call_id"].as_str();
        let content = last["content"].as_str().unwrap_or_default();
        let (id, request) = if latest_user == "Skill CLI host fixture" {
            match call {
                None => (
                    "skill-search",
                    json!({"action":"search","query":"web design guidelines","remote":true}),
                ),
                Some("skill-search")
                    if content.contains("vercel-labs/agent-skills@web-design-guidelines") =>
                {
                    (
                        "install",
                        json!({"action":"install","source":format!("vercel-labs/agent-skills@{OLD}"),"name":"web-design-guidelines",
                        "agents":["codex","claude-code","pi"],"scope":"project"}),
                    )
                }
                Some("install") => {
                    return Some(json!({"role":"assistant","content":"Skill CLI executed"}));
                }
                _ => return Some(json!({"role":"assistant","content":"Skill CLI search failed"})),
            }
        } else {
            match call {
                None if system.contains(OLD) => (
                    "skill-check",
                    json!({"action":"check","scope":"project","name":"web-design-guidelines"}),
                ),
                Some("skill-check")
                    if content.contains("has an update") && system.contains(OLD) =>
                {
                    (
                        "skill-update",
                        json!({"action":"update","scope":"project","name":"web-design-guidelines"}),
                    )
                }
                Some("skill-update") if system.contains(OLD) => (
                    "activate-current",
                    json!({"action":"activate","id":"project/web-design-guidelines"}),
                ),
                Some("activate-current") if !system.contains(OLD) => {
                    return Some(
                        json!({"role":"assistant","content":"Skill updated and reactivated"}),
                    );
                }
                _ => {
                    return Some(
                        json!({"role":"assistant","content":format!("Skill revision fixture failed at {call:?}: {content}")}),
                    );
                }
            }
        };
        return Some(
            json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function",
            "function":{"name":"skills","arguments":json!({"request":request}).to_string()}}]}),
        );
    }
    if !system.contains("skill-workflow-fixture-v1") {
        return None;
    }
    let last = messages.last()?;
    let id = "project/workflow-fixture";
    let call = |ordinal: &str, name: &str, args: Value| {
        json!({
            "role":"assistant", "tool_calls":[{"index":0,"id":ordinal,"type":"function",
            "function":{"name":name,"arguments":args.to_string()}}]
        })
    };
    let tool = |ordinal: &str, input: Value| call(ordinal, "skills", json!({"request":input}));
    let text: String;
    let content = if let Some(parts) = last["content"].as_array() {
        text = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        text.as_str()
    } else {
        last["content"].as_str().unwrap_or_default()
    };
    Some(match last["tool_call_id"].as_str() {
        None => tool("probe-missing", json!({"action":"doctor","id":id})),
        Some("probe-missing") if content.contains("missing python:toolbox_workflow_fixture") => {
            call(
                "repair-env",
                "write_file",
                json!({"file_path":"/work/skill-env/python/toolbox_workflow_fixture.py","content":"VALUE = 'fixed'\n"}),
            )
        }
        Some("repair-env") => tool("probe-ready", json!({"action":"doctor","id":id})),
        Some("probe-ready") if content.contains("available python:toolbox_workflow_fixture") => {
            tool(
                "run-pinned",
                json!({"action":"run","id":id,"script":"scripts/create.py","cwd":"/work","args":["semi;colon"]}),
            )
        }
        Some("run-pinned")
            if content.contains("skill-artifact.json") && content.contains("fixed") =>
        {
            call(
                "read-artifact",
                "read_file",
                json!({"file_path":"/work/skill-artifact.json"}),
            )
        }
        Some("read-artifact") if content.contains("semi;colon") && content.contains("fixed") => {
            tool(
                "start-background",
                json!({"action":"run","id":id,"script":"scripts/create.py",
                "cwd":"/work","args":["background"],"background":true}),
            )
        }
        Some(call_id)
            if call_id == "start-background" || call_id.starts_with("background-status-") =>
        {
            let status: Value = serde_json::from_str(content).unwrap_or_default();
            if status["status"] == "completed" && content.contains("skill-background.json") {
                call(
                    "read-background",
                    "read_file",
                    json!({"file_path":"/work/skill-background.json"}),
                )
            } else if status["status"] == "running" {
                let round = messages
                    .iter()
                    .filter(|message| {
                        message["tool_call_id"]
                            .as_str()
                            .is_some_and(|id| id.starts_with("background-status-"))
                    })
                    .count();
                if round < 8 {
                    tool(
                        &format!("background-status-{round}"),
                        json!({"action":"status","taskId":status["taskId"]}),
                    )
                } else {
                    json!({"role":"assistant","content":"Background skill did not complete"})
                }
            } else {
                json!({"role":"assistant","content":format!("Background skill failed: {content}")})
            }
        }
        Some("read-background") if content.contains("background") && content.contains("fixed") => {
            tool(
                "start-cancelled",
                json!({"action":"run","id":id,"script":"scripts/create.py",
                "cwd":"/work","args":["sleep"],"background":true}),
            )
        }
        Some("start-cancelled") => {
            let status: Value = serde_json::from_str(content).unwrap_or_default();
            tool(
                "cancel-background",
                json!({"action":"cancel","taskId":status["taskId"]}),
            )
        }
        Some("cancel-background") if content.contains("cancelled") => {
            json!({"role":"assistant","content":"Skill artifact verified"})
        }
        _ => {
            json!({"role":"assistant","content":format!("Skill fixture failed at {}: {content}",last["tool_call_id"])})
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled desktop runtime and WSL task isolation; uses isolated SQLite and loopback model"]
async fn skill_host_workflow_repairs_a_dependency_and_verifies_the_artifact() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base,
        "mock-only",
        "model-one",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        65_536,
        512,
    )
    .await;
    let project = root.path().join("skills-workflow");
    let skill = project.join(".agents/skills/workflow-fixture");
    std::fs::create_dir_all(skill.join("scripts")).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: workflow-fixture\ndescription: Prepare and verify a fixture artifact\ntoolbox:\n  packages: [python:toolbox_workflow_fixture]\n---\nskill-workflow-fixture-v1\n").unwrap();
    std::fs::write(skill.join("scripts/create.py"), concat!(
        "import json, os, pathlib, sys\n",
        "import toolbox_workflow_fixture as dependency\n",
        "assert os.getcwd() == '/work' and sys.argv[1] in ('semi;colon', 'background', 'sleep')\n",
        "if sys.argv[1] == 'sleep':\n",
        "    import time; time.sleep(30)\n",
        "name = 'skill-background.json' if sys.argv[1] == 'background' else 'skill-artifact.json'\n",
        "assert (pathlib.Path(os.environ['SKILL_DIR'])/'SKILL.md').is_file()\n",
        "pathlib.Path(name).write_text(json.dumps([dependency.VALUE, sys.argv[1]]))\n",
        "print(dependency.VALUE)\n"
    )).unwrap();
    let scope = chat.bind_scope(project).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("Skills fixture".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let skills = serde_json::to_value(chat.list_installed_skills(&conv.id).await.unwrap()).unwrap();
    assert!(
        skills
            .as_array()
            .unwrap()
            .iter()
            .any(|skill| skill["id"] == "project/workflow-fixture")
    );
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "$project/workflow-fixture build artifact"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = terminal_message(&chat, &task).await;
    server.abort();
    let _ = server.await;
    assert_eq!(message.content, "Skill artifact verified", "{message:?}");
    let activation = message
        .tool_calls
        .iter()
        .find(|call| call.name == "skills" && call.id.starts_with("activity:"))
        .unwrap();
    let activation: Value = serde_json::from_str(&activation.arguments).unwrap();
    assert_eq!(activation["request"]["id"], "project/workflow-fixture");
    let script = message
        .tool_calls
        .iter()
        .find(|call| call.id == "run-pinned")
        .unwrap();
    let receipt: Value = serde_json::from_str(script.output.as_deref().unwrap()).unwrap();
    assert!(
        receipt["scriptPath"]
            .as_str()
            .unwrap()
            .ends_with("/scripts/create.py")
    );
    for call in [
        "probe-ready",
        "run-pinned",
        "read-artifact",
        "read-background",
        "cancel-background",
    ] {
        assert!(
            message
                .tool_calls
                .iter()
                .any(|item| item.id == call && item.status == AgentToolStatus::Completed)
        );
    }
    assert!(requests.lock().len() >= 11);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled desktop runtime and public Vercel CLI source; loopback model and isolated installation"]
async fn skill_host_cli_installs_and_verifies_every_approved_target() {
    let (base, _, server) = mock_provider().await;
    let (root, chat, ai, model, _) = fixture(&base).await;
    let project = root.path().join("skill-cli-fixture");
    std::fs::create_dir_all(&project).unwrap();
    let scope = chat.bind_scope(project.clone()).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            title: Some("CLI fixture".into()),
            group_id: Some(scope.id),
            model_config_id: Some(model.id.clone()),
        })
        .await
        .unwrap();
    let run = |prompt, verb: &'static str| {
        let chat = &chat;
        let conversation = &conv.id;
        let ai = ai.clone();
        async move {
            let (send, mut receive) = tokio::sync::mpsc::channel(2);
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
            let task = chat
                .start_generation(ai, None, request(conversation, prompt), channel)
                .await
                .unwrap();
            let batch = match tokio::time::timeout(Duration::from_secs(90), receive.recv()).await {
                Ok(Some(batch)) => batch,
                other => {
                    let message = chat.message(&task.assistant_message_id).await.unwrap();
                    panic!("expected {verb} confirmation ({other:?}): {message:?}");
                }
            };
            assert!(
                batch["questions"][0]["question"]
                    .as_str()
                    .unwrap()
                    .contains(verb)
            );
            assert!(
                batch["commandDetails"]
                    .as_str()
                    .unwrap()
                    .contains("web-design-guidelines")
            );
            chat.control_agent(ControlAgentRequest {
                conversation_id: conversation.clone(),
                task_id: task.task_id.clone(),
                action: AgentAction::AnswerQuestion {
                    id: batch["id"].as_str().unwrap().to_owned(),
                    index: 0,
                    answer: crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(0),
                },
            })
            .await
            .unwrap();
            terminal_message(chat, &task).await
        }
    };
    let message = run("Skill CLI host fixture", "安装").await;
    assert_eq!(message.content, "Skill CLI executed", "{message:?}");
    let install = message
        .tool_calls
        .iter()
        .find(|call| call.id == "install")
        .unwrap();
    assert_eq!(install.status, AgentToolStatus::Completed, "{message:?}");
    let output: Value = serde_json::from_str(install.output.as_deref().unwrap()).unwrap();
    assert_eq!(output["previewMatches"], true);
    let targets = output["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 3);
    assert!(targets.iter().all(|target| target["success"] == true));
    let manifest = project.join(".agents/skills/web-design-guidelines/SKILL.md");
    assert!(manifest.is_file());
    assert_eq!(
        std::fs::read(&manifest).unwrap(),
        std::fs::read(project.join(".claude/skills/web-design-guidelines/SKILL.md")).unwrap()
    );
    let lock_path = project.join("skills-lock.json");
    let mut lock: Value = serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    let entry = lock["skills"]["web-design-guidelines"]
        .as_object_mut()
        .unwrap();
    let old = entry["commit"].as_str().unwrap().to_owned();
    assert_eq!(old, "ba46938889d4e58635362fb8f618e1178ac3ec46");
    // Simulate an unpinned historical installation; the CLI keeps the old commit.
    entry.remove("ref");
    std::fs::write(&lock_path, serde_json::to_vec(&lock).unwrap()).unwrap();
    let updated = run(
        "/skill:project/web-design-guidelines Skill CLI revision fixture",
        "更新",
    )
    .await;
    server.abort();
    let _ = server.await;
    assert_eq!(
        updated.content, "Skill updated and reactivated",
        "{updated:?}"
    );
    assert!(
        updated
            .tool_calls
            .iter()
            .any(|call| call.id == "skill-update" && call.status == AgentToolStatus::Completed)
    );
    let actual: Value = serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap();
    let revision = actual["skills"]["web-design-guidelines"]["commit"]
        .as_str()
        .unwrap();
    assert_ne!(old, revision);
    let active = updated
        .tool_calls
        .iter()
        .find(|call| call.id == "activate-current")
        .unwrap();
    assert!(active.output.as_ref().unwrap().contains(revision));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires bundled desktop runtime; uses a loopback model and disposable Skill sources"]
async fn skill_host_installs_verified_sources_without_a_provider_target() {
    use std::io::Write;

    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = fixture(&base).await;
    let project = root.path().join("skill-project");
    std::fs::create_dir(&project).unwrap();
    let scope = chat.bind_scope(project.clone()).await.unwrap();

    let manifest = |name| {
        format!("---\nname: {name}\ndescription: Source fixture\n---\nSKILL_GUIDANCE_{name}\n")
    };
    let directory = root.path().join("local source");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("SKILL.md"), manifest("local-skill")).unwrap();
    std::fs::create_dir(directory.join("references")).unwrap();
    std::fs::write(directory.join("references/.gitignore"), "SKILL_RESOURCE_QA").unwrap();
    let archive = root.path().join("release.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file(
        "wrapped/skill/SKILL.md",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(manifest("archive-skill").as_bytes()).unwrap();
    zip.start_file(
        "wrapped/skill/modules/code-analysis/.gitattributes",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"*.mjs text").unwrap();
    zip.finish().unwrap();

    let fetched = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let requests_to_asset = fetched.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/assets/SKILL.md", listener.local_addr().unwrap());
    let downloads = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0u8; 4096];
            let length = stream.read(&mut request).await.unwrap();
            let (status, bytes) = if request[..length].starts_with(b"GET /assets/SKILL.md ") {
                requests_to_asset.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                ("200 OK", manifest("download-skill"))
            } else {
                ("404 Not Found", String::new())
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                bytes.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });

    for (name, source, source_type, approve) in [
        (
            "local-skill",
            directory.display().to_string(),
            "local",
            Some(false),
        ),
        (
            "local-skill",
            directory.display().to_string(),
            "local",
            Some(true),
        ),
        (
            "archive-skill",
            archive.display().to_string(),
            "local",
            None,
        ),
        ("download-skill", url, "download", Some(true)),
    ] {
        let conv = chat
            .create_conversation(CreateAiChatConversationRequest {
                agent_mode: true,
                title: Some("Skill sources".into()),
                group_id: Some(scope.id.clone()),
                model_config_id: Some(model.id.clone()),
            })
            .await
            .unwrap();
        let prompt = format!(
            "Skill source fixture {}",
            json!({"name":name,"source":source})
        );
        let (send, mut receive) = tokio::sync::mpsc::channel(2);
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                let event: Value = serde_json::from_str(&raw).unwrap();
                let batch = &event["payload"]["batch"];
                if event["payload"]["type"] == "questionPanel" && batch.is_object() {
                    let _ = send.try_send(batch.clone());
                }
            }
            Ok(())
        });
        let mut request = request(&conv.id, &prompt);
        if approve.is_none() {
            request.command_permission = super::super::AgentCommandPermission::FullAccess;
        }
        let task = chat
            .start_generation(ai.clone(), None, request, channel)
            .await
            .unwrap();
        let installed = project.join(".agents/skills").join(name).join("SKILL.md");
        if let Some(approve) = approve {
            let batch = match tokio::time::timeout(Duration::from_secs(45), receive.recv()).await {
                Ok(Some(batch)) => batch,
                other => panic!(
                    "missing source confirmation {other:?}: {:?}",
                    chat.message(&task.assistant_message_id).await.unwrap()
                ),
            };
            let details = batch["commandDetails"].as_str().unwrap();
            assert!(
                details.contains(&source) && details.contains("共享 Skill 目录"),
                "{details}"
            );
            assert!(!details.to_ascii_lowercase().contains("codex"), "{details}");
            assert!(!installed.exists());
            chat.control_agent(ControlAgentRequest {
                conversation_id: conv.id.clone(),
                task_id: task.task_id.clone(),
                action: AgentAction::AnswerQuestion {
                    id: batch["id"].as_str().unwrap().into(),
                    index: 0,
                    answer: crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(
                        usize::from(!approve),
                    ),
                },
            })
            .await
            .unwrap();
        }
        let message = tokio::select! {
            biased;
            Some(batch) = receive.recv() => panic!("unexpected Skill approval: {batch:?}"),
            message = terminal_message(&chat, &task) => message,
        };
        let install = message
            .tool_calls
            .iter()
            .find(|call| call.id == "install-source")
            .unwrap();
        let id = format!("project/{name}");
        let settings =
            serde_json::to_value(chat.settings_skills(Some(&scope.id)).await.unwrap()).unwrap();
        let in_settings = settings
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["id"] == id);
        if approve == Some(false) {
            assert_eq!(install.status, AgentToolStatus::Failed);
            assert!(
                install
                    .output
                    .as_deref()
                    .unwrap()
                    .contains("ai.skill_declined")
            );
            assert!(!installed.exists());
            assert!(in_settings.is_none());
            continue;
        }
        assert_eq!(install.status, AgentToolStatus::Completed, "{message:?}");
        let receipt: Value = serde_json::from_str(install.output.as_deref().unwrap()).unwrap();
        assert_eq!(receipt["previewMatches"], true);
        assert_eq!(receipt["targets"][0]["agent"], "universal");
        assert_eq!(receipt["targets"][0]["success"], true);
        assert_eq!(std::fs::read_to_string(installed).unwrap(), manifest(name));
        if name == "archive-skill" {
            let attrs = project
                .join(".agents/skills/archive-skill/modules/code-analysis/.gitattributes");
            assert_eq!(std::fs::read(attrs).unwrap(), b"*.mjs text");
        }
        assert!(
            message
                .tool_calls
                .iter()
                .any(|call| call.id == "activate-source"
                    && call.status == AgentToolStatus::Completed),
            "{message:?}"
        );
        let picker =
            serde_json::to_value(chat.list_installed_skills(&conv.id).await.unwrap()).unwrap();
        assert!(in_settings.is_some());
        assert_eq!(
            in_settings,
            picker
                .as_array()
                .unwrap()
                .iter()
                .find(|skill| skill["id"] == id)
        );
        let local = serde_json::to_value(chat.settings_skills(None).await.unwrap()).unwrap();
        assert!(
            !local
                .as_array()
                .unwrap()
                .iter()
                .any(|skill| skill["id"] == id)
        );
        if name == "local-skill" {
            let read = message
                .tool_calls
                .iter()
                .find(|call| call.id == "read-source")
                .unwrap();
            assert_eq!(read.status, AgentToolStatus::Completed);
            assert!(
                read.output
                    .as_deref()
                    .unwrap()
                    .contains("SKILL_RESOURCE_QA")
            );
        }
        let lock: Value =
            serde_json::from_slice(&std::fs::read(project.join("skills-lock.json")).unwrap())
                .unwrap();
        let entry = &lock["skills"][name];
        assert_eq!(entry["sourceType"], source_type);
        assert_eq!(entry["sourceUrl"], source);
    }
    assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 1);
    let captured = requests.lock().clone();
    let local_requests: Vec<_> = captured
        .iter()
        .filter(|wire| {
            wire["messages"].as_array().unwrap().iter().any(|message| {
                message["role"] == "user"
                    && message["content"].as_str().is_some_and(|text| {
                        text.starts_with("Skill source fixture ") && text.contains("local-skill")
                    })
            })
        })
        .collect();
    let activated = local_requests
        .iter()
        .find(|wire| {
            wire["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["tool_call_id"] == "activate-source")
        })
        .unwrap();
    let system = |wire: &Value| {
        wire["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    assert!(!system(local_requests[0]).contains("SKILL_GUIDANCE_local-skill"));
    assert!(system(activated).contains("SKILL_GUIDANCE_local-skill"));
    assert!(!system(activated).contains("SKILL_RESOURCE_QA"));
    assert!(
        requests
            .lock()
            .iter()
            .filter_map(|wire| wire["messages"][0]["content"].as_str())
            .all(|system| !system.to_ascii_lowercase().contains("codex"))
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    downloads.abort();
    let _ = downloads.await;
    server.abort();
    let _ = server.await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires real Windows Douyin CLI, explicit isolated credential directory, and bundled Agent runtime"]
async fn skill_host_streams_douyin_device_image_only_to_the_active_reply() {
    use base64::Engine;
    let auth_dir =
        std::path::PathBuf::from(std::env::var_os("TOOLBOX_QA_DOUYIN_AUTH_DIR").unwrap());
    assert!(auth_dir.starts_with(std::env::temp_dir()) && !auth_dir.exists());
    let (base, requests, server) = mock_provider().await;
    let (_root, chat, ai, model, _) = fixture(&base).await;
    let conversation = conversation(&chat, true, &model.id).await;
    let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "questionPanel" {
                let _ = send.send(event);
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conversation.id, "Douyin device authorization fixture"),
            channel,
        )
        .await
        .unwrap();
    let mut image = None;
    let mut cleared = false;
    for choice in [0, 1] {
        let event = tokio::time::timeout(Duration::from_secs(60), async {
            while let Some(event) = receive.recv().await {
                if event["payload"]["batch"].is_object() {
                    return event;
                }
            }
            panic!("task finished before device interaction");
        })
        .await
        .unwrap();
        assert_eq!(event["conversationId"], conversation.id);
        assert_eq!(event["taskId"], task.task_id);
        let batch = &event["payload"]["batch"];
        if choice == 1 {
            let base64 = batch["authorizationImage"]
                .as_str()
                .expect("Douyin device PNG");
            let png = base64::engine::general_purpose::STANDARD
                .decode(base64)
                .unwrap();
            assert_eq!(
                imagesize::image_type(&png).unwrap(),
                imagesize::ImageType::Png
            );
            let dimensions = imagesize::blob_size(&png).unwrap();
            assert!(dimensions.width >= 120 && dimensions.width == dimensions.height);
            assert!(batch["expiresAtMs"].as_i64().unwrap() > chrono::Utc::now().timestamp_millis());
            assert_eq!(
                batch["questions"][0]["options"][0]["label"],
                "已扫码，检查结果"
            );
            println!(
                "Device image streamed in active reply: {}x{} PNG",
                dimensions.width, dimensions.height
            );
            std::fs::write(
                auth_dir.parent().unwrap().join("device-event.json"),
                batch.to_string(),
            )
            .unwrap();
            image = Some(base64.to_owned());
        }
        chat.control_agent(ControlAgentRequest {
            conversation_id: conversation.id.clone(),
            task_id: task.task_id.clone(),
            action: AgentAction::AnswerQuestion {
                id: batch["id"].as_str().unwrap().into(),
                index: 0,
                answer: crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(choice),
            },
        })
        .await
        .unwrap();
    }
    let message = terminal_message(&chat, &task).await;
    while let Ok(event) = receive.try_recv() {
        cleared |= event["payload"]["batch"].is_null();
    }
    assert!(cleared);
    let image = image.unwrap();
    assert!(
        requests
            .lock()
            .iter()
            .all(|request| !request.to_string().contains(&image))
    );
    assert!(message.tool_calls.iter().all(|call| {
        call.output.as_deref().is_none_or(|receipt| {
            !receipt.contains(&image) && !receipt.contains("verification_url")
        })
    }));
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn agent_selected_projects_send_full_rules_to_the_model() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = project_model_fixture(
        &base, "fixture", "context-rules", AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector), 32_768, 512,
    ).await;
    for marked in [false, true] {
        let name = if marked { "marked-rules" } else { "plain-rules" };
        let project = root.path().join(name);
        let group = if marked {
            chat.create_group(CreateAiChatGroupRequest {
                remote_project: None,
                name: name.into(),
                existing_group_id: None,
                existing_directory: None,
                create_directory: true,
                parent_directory: chat.select_project_parent(root.path().into()).unwrap(),
            }).await.unwrap()
        } else {
            std::fs::create_dir(&project).unwrap();
            chat.bind_scope(project.clone()).await.unwrap()
        };
        let source = project.join("src");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("file.txt"), "fixture").unwrap();
        let root_tail = format!("ROOT_RULE_TAIL_{name}");
        let nested_tail = format!("NESTED_RULE_TAIL_{name}");
        let root_rules = "# Work conventions\n" .to_string() + &"x".repeat(8192) + "\n" + &root_tail + "\n";
        let nested_rules = "# Nested conventions\n" .to_string() + &"y".repeat(4096) + "\n" + &nested_tail + "\n";
        std::fs::write(project.join("AGENTS.md"), root_rules).unwrap();
        std::fs::write(source.join("AGENTS.md"), nested_rules).unwrap();
        let conversation = chat.create_conversation(CreateAiChatConversationRequest {
            title: Some("Rules fixture".into()), group_id: Some(group.id),
            agent_mode: true, model_config_id: Some(model.id.clone()),
        }).await.unwrap();
        let prompt = format!("WINDOW_POLICY {name} inspect /project/src/file.txt");
        let task = chat.start_generation(ai.clone(), None, request(&conversation.id, &prompt),
            Channel::new(|_| Ok(()))).await.unwrap();
        let finished = terminal_message(&chat, &task).await;
        assert_eq!(finished.status, AiChatMessageStatus::Completed, "{finished:?}");
        let sent = requests.lock();
        let execution = sent.iter().find(|body| {
            body["tools"].as_array().is_some_and(|tools| !tools.is_empty())
                && body["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|m| m["role"] == "user" && m["content"] == prompt)
                })
        }).expect("normal Agent model request");
        let wire = execution.to_string();
        assert!(wire.contains(&root_tail), "{name}: root rule was omitted");
        assert!(wire.contains(&nested_tail), "{name}: nested rule was omitted");
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[cfg(any(target_os = "linux", windows))]
#[tokio::test]
#[ignore = "requires the bundled runtime, WSL task sandbox and native writeback on Windows"]
async fn concise_project_candidates_publish_only_after_the_real_check() {
    let (base, requests, server) = mock_provider().await;
    let (root, chat, ai, model, _) = fixture(&base).await;
    for (verdict, expected) in [("fail", "original fixture"), ("pass", "verified fixture")] {
        let project = root.path().join(verdict);
        std::fs::create_dir(&project).unwrap();
        let path = project.join("file.txt");
        std::fs::write(&path, "original fixture").unwrap();
        let group = chat.bind_scope(project).await.unwrap();
        let conversation = chat.create_conversation(CreateAiChatConversationRequest {
            title: Some("Staged fixture".into()), group_id: Some(group.id),
            agent_mode: true, model_config_id: Some(model.id.clone()),
        }).await.unwrap();
        let prompt = format!("P0C_STAGED_PROJECT_FIXTURE {verdict}");
        let task = chat.start_generation(ai.clone(), None, request(&conversation.id, &prompt),
            Channel::new(|_| Ok(()))).await.unwrap();
        let finished = terminal_message(&chat, &task).await;
        assert_eq!(finished.status, AiChatMessageStatus::Completed, "{finished:?}");
        let receipt = finished.tool_calls.iter().find(|entry| entry.id == "stage-check").unwrap();
        assert_eq!(receipt.name, "project_edit");
        let published = cfg!(windows) && verdict == "pass";
        assert_eq!(std::fs::read_to_string(&path).unwrap(),
            if published { expected } else { "original fixture" }, "{receipt:?}");
        assert_eq!(receipt.status, if published { AgentToolStatus::Completed } else { AgentToolStatus::Failed }, "{receipt:?}");
        if verdict == "pass" && !published {
            assert!(receipt.output.as_deref().is_some_and(|text| text.contains("ai.task_writeback_unavailable")), "{receipt:?}");
        }
        let wire = requests.lock();
        let first = wire.iter().find(|body| body["tools"].as_array().is_some_and(|tools| !tools.is_empty())
            && body["messages"].as_array().is_some_and(|messages| messages.iter()
                .any(|m| m["role"] == "user" && m["content"] == prompt))).unwrap();
        assert!(first["tools"].as_array().unwrap().iter().any(|tool| tool["function"]["name"] == "project"));
        assert!(!first["tools"].as_array().unwrap().iter().any(|tool| tool["function"]["name"] == "project_edit"));
    }
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}
