use super::*;
use crate::modules::ai::{
    agent::AgentEvent,
    agent_questions::{AgentQuestionAnswer, QuestionSession, approve_operation},
    chat::agent_tests::{fixture, request},
    team::TeamRoom,
};
use serde_json::{Value, json};
use std::fs;
use uuid::Uuid;

const TARGET: &str = "/project/shared.md";
const CALL: &str = "publish";
const TOOL: &str = "fixture.project_write";

struct Writer {
    run: String,
    store: AgentJournal,
    gate: Arc<Gate>,
    source: String,
}

impl Writer {
    async fn open(chat: &AiChatService, model: &str, room: &TeamRoom) -> Self {
        let host = chat.team_host().await.unwrap();
        let pool = host.pool().unwrap();
        let run = Uuid::new_v4().to_string();
        AiScopeRepository(pool)
            .create_team_run(
                chat.pool().unwrap(),
                &run,
                model,
                room.project_id.as_deref(),
                true,
            )
            .await
            .unwrap();
        assert!(chat.conversation(&run).await.is_err());
        let project = host.conversation(&run).await.unwrap().group_id.unwrap();
        assert_eq!(Some(&project), room.project_id.as_ref());
        let gate = host.publication_gate(&project).unwrap();
        let (user, reply) = host
            .create_generation_messages(&request(&run, &room.id), &[])
            .await
            .unwrap();
        let store = AgentJournal::new(pool, &run, &Uuid::new_v4().to_string());
        let options = serde_json::from_value(json!({
            "model": model, "group": project, "trace_order": null, "plugins": [], "selections": []
        }))
        .unwrap();
        store.start(&user.id, &reply.id, &options).await.unwrap();
        let AiProjectFileContent::Markdown {
            revision: source, ..
        } = host
            .with_reply_file(run.clone(), TARGET.into(), projects::browser::read)
            .await
            .unwrap()
        else {
            panic!("expected editable Markdown")
        };
        Self {
            run,
            store,
            gate,
            source,
        }
    }

    fn intent(&self, content: &str) -> Value {
        json!({"path": TARGET, "expectedRevision": self.source, "content": content})
    }

    async fn approve(&self, content: &str, choice: usize) -> bool {
        let details = self.intent(content).to_string();
        let mut panels = 0;
        let approved = approve_operation(
            AgentCommandPermission::AskApproval,
            &CancellationToken::new(),
            &mut |event| {
                if let AgentEvent::QuestionPanel(Some(panel)) = event {
                    panels += 1;
                    let batch = panel.snapshot().unwrap();
                    assert_eq!(json!(batch)["commandDetails"], details);
                    let answer = Some((0, AgentQuestionAnswer::Choice(choice)));
                    panel.answer(&batch.id, answer.clone())?;
                    assert_eq!(
                        panel.answer(&batch.id, answer).unwrap_err().code,
                        "ai.agent_question_closed"
                    );
                }
                Ok(())
            },
            || QuestionSession::skill("允许写入测试项目文件吗？".into(), details.clone()),
        )
        .await
        .unwrap();
        assert_eq!(panels, 1);
        approved
    }

    async fn publish(
        &self,
        host: &AiChatService,
        content: &str,
        writes: &AtomicUsize,
    ) -> AppResult<String> {
        let _held = self.gate.lock().await;
        let revision = host
            .save_file_source(SaveAiFileSourceRequest {
                source: AiFileSource::Reply {
                    conversation_id: self.run.clone(),
                    path: TARGET.into(),
                },
                expected_revision: self.source.clone(),
                content: content.into(),
            })
            .await?;
        writes.fetch_add(1, Ordering::SeqCst);
        Ok(revision)
    }
}

