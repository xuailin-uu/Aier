use super::*;

#[tokio::test]
async fn natural_language_project_git_configures_local_identity_and_commits_staging() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let runtime = crate::modules::ai::agent::runtime_directory().unwrap();
    if !runtime.join("node").is_file() {
        return;
    }
    let mut provider = tokio::process::Command::new(runtime.join("node"))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-runtime/test/project-git-host-model.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(provider.stdout.take().unwrap()).lines();
    let url = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let (root, chat, ai, model, _) = fixture(&url).await;
    let project = root.path().join("student_manager-fixture");
    std::fs::create_dir(&project).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("/usr/bin/git")
            .args(args)
            .current_dir(&project)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "--template=", "--initial-branch=master"]);
    git(&["config", "--local", "user.name", ""]);
    git(&["config", "--local", "user.email", ""]);
    git(&["config", "--local", "commit.gpgsign", "false"]);
    for index in 0..14 {
        let name = format!("fixture-{index}.txt");
        std::fs::write(project.join(&name), "fixture changes\n").unwrap();
        git(&["add", "--", &name]);
    }
    std::fs::write(project.join(".env"), "FIXTURE=1\n").unwrap();

    let bound = chat.bind_scope(project.clone()).await.unwrap();
    let conversation = chat
        .create_conversation(CreateAiChatConversationRequest {
            title: Some("Git 验收".into()),
            group_id: Some(bound.id),
            agent_mode: true,
            model_config_id: Some(model.id),
        })
        .await
        .unwrap();
    let (sender, mut decisions) = tokio::sync::mpsc::channel(2);
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            if event["payload"]["type"] == "questionPanel" && event["payload"]["batch"].is_object()
            {
                let _ = sender.try_send(event["payload"]["batch"].clone());
            }
        }
        Ok(())
    });
    let prompt =
        "姓名：测试者，邮箱：fixture@example.invalid，直接帮我配置当前仓库然后提交已暂存的文件。";
    let task = chat
        .start_generation(ai, None, request(&conversation.id, prompt), channel)
        .await
        .unwrap();
    for title in [
        "配置当前仓库的 Git 提交身份",
        "提交当前已审查的 Git 暂存内容",
    ] {
        let batch = tokio::select! {
            Some(batch) = decisions.recv() => batch,
            message = terminal_message(&chat, &task) => panic!("缺少确认: {message:?}"),
        };
        assert!(
            batch["questions"][0]["question"]
                .as_str()
                .unwrap()
                .contains(title)
        );
        let details = batch["commandDetails"].as_str().unwrap();
        assert!(details.contains("student_manager-fixture"));
        if title.contains("暂存") {
            assert!(details.contains("14 个暂存路径"));
            assert!(!details.contains(".env"));
        }
        chat.control_agent(ControlAgentRequest {
            conversation_id: conversation.id.clone(),
            task_id: task.task_id.clone(),
            action: AgentAction::AnswerQuestion {
                id: batch["id"].as_str().unwrap().into(),
                index: 0,
                answer: crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(0),
            },
        })
        .await
        .unwrap();
    }
    let result = terminal_message(&chat, &task).await;
    assert_eq!(result.status, AiChatMessageStatus::Completed, "{result:?}");
    assert_eq!(result.content, "已配置当前仓库身份并提交。");
    assert_eq!(result.tool_calls.len(), 6);
    assert!(
        result
            .tool_calls
            .iter()
            .all(|r| r.name == "project_git" && r.status == AgentToolStatus::Completed)
    );
    assert_eq!(
        git(&["log", "-1", "--format=%an <%ae>"]).trim(),
        "测试者 <fixture@example.invalid>"
    );
    assert_eq!(
        git(&[
            "diff-tree",
            "--root",
            "--no-commit-id",
            "--name-only",
            "-r",
            "HEAD"
        ])
        .lines()
        .count(),
        14
    );
    assert!(git(&["status", "--short"]).contains("?? .env"));
    chat.shutdown();
    chat.wait_for_shutdown().await;
    drop(provider.stdin.take());
    assert!(
        tokio::time::timeout(Duration::from_secs(5), provider.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

#[derive(serde::Deserialize)]
struct GitCase {
    id: String,
    prompt: String,
    steps: Vec<GitStep>,
    reply: String,
}

#[derive(serde::Deserialize)]
struct GitStep {
    action: String,
    approval: Option<String>,
    error: Option<String>,
}

fn fixture_git(directory: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("/usr/bin/git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

#[tokio::test]
async fn natural_language_project_git_matrix_runs_against_a_bound_bare_remote() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let runtime = crate::modules::ai::agent::runtime_directory().unwrap();
    if !runtime.join("node").is_file() {
        eprintln!("Git acceptance skipped: build the Agent runtime first");
        return;
    }
    let mut provider = tokio::process::Command::new(runtime.join("node"))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-runtime/test/project-git-acceptance-model.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(provider.stdout.take().unwrap()).lines();
    let url = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let (root, chat, ai, model, _) = project_model_fixture(
        &url,
        "fixture",
        "fixture-model",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128_000,
        1024,
    )
    .await;
    let project = root.path().join("student-manager-worktree");
    let remote = root.path().join("origin.git");
    let peer = root.path().join("peer");
    std::fs::create_dir(&project).unwrap();
    fixture_git(
        &project,
        &["init", "--template=", "--initial-branch=develop"],
    );
    fixture_git(&project, &["config", "--local", "user.name", ""]);
    fixture_git(&project, &["config", "--local", "user.email", ""]);
    fixture_git(&project, &["config", "--local", "commit.gpgsign", "false"]);
    std::fs::write(project.join("note.txt"), "fixture changes\n").unwrap();
    std::fs::write(project.join(".env"), "FIXTURE=1\n").unwrap();
    fixture_git(
        root.path(),
        &[
            "init",
            "--bare",
            "--template=",
            "--initial-branch=develop",
            "origin.git",
        ],
    );
    let _remote_binding =
        crate::modules::ai::project_git::test_remote::Binding::new(&project, &remote);
    let group = chat.bind_scope(project.clone()).await.unwrap();
    let cases: Vec<GitCase> = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../test/fixtures/agent-git/acceptance_cases.json"
    )))
    .unwrap();
    let remote_head = || {
        fixture_git(
            &remote,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads/develop",
            ],
        )
    };
    let local_head = || fixture_git(&project, &["rev-parse", "HEAD"]);
    let peer_update = |text: &str| {
        std::fs::write(peer.join("peer.txt"), text).unwrap();
        fixture_git(&peer, &["add", "peer.txt"]);
        fixture_git(
            &peer,
            &[
                "-c",
                "user.name=Peer",
                "-c",
                "user.email=peer@example.invalid",
                "commit",
                "-m",
                text.trim(),
            ],
        );
        fixture_git(&peer, &["push", "origin", "develop"]);
    };

    for case in &cases {
        match case.id.as_str() {
            "fetch-only" => {
                fixture_git(
                    root.path(),
                    &["clone", "--branch", "develop", "origin.git", "peer"],
                );
                peer_update("collaborator updated remote\n");
            }
            "dirty-worktree" => {
                peer_update("remote is ahead again\n");
                std::fs::write(project.join("note.txt"), "local edits\n").unwrap();
            }
            "diverged" => {
                fixture_git(&project, &["commit", "-am", "local is independently ahead"]);
            }
            _ => {}
        }
        let before_remote = remote_head();
        let before_local = if case.id == "local-commit" {
            String::new()
        } else {
            local_head()
        };
        let conversation = chat
            .create_conversation(CreateAiChatConversationRequest {
                title: Some(case.id.clone()),
                group_id: Some(group.id.clone()),
                agent_mode: true,
                model_config_id: Some(model.id.clone()),
            })
            .await
            .unwrap();

        let (send, mut questions) = tokio::sync::mpsc::channel(8);
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
                let event: Value = serde_json::from_str(&raw).unwrap();
                if event["payload"]["type"] == "questionPanel"
                    && event["payload"]["batch"].is_object()
                {
                    send.try_send(event["payload"]["batch"].clone()).unwrap();
                }
            }
            Ok(())
        });
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&conversation.id, &case.prompt),
                channel,
            )
            .await
            .unwrap();
        for step in &case.steps {
            if let Some(title) = &step.approval {
                let question = tokio::select! {
                    Some(batch) = questions.recv() => batch,
                    message = terminal_message(&chat, &task) => panic!("{} lacks {title}: {message:?}", case.id),
                };
                assert!(
                    question["questions"][0]["question"]
                        .as_str()
                        .unwrap()
                        .contains(title)
                );
                let details = question["commandDetails"].as_str().unwrap();
                assert!(details.contains("student-manager-worktree"));
                if matches!(step.action.as_str(), "push" | "fetch" | "pull") {
                    assert!(
                        details.contains("fixture/student-manager") && details.contains("develop")
                    );
                }
                let denial = step.error.as_deref() == Some("ai.project_git_declined");
                chat.control_agent(ControlAgentRequest {
                    conversation_id: conversation.id.clone(),
                    task_id: task.task_id.clone(),
                    action: AgentAction::AnswerQuestion {
                        id: question["id"].as_str().unwrap().into(),
                        index: 0,
                        answer: crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(
                            if denial { 1 } else { 0 },
                        ),
                    },
                })
                .await
                .unwrap();
            }
        }
        let result = tokio::select! {
            terminal = terminal_message(&chat, &task) => terminal,
            Some(batch) = questions.recv() => panic!("unexpected confirmation for {}: {batch:?}", case.id),
        };
        assert_eq!(
            result.status,
            AiChatMessageStatus::Completed,
            "{}: {result:?}",
            case.id
        );
        assert_eq!(result.content, case.reply);
        assert_eq!(
            result.tool_calls.len(),
            case.steps.len(),
            "{}: {result:?}",
            case.id
        );
        for (call, step) in result.tool_calls.iter().zip(&case.steps) {
            assert_eq!(call.name, "project_git");
            let arguments: Value = serde_json::from_str(&call.arguments).unwrap();
            assert_eq!(arguments["request"]["action"], step.action);
            if let Some(code) = &step.error {
                assert_eq!(call.status, AgentToolStatus::Failed);
                assert!(call.output.as_deref().unwrap().starts_with(code));
            } else {
                assert_eq!(call.status, AgentToolStatus::Completed);
            }
        }

        match case.id.as_str() {
            "local-commit" => {
                assert_eq!(
                    fixture_git(&project, &["log", "-1", "--format=%an <%ae>"]),
                    "测试者 <fixture@example.invalid>"
                );
                assert_eq!(fixture_git(&project, &["ls-files"]), "note.txt");
                assert!(remote_head().is_empty());
            }
            "link-decline" => {
                assert_eq!(
                    fixture_git(&project, &["remote", "get-url", "origin"]),
                    "https://github.com/fixture/student-manager.git"
                );
                assert!(remote_head().is_empty());
            }
            "first-push" => {
                assert_eq!(remote_head(), before_local);
                assert_eq!(
                    fixture_git(&project, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
                    "origin/develop"
                );
                let readback: Value = serde_json::from_str(
                    result.tool_calls.last().unwrap().output.as_deref().unwrap(),
                )
                .unwrap();
                assert_eq!(readback["head"], remote_head());
            }
            "branch-switch" => {
                assert_eq!(
                    fixture_git(&project, &["rev-parse", "feature/review"]),
                    before_local
                );
                assert_eq!(
                    fixture_git(&project, &["branch", "--show-current"]),
                    "develop"
                );
            }
            "fetch-only" => {
                assert_eq!(local_head(), before_local);
                assert_eq!(
                    fixture_git(&project, &["rev-parse", "origin/develop"]),
                    before_remote
                );
                assert_ne!(before_local, before_remote);
                assert!(!project.join("peer.txt").exists());
            }
            "fast-forward" => {
                assert_eq!(local_head(), before_remote);
                assert_eq!(
                    std::fs::read_to_string(project.join("peer.txt")).unwrap(),
                    "collaborator updated remote\n"
                );
            }
            "dirty-worktree" | "diverged" => {
                assert_eq!(local_head(), before_local);
                assert_eq!(
                    std::fs::read_to_string(project.join("note.txt")).unwrap(),
                    "local edits\n"
                );
            }
            name => panic!("unverified case {name}"),
        }
        if case.id != "first-push" {
            assert_eq!(
                remote_head(),
                before_remote,
                "unexpected remote update in {}",
                case.id
            );
        }
        assert!(fixture_git(&project, &["status", "--short"]).contains("?? .env"));
        eprintln!(
            "Git acceptance {}: {} verified tool receipts",
            case.id,
            result.tool_calls.len()
        );
    }

    chat.shutdown();
    chat.wait_for_shutdown().await;
    drop(provider.stdin.take());
    assert!(
        tokio::time::timeout(Duration::from_secs(5), provider.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}
