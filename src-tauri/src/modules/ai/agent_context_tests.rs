use super::*;

#[path = "agent_delegation_tests.rs"]
mod delegation;

// The fixture selects its next response solely from the captured wire request.
pub(super) fn delta(body: &Value) -> Option<Value> {
    if let Some(reply) = delegation::delta(body) {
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
    let source = || {
        wire.split("T09_SOURCE=")
            .nth(1)?
            .get(..36)
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
    };
    if body.get("tools").is_none() && wire.contains("T09_SOURCE=") {
        return source().map(|id| text(format!("<summary>\n任务概览：复核 E4\n当前状态：日志已保存 T09_SOURCE={id}\n重要发现：失败字段待回读\n下一步：read_evidence source={id} call=E4\n需要保留的上下文：保留证据编号\n</summary>")));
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
async fn t09_pages_obey_thread_ownership_byte_boundaries_and_replay() {
    use crate::infrastructure::ai_agent_repository::StorageRequest;
    let (_dir, chat, _, model, _) = fixture("http://127.0.0.1:1").await;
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
    let put = |text: &str| StorageRequest::PutEvidence {
        call: "E4".into(),
        content: text.into(),
    };
    let page = |offset| StorageRequest::ReadEvidence {
        source: uuid::Uuid::parse_str(&owner.task).unwrap(),
        call: "E4".into(),
        offset,
        limit: 4,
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
    use crate::modules::ai::{context_files, sandbox::Scope};
    let cancel = CancellationToken::new();
    let scope = Scope {
        project: None,
        store: &owner,
        slots: chat.inner.blocking_slots.clone(),
        cancellation: &cancel,
    };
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
        context_files::grep(&scope, "/conversation/../", "sample=013".into(), None, 8)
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
                    let history = chat.request_history(&thread.id).await.unwrap();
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