#[tokio::test]
async fn team_rooms_serialize_same_file_and_recover_only_confirmed_writes() {
    let (temp, chat, _ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
    let folder = tempfile::tempdir_in(temp.path()).unwrap();
    let target = folder.path().join("shared.md");
    fs::write(&target, "base").unwrap();
    let project = Uuid::new_v4().to_string();
    let selection = projects::Selection::open_project(folder.path()).unwrap();
    AiScopeRepository(chat.pool().unwrap())
        .save_project(
            &project,
            "临时项目",
            Some(&selection.path),
            Some(&selection.identity),
            None,
            false,
        )
        .await
        .unwrap();
    drop(selection);
    let room = |name: &str| TeamRoom {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        project_id: Some(project.clone()),
        ..Default::default()
    };
    let (a, b) = (room("甲"), room("乙"));
    let host = chat.team_host().await.unwrap();
    let left = Writer::open(&chat, &model.id, &a).await;
    let right = Writer::open(&chat, &model.id, &b).await;
    assert_ne!(left.run, right.run);
    assert_eq!(left.source, right.source);
    assert!(!left.source.is_empty());
    assert!(chat.publication_gate(&project).is_none());
    let weak = Arc::downgrade(&left.gate);
    let writes = AtomicUsize::new(0);
    for (writer, text) in [(&left, "A"), (&right, "B")] {
        assert!(writer.approve(text, 0).await);
        assert!(
            writer
                .store
                .begin_operation(CALL, TOOL, &writer.intent(text))
                .await
                .unwrap()
                .is_none()
        );
    }

    // Poll both under an existing lease. FIFO registration fixes the winner
    // without sleeps, and a different per-thread gate would let B enter early.
    let lease = left.gate.lock().await;
    assert!(right.gate.try_lock().is_err());
    let mut first = Box::pin(left.publish(host, "A", &writes));
    let mut second = Box::pin(right.publish(host, "B", &writes));
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    assert_eq!(fs::read_to_string(&target).unwrap(), "base");
    drop(lease);
    let (saved, conflict) = tokio::join!(first, second);
    let revision = saved.unwrap();
    assert_ne!(revision, left.source);
    let conflict = conflict.unwrap_err().code;
    assert_eq!(conflict, "ai.project_save_conflict");
    right
        .store
        .finish_operation(CALL, &conflict, true)
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "A");
    assert_eq!(writes.load(Ordering::SeqCst), 1);

    let prior = std::slice::from_ref(&left.run);
    let recovery = Writer::open(&chat, &model.id, &a).await;
    let retry = recovery.store.clone().with_team_priors(prior);
    let original = left.intent("A");
    assert_eq!(
        chat.verify_team_retry(prior).await.unwrap_err().code,
        "ai.agent_operation_uncertain"
    );
    assert_eq!(
        retry
            .begin_operation("retry", TOOL, &original)
            .await
            .unwrap_err()
            .code,
        "ai.agent_operation_uncertain"
    );
    left.store
        .finish_operation(CALL, &revision, false)
        .await
        .unwrap();
    chat.verify_team_retry(prior).await.unwrap();
    assert_eq!(
        retry
            .begin_operation("retry", TOOL, &original)
            .await
            .unwrap(),
        Some((revision.clone(), false))
    );

    assert_eq!(recovery.source, revision);
    let changed = recovery.intent("denied");
    assert!(
        retry
            .begin_operation("changed", TOOL, &changed)
            .await
            .unwrap()
            .is_none()
    );
    let approved = recovery.approve("denied", 1).await;
    if approved {
        recovery.publish(host, "denied", &writes).await.unwrap();
    }
    assert!(!approved);
    retry
        .finish_operation("changed", "declined", true)
        .await
        .unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read_to_string(&target).unwrap(), "A");
    assert!(right.gate.try_lock().is_ok());

    #[cfg(windows)]
    native_publication(host, folder.path(), &project).await;

    let source = left.source.clone();
    let writes = writes.load(Ordering::SeqCst);
    drop((left, right, recovery));
    assert!(weak.upgrade().is_none());
    chat.shutdown();
    chat.wait_for_shutdown().await;
    folder.close().unwrap();
    assert!(!target.exists());
    eprintln!(
        "A09 rooms={} / {} source={source} committed={revision} approved=2 \
         duplicate_answers_rejected=3 conflict={conflict} uncertain_replay=blocked \
         confirmed_replay=reused denied_writes=0 writes={writes} gate_released={} folder_released={}",
        a.id,
        b.id,
        weak.upgrade().is_none(),
        !target.exists()
    );
}

#[cfg(windows)]
async fn native_publication(host: &AiChatService, folder: &Path, project: &str) {
    use crate::modules::ai::task_writeback::{Change, Entry, WritebackBudget};
    use sha2::{Digest, Sha256};

    let grant = host.team_project_directory(project).await.unwrap();
    let target = folder.join("native.md");
    fs::write(&target, "native base").unwrap();
    let open = || {
        let mut run = ProjectRun::open_selected(
            folder,
            grant.identity.as_deref().unwrap(),
            folder.parent().unwrap(),
        )
        .unwrap();
        run.team_publication = host.publication_gate(&grant.group_id);
        Arc::new(run)
    };
    let (left, right) = (open(), open());
    let budget = || WritebackBudget::new(CancellationToken::new());
    let change = |run: &ProjectRun, content: &[u8]| {
        let before = run
            .readback_entry("project", "native.md", true, &budget())
            .unwrap();
        assert_eq!(
            before,
            Some(Entry::File(format!("{:x}", Sha256::digest(b"native base"))))
        );
        vec![Change {
            path: "/project/native.md".into(),
            before,
            after: Some(Entry::File(format!("{:x}", Sha256::digest(content)))),
            moved_from: None,
            copied_from: None,
            bytes: content.to_vec(),
        }]
    };
    let lease = host.publication_gate(project).unwrap().lock_owned().await;
    let slots = host.inner.blocking_slots.clone();
    let mut first = Box::pin(left.commit(
        slots.clone(),
        change(&left, b"one"),
        Default::default(),
        budget(),
    ));
    let mut second =
        Box::pin(right.commit(slots, change(&right, b"two"), Default::default(), budget()));
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    drop(lease);
    let (saved, conflict) = tokio::join!(first, second);
    saved.unwrap();
    assert_eq!(conflict.unwrap_err().code, "ai.task_writeback_conflict");
    assert_eq!(fs::read(target).unwrap(), b"one");
    assert!(host.publication_gate(project).unwrap().try_lock().is_ok());
}
