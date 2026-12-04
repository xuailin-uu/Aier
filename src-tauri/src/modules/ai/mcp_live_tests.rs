use super::*;
use crate::infrastructure::mcp_plugin_repository::McpPluginRepository;
use crate::modules::mcp_market::McpMarketService;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};

/// Only the model is scripted. The catalogs, installer, database, transport,
/// tool schemas, tool replies and Agent journal all use the desktop path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Windows live MCP catalogs, pinned npm packages and public HTTPS servers"]
async fn live_mcp_install_and_call_same_turn() {
    let mut provider = tokio::process::Command::new("node.exe")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-runtime/test/mcp-live-model.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(provider.stdout.take().unwrap()).lines();
    let url = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    let (root, mut chat, ai, model, _) = project_model_fixture(
        &url,
        "fixture",
        "fixture",
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
        128000,
        2048,
    )
    .await;
    let db = Persistence::for_test(
        &root.path().join("plugins.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let slots = Arc::new(Semaphore::new(4));
    let tasks = TaskRegistry::default();
    let catalog = McpMarketService::new(tasks.clone(), slots.clone(), root.path()).unwrap();
    let plugins = McpPluginService::new(
        McpPluginRepository::from_persistence(&db, slots),
        tasks,
        root.path(),
    )
    .unwrap();
    Arc::get_mut(&mut chat.inner).unwrap().mcp_plugins = Some(plugins.clone());
    chat = chat.with_mcp_catalog(catalog.clone());
    let conv = conversation(&chat, true, &model.id).await;
    let prompt = "Search, install, configure, connect and verify the requested public MCP services in this turn.";
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, prompt),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(1800), async {
        loop {
            let message = chat.message(&task.assistant_message_id).await.unwrap();
            if message.status != AiChatMessageStatus::Streaming {
                break message;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    plugins.shutdown();
    catalog.shutdown();
    tokio::time::timeout(Duration::from_secs(15), async {
        plugins.wait_for_shutdown().await;
        catalog.wait_for_shutdown().await;
        db.close().await;
    })
    .await
    .unwrap();
    drop(provider.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(10), provider.wait())
        .await
        .unwrap()
        .unwrap();
    let message = message.unwrap();
    eprintln!(
        "Agent receipts: {}, status {:?}, failure {:?} {:?}",
        message.tool_calls.len(),
        message.status,
        message.agent_failure_code,
        message.agent_failure_message
    );
    assert!(status.success());
    assert_eq!(message.status, AiChatMessageStatus::Completed);
    assert_eq!(message.content, "MCP matrix verified");
    assert!(!message.tool_calls.is_empty());
    assert!(message.tool_calls.iter().all(|c| matches!(
        c.name.as_str(),
        "manage_mcp" | "read_evidence"
    ) && c.status == AgentToolStatus::Completed));
    drop(chat);
    drop(plugins);
    drop(catalog);
    root.close().unwrap();
}
