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
    let publish = |run: Arc<ProjectRun>, changes| {
        let slots = slots.clone();
        async move {
            let budget = budget();
            run.publication(&budget)
                .await?
                .commit(slots, changes, Default::default(), budget)
                .await
        }
    };
    let mut first = Box::pin(publish(left.clone(), change(&left, b"one")));
    let mut second = Box::pin(publish(right.clone(), change(&right, b"two")));
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    drop(lease);
    let (saved, conflict) = tokio::join!(first, second);
    saved.unwrap();
    assert_eq!(conflict.unwrap_err().code, "ai.task_writeback_conflict");
    assert_eq!(fs::read(target).unwrap(), b"one");
    assert!(host.publication_gate(project).unwrap().try_lock().is_ok());
}

#[cfg(windows)]
mod concurrent_parent {
    use super::*;
    use crate::modules::ai::{
        chat::agent_tests::conversation,
        sandbox::{Sandbox, Scope},
    };
    use base64::{Engine, engine::general_purpose::STANDARD};

    async fn journal(chat: &AiChatService, model: &str) -> AgentJournal {
        let conv = conversation(chat, true, model).await;
        let (user, reply) = chat
            .create_generation_messages(&request(&conv.id, "F2"), &[])
            .await
            .unwrap();
        let store = AgentJournal::new(chat.pool().unwrap(), &conv.id, &Uuid::new_v4().to_string());
        let options = serde_json::from_value(json!({
            "model":model,"group":null,"trace_order":null,"plugins":[],"selections":[]
        }))
        .unwrap();
        store.start(&user.id, &reply.id, &options).await.unwrap();
        store
    }

