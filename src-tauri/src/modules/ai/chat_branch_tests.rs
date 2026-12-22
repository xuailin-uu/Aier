use super::*;
use crate::infrastructure::protection::TestDataProtector;

async fn fixture() -> (tempfile::TempDir, AiChatService) {
    let dir = tempfile::tempdir().unwrap();
    let db = Persistence::for_test(
        &dir.path().join("branch.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let service = AiChatService::new(
        &db,
        dir.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
        None,
    );
    (dir, service)
}

async fn conversation(service: &AiChatService, group_id: Option<String>) -> AiChatConversation {
    service
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: group_id.is_some(),
            title: Some("讨论".into()),
            group_id,
            model_config_id: Some("model".into()),
        })
        .await
        .unwrap()
}

async fn append(
    service: &AiChatService,
    conversation: &str,
    role: AiChatRole,
    content: &str,
) -> AiChatMessage {
    service
        .append_message(AppendAiChatMessageRequest {
            conversation_id: conversation.into(),
            role,
            generation_kind: AiChatGenerationKind::Chat,
            content: content.into(),
        })
        .await
        .unwrap()
}

fn branch(source: &str, through: Option<&str>) -> BranchAiChatRequest {
    BranchAiChatRequest {
        source_conversation_id: source.into(),
        through_message_id: through.map(str::to_owned),
    }
}

#[tokio::test]
async fn branch_chat_copies_prefix_and_attachments_and_continues_independently() {
    let (_dir, service) = fixture().await;
    let source = conversation(&service, None).await;
    let user = append(&service, &source.id, AiChatRole::User, "第一问").await;
    let answer = append(&service, &source.id, AiChatRole::Assistant, "第一答").await;
    let breakdown = ContextTokenBreakdown {
        system: 9,
        tools: 10,
        files: 11,
        chat: 12,
        memory: 13,
    };
    sqlx::query("UPDATE ai_chat_messages SET context_breakdown_json=? WHERE id=?")
        .bind(serde_json::to_string(&breakdown).unwrap())
        .bind(&answer.id)
        .execute(service.pool().unwrap())
        .await
        .unwrap();
    let future = append(&service, &source.id, AiChatRole::User, "后续内容").await;
    service
        .persist_context_summary(&source.id, "后续摘要", future.sequence, 3, "model", None)
        .await
        .unwrap();
    let attachment = service
        .upload_attachment(UploadAiChatAttachmentRequest {
            conversation_id: source.id.clone(),
            file_name: "上下文.txt".into(),
            media_type: "text/plain".into(),
            data_base64: "aGVsbG8=".into(),
        })
        .await
        .unwrap();
    sqlx::query("UPDATE ai_chat_attachments SET state='attached',message_id=? WHERE id=?")
        .bind(&user.id)
        .bind(&attachment.id)
        .execute(service.pool().unwrap())
        .await
        .unwrap();
    let fork = service
        .branch_conversation(branch(&source.id, Some(&answer.id)))
        .await
        .unwrap();
    assert_eq!(fork.title, "讨论 · 分支 1");
    assert!(fork.group_id.is_none());
    assert_eq!(fork.model_config_id, source.model_config_id);
    assert_eq!(fork.message_count, 2);
    assert!(service.context_summary(&fork.id).await.unwrap().is_none());
    let messages = service
        .messages(ListAiChatMessagesRequest {
            conversation_id: fork.id.clone(),
            before_sequence: None,
            limit: 10,
        })
        .await
        .unwrap()
        .items;
    assert_eq!(messages[0].content, user.content);
    assert_eq!(messages[1].content, answer.content);
    assert_eq!(messages[1].usage.breakdown, Some(breakdown));
    assert_ne!(messages[1].id, answer.id);
    assert_ne!(messages[0].attachments[0].id, attachment.id);
    let full = service
        .branch_conversation(branch(&source.id, None))
        .await
        .unwrap();
    assert_eq!(
        (full.title.as_str(), full.message_count),
        ("讨论 · 分支 2", 3)
    );
    assert!(service.context_summary(&full.id).await.unwrap().is_some());
    append(&service, &fork.id, AiChatRole::User, "分支追问").await;
    assert_eq!(
        service
            .conversation(&source.id)
            .await
            .unwrap()
            .message_count,
        3
    );
    service.delete_conversation(&source.id).await.unwrap();
    let history = service.request_history(&fork.id, None).await.unwrap();
    assert_eq!(history.len(), 3);
    assert!(
        history[0]
            .request
            .parts
            .iter()
            .any(|p| matches!(p, AiChatRequestPart::FileText(t) if t.contains("hello")))
    );
    assert!(
        matches!(&history[2].request.parts[..], [AiChatRequestPart::Text(t)] if t == "分支追问")
    );
}

