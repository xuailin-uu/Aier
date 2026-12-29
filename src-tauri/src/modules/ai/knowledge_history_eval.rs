//! End-to-end history and restart checks against the isolated protocol fixture.
use super::super::agent_tests::terminal_message;
use super::*;

const FIRST: &str = "岫云导入器收到一行没有货架字段的记录，会怎样处理原来的货架？";
const SECOND: &str = "暖棠周报的兑现率以什么作为分母？";

fn selected(ids: &Value, library: &str) -> KnowledgeSelection {
    KnowledgeSelection {
        scope: KnowledgeScope::Selected {
            ids: vec![ids["libraries"][library].as_str().unwrap().into()],
        },
        options: serde_json::from_value(json!({
            "mode":"hybrid", "candidateCount":5, "topK":2, "vectorWeight":0.0,
            "rerank":false, "deduplicate":false, "neighborCount":0
        }))
        .unwrap(),
    }
}

fn mark(path: &Path, label: &str) {
    std::fs::write(path.join("history-step"), label).unwrap();
}

async fn turn(
    chat: &AiChatService,
    ai: &Arc<AiService>,
    conversation_id: &str,
    text: &str,
    scope: Option<KnowledgeSelection>,
    regenerate: Option<&str>,
) -> AiChatTask {
    let mut req = request(conversation_id, text);
    req.knowledge = scope;
    req.regenerate_assistant_message_id = regenerate.map(str::to_owned);
    chat.start_desktop_generation(ai.clone(), None, req, Channel::new(|_| Ok(())))
        .await
        .unwrap()
}

async fn verify(
    msg: &AiChatMessage,
    scope: Option<&KnowledgeSelection>,
    docs: &KnowledgeDocumentService,
) {
    assert_eq!(
        msg.status,
        AiChatMessageStatus::Completed,
        "{:?}",
        msg.agent_failure_code
    );
    let receipts = msg
        .tool_calls
        .iter()
        .filter_map(|t| t.knowledge.as_ref())
        .collect::<Vec<_>>();
    let Some(selected) = scope else {
        assert!(receipts.is_empty());
        assert!(!msg.content.contains("[K"));
        return;
    };
    assert_eq!(receipts.len(), 1);
    let receipt = receipts[0];
    assert_eq!(&receipt.selection, selected);
    assert_eq!(receipt.effective.vector_weight, Some(0.0));
    assert_eq!(receipt.effective.deduplicate, Some(false));
    assert_eq!(receipt.effective.rerank, Some(false));
    assert_eq!(receipt.effective.top_k, Some(2));
    assert_eq!(receipt.libraries.len(), 1);
    assert!(
        receipt
            .hits
            .iter()
            .all(|h| h.text.is_empty() && h.knowledge_base_id == receipt.libraries[0].id)
    );
    let h = receipt.hits.iter().find(|h| h.citation == Some(1)).unwrap();
    let original = docs
        .read_evidence_at(
            &h.knowledge_base_id,
            &h.document_id,
            &h.version,
            h.start_offset,
            h.end_offset,
        )
        .await
        .unwrap();
    assert!(!original.content.trim().is_empty());
    assert!(msg.content.contains("[K1]"));
}