    #[tokio::test]
    #[ignore = "requires isolated WSL, systemd and installed headless Chromium"]
    async fn wsl_local_browser_uses_a_disposable_candidate_and_recovers_the_screenshot() {
        use sha2::{Digest, Sha256};
        let (tmp, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
        let folder = tempfile::tempdir_in(tmp.path()).unwrap();
        let identity = projects::Selection::open_project(folder.path())
            .unwrap()
            .identity;
        let project =
            Arc::new(ProjectRun::open_selected(folder.path(), &identity, tmp.path()).unwrap());
        let store = journal(&chat, &model.id).await;
        let cancel = CancellationToken::new();
        let scope = Scope {
            project: Some(&project),
            store: &store,
            slots: chat.inner.blocking_slots.clone(),
            cancellation: &cancel,
        };
        let mut sandbox = Sandbox::default();
        sandbox.stage_team_project();
        let html = r#"<html><title>Scoped</title><input><button onclick="document.querySelector('h1').textContent=document.querySelector('input').value">Save</button><h1>Before</h1></html>"#;
        sandbox.call(&scope,"write_file","stage-web",json!({"operation":"upload","path":"/project/index.html","data":STANDARD.encode(html)})).await.unwrap();
        let input = json!({"operation":"check","port":8043,"path":"/","steps":[
            {"action":"fill","selector":"input","value":"saved"},
            {"action":"click","selector":"button"},
            {"action":"expectText","selector":"h1","value":"saved"}]});
        let mut last = Value::Null;
        for n in 1..=3 {
            let reply = sandbox
                .check_page(&scope, &format!("web-{n}"), input.clone(), None)
                .await
                .unwrap();
            println!("browser-{n} {reply}");
            assert_eq!(reply["status"], "passed", "{reply}");
            assert_eq!(reply["title"], "Scoped");
            assert_eq!(reply["staging"], true);
            assert_eq!(reply["stepsCompleted"], 3);
            assert_eq!(reply["verified"], true);
            assert!(!folder.path().join("index.html").exists());
            last = reply;
        }
        let mut bad = input.clone();
        bad["path"] = json!("/missing");
        let failure = sandbox
            .check_page(&scope, "web-404", bad, None)
            .await
            .unwrap();
        assert_eq!(failure["status"], "page_failed", "{failure}");
        assert!(failure["screenshot"].is_null());
        let mut stopped = input.clone();
        stopped["command"] = json!("exit 15");
        let service = sandbox
            .check_page(&scope, "web-stop", stopped, None)
            .await
            .unwrap();
        assert_eq!(service["status"], "service_failed", "{service}");
        let mut lost = input.clone();
        lost["command"] = json!("sleep 60");
        let mut delayed = lost.clone();
        delayed["timeoutMs"] = json!(700);
        assert_eq!(
            sandbox
                .check_page(&scope, "web-timeout", delayed, None)
                .await
                .unwrap()["status"],
            "timed_out"
        );
        let mut restored = Sandbox::default();
        restored.stage_team_project();
        let replay = restored
            .check_page(&scope, "web-3", input, None)
            .await
            .unwrap();
        assert_eq!(replay, last);
        let png = restored
            .call(
                &scope,
                "read_file",
                "read-shot",
                json!({"operation":"download","path":last["screenshot"]}),
            )
            .await
            .unwrap();
        let bytes = STANDARD.decode(png["data"].as_str().unwrap()).unwrap();
        assert_eq!(
            last["screenshotSha256"],
            format!("{:x}", Sha256::digest(&bytes))
        );
        assert!(restored.is_staging());
        let approved = crate::modules::ai::team::PageReview {
            checks: vec![],
            files: std::collections::BTreeMap::from([(
                "/project/index.html".into(),
                format!("{:x}", Sha256::digest(html.as_bytes())),
            )]),
            basis: "source".into(),
        };
        assert_eq!(
            restored
                .check_page(
                    &scope,
                    "stale-check",
                    json!({"operation":"check","port":8043}),
                    Some(&approved)
                )
                .await
                .unwrap_err()
                .code,
            "ai.team_review_changed"
        );
        let delayed_cancel = async {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            cancel.cancel()
        };
        let (out, _) = tokio::join!(
            sandbox.check_page(&scope, "web-cancel", lost, None),
            delayed_cancel
        );
        assert_eq!(out.unwrap_err().code, "ai.cancelled");
        sandbox.close().await.unwrap();
        restored.close().await.unwrap();
        assert!(!folder.path().join("index.html").exists());
        chat.shutdown();
        chat.wait_for_shutdown().await;
    }

    async fn verify_pair(wsl: bool, reverse: bool, interference: &str) {
        let (tmp, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
        let parent = if wsl {
            std::path::PathBuf::from(std::env::var_os("TOOLBOX_TEST_WSL_PARENT").unwrap())
        } else {
            tmp.path().to_owned()
        };
        let folder = tempfile::tempdir_in(&parent).unwrap();
        // Moving back into the pinned root needs FILE_ADD_SUBDIRECTORY on Windows.
        // A sibling outside that lock reproduces a real external replacement.
        let displaced = tempfile::tempdir_in(&parent).unwrap();
        let root = folder.path();
        let identity = projects::Selection::open_project(root).unwrap().identity;
        if interference == "partial" {
            for index in 0..110 {
                fs::write(root.join(format!("existing-{index}")), b"old").unwrap();
            }
        }
        let success = matches!(interference, "" | "partial");
        let gates = Publications::default();
        let open = |source: &str| {
            let mut run = ProjectRun::open_selected(root, &identity, tmp.path()).unwrap();
            run.bind_publication(Some(gates.gate("project")), Some(source.into()))
                .unwrap();
            Arc::new(run)
        };
        let projects = [
            open("task"),
            open(match interference {
                "other" => "other-task",
                "empty" => "",
                _ => "task",
            }),
        ];
        let stores = [
            journal(&chat, &model.id).await,
            journal(&chat, &model.id).await,
        ];
        let cancel = CancellationToken::new();
        let scope = |i: usize| Scope {
            project: Some(&projects[i]),
            store: &stores[i],
            slots: chat.inner.blocking_slots.clone(),
            cancellation: &cancel,
        };
        let mut sandboxes = [Sandbox::default(), Sandbox::default()];
        let mut names = ["backend.py", "frontend.cjs"];
        if reverse {
            names.reverse();
        }
        if interference == "same" {
            names[1] = names[0];
        }
        for (i, sandbox) in sandboxes.iter_mut().enumerate() {
            sandbox.stage_team_project();
            let result = sandbox
                .call(
                    &scope(i),
                    "write_file",
                    "stage",
                    json!({
                        "operation":"upload", "path":format!("/project/tests/{}",names[i]),
                        "data":STANDARD.encode(format!("member-{i}"))
                    }),
                )
                .await
                .unwrap();
            assert_eq!(result["receipt"]["status"], "staging");
            assert!(!root.join("tests").exists());
        }
        let verify = |i: usize| json!({"operation":"verifyEdit","command":format!("grep -q member-{i} tests/{}",names[i])});
        let tests = root.join("tests");
        if interference == "external" {
            fs::create_dir(&tests).unwrap();
        } else {
            let receipt = sandboxes[0]
                .call(&scope(0), "project_edit", "publish", verify(0))
                .await
                .unwrap();
            assert_eq!(
                receipt["receipt"]["status"], "written_and_verified",
                "{receipt}"
            );
            assert_eq!(fs::read(tests.join(names[0])).unwrap(), b"member-0");
            if matches!(interference, "replace" | "file" | "junction") {
                fs::rename(&tests, displaced.path().join("original")).unwrap();
                match interference {
                    "file" => fs::write(&tests, b"external file").unwrap(),
                    "junction" => {
                        use std::os::windows::process::CommandExt;
                        let outside = tmp.path().join("outside");
                        fs::create_dir(&outside).unwrap();
                        let output = std::process::Command::new("cmd.exe")
                            .args(["/d", "/c", "mklink", "/j"])
                            .arg(&tests)
                            .arg(&outside)
                            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
                            .output()
                            .unwrap();
                        assert!(output.status.success(), "{output:?}");
                    }
                    _ => fs::create_dir(&tests).unwrap(),
                }
            }
        }
        let second = sandboxes[1]
            .call(&scope(1), "project_edit", "publish", verify(1))
            .await;
        for sandbox in &mut sandboxes {
            sandbox.close().await.unwrap();
        }
        let mut restored = Sandbox::default();
        restored.stage_team_project();
        restored
            .restore_saved(&stores[1], scope(1).slots)
            .await
            .unwrap();
        if success {
            let receipt = second.unwrap();
            assert_eq!(
                receipt["receipt"]["status"], "written_and_verified",
                "{receipt}"
            );
            assert_eq!(
                receipt["receipt"]["operations"],
                json!([{"operation":"create","path":format!("/project/tests/{}",names[1])}])
            );
            let path = format!("/project/tests/{}", names[1]);
            use sha2::{Digest, Sha256};
            assert_eq!(
                receipt["receipt"]["readback"][&path],
                format!("{:x}", Sha256::digest(b"member-1"))
            );
            assert_eq!(fs::read(tests.join(names[1])).unwrap(), b"member-1");
            assert!(!restored.is_staging());
            fs::write(tests.join(names[1]), b"user-edit").unwrap();
            restored
                .call(&scope(1), "project_edit", "publish", verify(1))
                .await
                .unwrap();
            assert_eq!(fs::read(tests.join(names[1])).unwrap(), b"user-edit");
        } else {
            assert_eq!(second.unwrap_err().code, "ai.task_writeback_conflict");
            assert!(restored.is_staging());
            let readback = restored
                .call(
                    &scope(1),
                    "read_file",
                    "recover",
                    json!({
                        "operation":"download","path":format!("/project/tests/{}", names[1]),
                    }),
                )
                .await
                .unwrap();
            assert_eq!(readback["data"], STANDARD.encode(b"member-1"));
            if interference != "same" {
                assert!(!tests.join(names[1]).exists());
            }
        }
        if interference != "external" {
            let original = if matches!(interference, "replace" | "file" | "junction") {
                displaced.path().join("original")
            } else {
                tests
            };
            assert_eq!(fs::read(original.join(names[0])).unwrap(), b"member-0");
        }
        restored.close().await.unwrap();
        chat.shutdown();
        chat.wait_for_shutdown().await;
    }

    #[tokio::test]
    #[ignore = "requires Windows and a WSL task shell"]
    async fn f2_ntfs_new_siblings_first_verify() {
        for reverse in [false, true] {
            verify_pair(false, reverse, "").await;
        }
    }
    #[tokio::test]
    #[ignore = "requires a disposable TOOLBOX_TEST_WSL_PARENT and WSL task shell"]
    async fn f2_wsl_new_siblings_first_verify() {
        for reverse in [false, true] {
            verify_pair(true, reverse, "").await;
        }
    }
    #[tokio::test]
    #[ignore = "requires Windows and a WSL task shell"]
    async fn f2_ntfs_reject_external_replaced_parent_and_same_file() {
        for issue in [
            "external", "replace", "same", "other", "empty", "file", "junction",
        ] {
            verify_pair(false, false, issue).await;
        }
    }
    #[tokio::test]
    #[ignore = "requires Windows and a WSL task shell"]
    async fn f2_ntfs_partial_snapshot_and_replay() {
        verify_pair(false, false, "partial").await;
    }

    #[tokio::test]
    #[ignore = "requires a disposable TOOLBOX_TEST_WSL_PARENT and WSL task shell"]
    async fn f2_wsl_reject_external_replaced_parent_and_same_file() {
        for issue in ["external", "replace", "same", "file"] {
            verify_pair(true, false, issue).await;
        }
    }
}
