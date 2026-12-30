use super::*;
use crate::modules::ai::{
    chat::agent_tests::{fixture, mock_provider},
    team::PageReview,
};
use sha2::{Digest, Sha256};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "uses the bundled runtime, isolated WSL and a local provider fixture"]
async fn reviewer_runs_only_the_committed_browser_check_in_the_team_host() {
    let (base, requests, server) = mock_provider().await;
    let (tmp, chat, ai, model, _) = fixture(&base).await;
    let folder = tempfile::tempdir_in(tmp.path()).unwrap();
    let html = r#"<html><title>Review</title><button onclick="document.querySelector('h1').textContent='After'">Save</button><h1>Before</h1></html>"#;
    let file = folder.path().join("index.html");
    std::fs::write(&file, html).unwrap();
    let project = uuid::Uuid::new_v4().to_string();
    let selection = projects::Selection::open_project(folder.path()).unwrap();
    AiScopeRepository(chat.pool().unwrap())
        .save_project(
            &project,
            "检查",
            Some(&selection.path),
            Some(&selection.identity),
            None,
            false,
        )
        .await
        .unwrap();
    drop(selection);
    let run = uuid::Uuid::new_v4().to_string();
    let mut input = tests::request(&run, &model.id, false);
    input.read_only = true;
    input.prompt = "TEAM_WEB_HANDOFF".into();
    input.project_id = Some(project);
    input.page_review = Some(PageReview {
        checks: vec![],
        files: std::collections::BTreeMap::from([(
            "/project/index.html".into(),
            format!("{:x}", Sha256::digest(html.as_bytes())),
        )]),
        basis: "review-id".into(),
    });
    let (updates, mut rx) = mpsc::channel(8);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let result = chat
        .run_team_agent(ai, None, input, updates, CancellationToken::new())
        .await
        .unwrap();
    drain.await.unwrap();
    server.abort();
    let _ = server.await;
    let saved = chat.team_history(&run).await.unwrap().unwrap();
    chat.shutdown();
    chat.wait_for_shutdown().await;
    assert_eq!(
        result.status,
        AiChatMessageStatus::Completed,
        "{:?}",
        result.agent_failure_message
    );
    assert_eq!(std::fs::read(file).unwrap(), html.as_bytes());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    assert_eq!(requests.lock().len(), 2);
    for request in requests.lock().iter() {
        let tools = request["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["function"]["name"] == "web_preview"));
        assert!(!tools.iter().any(|t| matches!(
            t["function"]["name"].as_str(),
            Some("project_edit" | "write_file" | "edit_file" | "execute" | "run_script")
        )));
    }
    let call = saved
        .tool_calls
        .iter()
        .find(|c| c.name == "web_preview")
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
    assert_eq!(value["status"], "passed", "{value}");
    assert_eq!(value["reviewBasis"], "review-id");
    assert_eq!(value["stepsCompleted"], 2);
    assert_eq!(value["verified"], true);
    assert_eq!(value["metrics"]["remainingTasks"], 0);
    assert_eq!(value["metrics"]["portClosed"], true);
    assert!(!value["staging"].as_bool().unwrap());
    assert!(value["screenshotSha256"].is_string());
}