pub(super) async fn run(
    db: &Persistence,
    docs: &Arc<KnowledgeDocumentService>,
    root: &Path,
    ids: &Value,
    tasks: TaskRegistry,
    permits: Arc<Semaphore>,
) {
    let path = root.join("history-checks.jsonl");
    let ai = Arc::new(AiService::new(AiRepository::from_persistence(db)).unwrap());
    let chat =
        AiChatService::new(db, root, tasks, permits, None).with_knowledge_documents(docs.clone());
    let model = ids["chat"].as_str().unwrap();
    let base = conversation(&chat, true, model).await;
    let engineering = selected(ids, "kb-engineering");
    let data = selected(ids, "kb-data");
    mark(root, "first");
    let first = turn(&chat, &ai, &base.id, FIRST, Some(engineering.clone()), None).await;
    let first_reply = terminal_message(&chat, &first).await;
    verify(&first_reply, Some(&engineering), docs).await;
    record(
        &path,
        json!({"check":"first","stored":true,"rehydrated":true}),
    );

    mark(root, "regenerate");
    let regen = turn(
        &chat,
        &ai,
        &base.id,
        "",
        Some(engineering.clone()),
        Some(&first_reply.id),
    )
    .await;
    verify(
        &terminal_message(&chat, &regen).await,
        Some(&engineering),
        docs,
    )
    .await;
    assert_eq!(first.assistant_message_id, regen.assistant_message_id);
    assert_eq!(first.user_message_id, regen.user_message_id);
    record(
        &path,
        json!({"check":"regenerate","sameMessages":true,"singleReceipt":true}),
    );

    let branch = chat
        .branch_conversation(BranchAiChatRequest {
            source_conversation_id: base.id.clone(),
            through_message_id: Some(first_reply.id.clone()),
        })
        .await
        .unwrap();
    let copy = chat
        .messages(ListAiChatMessagesRequest {
            conversation_id: branch.id.clone(),
            before_sequence: None,
            limit: 10,
        })
        .await
        .unwrap()
        .items;
    assert_eq!(copy.len(), 2);
    assert_ne!(copy[1].id, first_reply.id);
    verify(&copy[1], Some(&engineering), docs).await;
    record(
        &path,
        json!({"check":"branchHistory","independentId":true,"rehydrated":true}),
    );

    mark(root, "switch");
    let switched = turn(&chat, &ai, &base.id, SECOND, Some(data.clone()), None).await;
    verify(&terminal_message(&chat, &switched).await, Some(&data), docs).await;
    verify(
        &chat.message(&first_reply.id).await.unwrap(),
        Some(&engineering),
        docs,
    )
    .await;
    record(&path, json!({"check":"switch","priorScopePreserved":true}));
    for (label, id) in [("clear", &base.id), ("branchClear", &branch.id)] {
        mark(root, label);
        let no_scope = turn(&chat, &ai, id, "请说明本轮有没有选择资料。", None, None).await;
        verify(&terminal_message(&chat, &no_scope).await, None, docs).await;
        record(&path, json!({"check":label,"noCurrentEvidence":true}));
    }
    let other = conversation(&chat, true, model).await;
    mark(root, "other");
    let plain = turn(
        &chat,
        &ai,
        &other.id,
        "请说明本轮有没有选择资料。",
        None,
        None,
    )
    .await;
    verify(&terminal_message(&chat, &plain).await, None, docs).await;
    record(&path, json!({"check":"other","noCurrentEvidence":true}));

    // Keep the committed preflight while the model is blocked. The original
    // owner must be stopped before an isolated copy can resume the same task.
    let recovery = conversation(&chat, true, model).await;
    mark(root, "interrupt");
    let pending = turn(
        &chat,
        &ai,
        &recovery.id,
        FIRST,
        Some(engineering.clone()),
        None,
    )
    .await;
    tokio::time::timeout(Duration::from_secs(60), async {
        while !root.join("history-blocked").exists() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let saved = chat.message(&pending.assistant_message_id).await.unwrap();
    assert!(saved.tool_calls.iter().any(|c| c.knowledge.is_some()));
    let restart = root.join("restart");
    std::fs::create_dir(&restart).unwrap();
    let file = restart.join("restart.sqlite");
    sqlx::query("VACUUM INTO ?")
        .bind(file.to_str().unwrap())
        .execute(chat.pool().unwrap())
        .await
        .unwrap();
    chat.cancel_task(&pending.task_id).await.unwrap();
    std::fs::write(root.join("history-release"), b"ok").unwrap();
    let cancelled = terminal_message(&chat, &pending).await;
    assert_eq!(cancelled.status, AiChatMessageStatus::Cancelled);
    record(&path, json!({"check":"cancel","storedPreflight":true}));
    mark(root, "retry");
    let retried = turn(
        &chat,
        &ai,
        &recovery.id,
        "",
        Some(engineering.clone()),
        Some(&pending.assistant_message_id),
    )
    .await;
    verify(
        &terminal_message(&chat, &retried).await,
        Some(&engineering),
        docs,
    )
    .await;
    record(&path, json!({"check":"retry","singleReceipt":true}));
    chat.shutdown();
    chat.wait_for_shutdown().await;

    mark(root, "resume");
    let persistence = Persistence::for_test(&file, Arc::new(TestDataProtector)).await;
    let threads = Arc::new(Semaphore::new(4));
    let registry = TaskRegistry::default();
    let documents =
        KnowledgeDocumentService::new(&persistence, &restart, registry.clone(), threads.clone())
            .unwrap();
    let next = AiChatService::new(&persistence, &restart, registry, threads, None)
        .with_knowledge_documents(documents.clone());
    let assistant = Arc::new(AiService::new(AiRepository::from_persistence(&persistence)).unwrap());
    next.recover_interrupted().await.unwrap();
    next.resume_agent_tasks(assistant).await.unwrap();
    let resumed = terminal_message(&next, &pending).await;
    verify(&resumed, Some(&engineering), &documents).await;
    let owner: String = sqlx::query_scalar("SELECT agent_task_id FROM ai_chat_messages WHERE id=?")
        .bind(&resumed.id)
        .fetch_one(next.pool().unwrap())
        .await
        .unwrap();
    assert_eq!(owner, pending.task_id);
    let id = |msg: &AiChatMessage| {
        msg.tool_calls
            .iter()
            .find(|c| c.knowledge.is_some())
            .unwrap()
            .id
            .clone()
    };
    assert_eq!(id(&saved), id(&resumed));
    record(
        &path,
        json!({"check":"resume","singleReceipt":true,"sameTask":true,"sameTool":true}),
    );
    next.shutdown();
    next.wait_for_shutdown().await;
    documents.shutdown();
    documents.wait_for_shutdown().await;
    persistence.close().await;
}