#[tokio::test]
async fn branch_chat_scopes_anchors_and_numbers_project_sessions() {
    let (_dir, service) = fixture().await;
    let pool = service.pool().unwrap();
    sqlx::query("INSERT INTO ai_chat_groups(id,name,sort_order,created_at,updated_at) VALUES('group','项目',0,'now','now')")
        .execute(pool).await.unwrap();
    let project = conversation(&service, Some("group".into())).await;
    AiScopeRepository(pool)
        .set_additional(&project.id, Some(("directory", "identity")))
        .await
        .unwrap();
    let plain = conversation(&service, None).await;
    let user = append(&service, &project.id, AiChatRole::User, "问题").await;
    let answer = append(&service, &plain.id, AiChatRole::Assistant, "独立回复").await;
    for id in [&user.id, &answer.id] {
        assert_eq!(
            service
                .branch_conversation(branch(&project.id, Some(id)))
                .await
                .unwrap_err()
                .code,
            "ai.chat_invalid_branch"
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_chat_conversations")
            .fetch_one(pool)
            .await
            .unwrap(),
        2
    );
    let (first, second) = tokio::join!(
        service.branch_conversation(branch(&project.id, None)),
        service.branch_conversation(branch(&project.id, None))
    );
    let mut titles = Vec::new();
    for fork in [first.unwrap(), second.unwrap()] {
        assert_eq!(fork.group_id, project.group_id);
        assert!(fork.agent_mode);
        assert!(fork.additional_directory.is_none());
        titles.push(fork.title);
    }
    titles.sort();
    assert_eq!(titles, ["讨论 · 分支 1", "讨论 · 分支 2"]);
}

#[tokio::test]
async fn branch_chat_missing_attachment_rolls_back() {
    let (_dir, service) = fixture().await;
    let source = conversation(&service, None).await;
    let answer = append(&service, &source.id, AiChatRole::Assistant, "正文").await;
    let file = service
        .upload_attachment(UploadAiChatAttachmentRequest {
            conversation_id: source.id.clone(),
            file_name: "test.txt".into(),
            media_type: "text/plain".into(),
            data_base64: "aGk=".into(),
        })
        .await
        .unwrap();
    let pool = service.pool().unwrap();
    let key: String = sqlx::query_scalar("UPDATE ai_chat_attachments SET state='attached',message_id=? WHERE id=? RETURNING storage_key")
        .bind(answer.id).bind(file.id).fetch_one(pool).await.unwrap();
    tokio::fs::remove_file(service.attachment_path(&key).unwrap())
        .await
        .unwrap();
    assert_eq!(
        service
            .branch_conversation(branch(&source.id, None))
            .await
            .unwrap_err()
            .code,
        "ai.attachment_read_failed"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_chat_conversations")
            .fetch_one(pool)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn branch_chat_snapshots_running_replies_and_keeps_the_source_task() {
    let (_dir, service) = fixture().await;
    let source = conversation(&service, None).await;
    let answer = append(
        &service,
        &source.id,
        AiChatRole::Assistant,
        "正在生成的部分",
    )
    .await;
    let pool = service.pool().unwrap();
    sqlx::query(
        r#"UPDATE ai_chat_messages SET status='streaming',agent_task_id='active',
        tool_calls_json='[{"id":"tool","name":"read_file","arguments":"{}","status":"running"}]',
        web_search_json='{"query":"query","status":"searching","results":[]}' WHERE id=?"#,
    )
    .bind(&answer.id)
    .execute(pool)
    .await
    .unwrap();
    let fork = service
        .branch_conversation(branch(&source.id, None))
        .await
        .unwrap();
    let snapshot: (String, Option<String>, String, String) = sqlx::query_as("SELECT status,agent_task_id,
        tool_calls_json ->> '$[0].status', web_search_json ->> '$.status' FROM ai_chat_messages WHERE conversation_id=?")
        .bind(&fork.id).fetch_one(pool).await.unwrap();
    assert_eq!(
        snapshot,
        (
            "cancelled".into(),
            None,
            "interrupted".into(),
            "failed".into()
        )
    );
    assert_eq!(
        service.message(&answer.id).await.unwrap().status,
        AiChatMessageStatus::Streaming
    );
}

#[tokio::test]
async fn branch_chat_preserves_interrupted_usage_and_independent_evidence() {
    let (_dir, service) = fixture().await;
    let source = conversation(&service, None).await;
    let user = append(&service, &source.id, AiChatRole::User, "goal").await;
    let answer = append(&service, &source.id, AiChatRole::Assistant, "progress").await;
    let pool = service.pool().unwrap();
    let task = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO ai_agent_runs(task_id,thread_id,user_id,assistant_id,options) VALUES(?,?,?,?,'{}')")
        .bind(&task).bind(&source.id).bind(&user.id).bind(&answer.id).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO ai_agent_evidence(task_id,call_id,content) VALUES(?,'file',?)")
        .bind(&task)
        .bind(format!("{}original-tail", "a".repeat(3000)))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE ai_chat_messages SET status='streaming',agent_task_id=?,tool_calls_json=? WHERE id=?")
        .bind(&task).bind(serde_json::json!([{"name":"read_file","id":"file","status":"completed","arguments":"{}","output":"short-preview"}]).to_string()).bind(&answer.id).execute(pool).await.unwrap();
    let active = ActiveChatTask::new(
        AiChatTask {
            task_id: task.clone(),
            model_config_id: None,
            conversation_id: source.id.clone(),
            user_message_id: user.id,
            assistant_message_id: answer.id.clone(),
            generation_kind: AiChatGenerationKind::Chat,
            agent_execution: true,
            context_compression: false,
            status: AiChatTaskStatus::Running,
        },
        CancellationToken::new(),
        None,
    );
    let breakdown = ContextTokenBreakdown {
        files: 890,
        ..Default::default()
    };
    *active.pending_usage.lock() = Some(breakdown.snapshot(10000, Some(900), Some(0)));
    service.flush_agent_usage(&active).await.unwrap();
    service
        .finish_assistant(&answer.id, "progress", "cancelled")
        .await
        .unwrap();
    let fork = service
        .branch_conversation(branch(&source.id, Some(&answer.id)))
        .await
        .unwrap();
    let (id,new_task):(String,String) = sqlx::query_as("SELECT id,agent_task_id FROM ai_chat_messages WHERE conversation_id=? AND role='assistant'")
        .bind(&fork.id).fetch_one(pool).await.unwrap();
    assert_ne!(task, new_task);
    let usage = service.message(&id).await.unwrap().usage;
    assert_eq!(
        (usage.input_tokens, usage.output_tokens, usage.breakdown),
        (Some(900), Some(0), Some(breakdown))
    );
    sqlx::query("UPDATE ai_chat_messages SET input_tokens=NULL,output_tokens=NULL,context_breakdown_json=NULL WHERE id=?").bind(&answer.id).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO ai_agent_model_usage(task_id,step,is_summary,outcome,input_tokens) VALUES(?1,1,0,'completed',777),(?1,2,1,'completed',555),(?1,3,0,'failed',333)").bind(&task).execute(pool).await.unwrap();
    assert_eq!(
        service
            .message(&answer.id)
            .await
            .unwrap()
            .usage
            .input_tokens,
        Some(777)
    );
    sqlx::query("DELETE FROM ai_chat_conversations WHERE id=?")
        .bind(&source.id)
        .execute(pool)
        .await
        .unwrap();
    let history = service.request_history(&fork.id, Some(2)).await.unwrap();
    let text = compression_source_text(&history[1]);
    assert!(text.contains("progress") && text.contains(&new_task));
    let content: String = sqlx::query_scalar(
        "SELECT content FROM ai_agent_evidence WHERE task_id=? AND call_id='file'",
    )
    .bind(new_task)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(content.ends_with("original-tail"));
    // Older forks lack an Agent task id, but still own their inline results.
    sqlx::query("UPDATE ai_chat_messages SET agent_task_id=NULL,status='failed' WHERE id=?")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    let legacy = service.request_history(&fork.id, Some(2)).await.unwrap();
    assert!(compression_source_text(&legacy[1]).contains("short-preview"));
}
