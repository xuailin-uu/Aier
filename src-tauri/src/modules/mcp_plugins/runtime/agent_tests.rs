use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Semaphore;

use super::agent::*;
use super::*;

struct Fixture {
    requests: mpsc::Sender<agent::ToolRequest>,
    ready: tokio::sync::oneshot::Receiver<AppResult<AgentReady>>,
    calls: Arc<AtomicUsize>,
    cancellation: CancellationToken,
    owner: tokio::task::JoinHandle<AppResult<Option<McpPluginTestResult>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new(tools: Vec<serde_json::Value>, result: serde_json::Value) -> Self {
        Self::with_pages(tools, result, 0).await
    }

    async fn with_pages(
        tools: Vec<serde_json::Value>,
        result: serde_json::Value,
        empty_pages: usize,
    ) -> Self {
        let (client, server) = tokio::io::duplex(128 * 1024);
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let server = tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(server);
            let mut lines = BufReader::new(read).lines();
            while let Some(line) = lines.next_line().await.expect("fixture input") {
                let request: serde_json::Value = serde_json::from_str(&line).expect("JSON request");
                let Some(id) = request.get("id") else {
                    continue;
                };
                let payload = match request["method"].as_str().expect("method") {
                    "initialize" => {
                        json!({"protocolVersion": "2025-03-26", "capabilities": {"tools": {}},
                                           "serverInfo": {"name": "fixture", "version": "1"}})
                    }
                    "ping" => json!({}),
                    "tools/list" => {
                        let page = request["params"]["cursor"].as_str()
                            .map(|cursor| cursor.parse::<usize>().expect("numeric fixture cursor"))
                            .unwrap_or(0);
                        if page < empty_pages {
                            json!({"tools": [], "nextCursor": (page + 1).to_string()})
                        } else {
                            assert_eq!(page, empty_pages);
                            json!({"tools": tools})
                        }
                    }
                    "tools/call" => {
                        observed.fetch_add(1, Ordering::SeqCst);
                        if request["params"]["name"] == "slow" {
                            tokio::time::sleep(Duration::from_millis(180)).await;
                        }
                        result.clone()
                    }
                    _ => panic!("Unexpected fixture method"),
                };
                let mut response =
                    serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id, "result": payload}))
                        .unwrap();
                response.push(b'\n');
                if write.write_all(&response).await.is_err() {
                    break;
                }
            }
        });
        let cancellation = CancellationToken::new();
        let service = ().serve_with_ct(client, cancellation.clone()).await.expect("MCP handshake");
        let (ready, receiver) = tokio::sync::oneshot::channel();
        let (requests, request_rx) = mpsc::channel(1);
        let token = cancellation.clone();
        let owner = tokio::spawn(async move {
            agent::operate_and_close(
                service,
                &token,
                agent::SessionOperation::Agent(agent::AgentChannels {
                    ready,
                    requests: request_rx,
                    blocking_slots: Arc::new(Semaphore::new(4)),
                    secrets: vec![
                        zeroize::Zeroizing::new("fixture-secret".into()),
                        zeroize::Zeroizing::new("escaped-\"secret\\value\n".into()),
                    ],
                }),
            )
            .await
        });
        Self {
            requests,
            ready: receiver,
            calls,
            cancellation,
            owner,
            server,
        }
    }

    async fn call(&self, name: &str, arguments: serde_json::Value) -> AppResult<McpToolReply> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.requests
            .send(agent::ToolRequest {
                name: name.into(),
                arguments,
                deadline: tokio::time::Instant::now() + Duration::from_secs(3),
                reply,
            })
            .await
            .expect("request");
        tokio::time::timeout(Duration::from_secs(3), result)
            .await
            .expect("reply deadline")
            .expect("reply")
    }

    async fn close(self) {
        self.cancellation.cancel();
        assert!(
            tokio::time::timeout(Duration::from_secs(3), self.owner)
                .await
                .expect("owner released")
                .expect("owner task")
                .is_ok()
        );
        tokio::time::timeout(Duration::from_secs(3), self.server)
            .await
            .expect("transport released")
            .expect("server task");
    }
}

fn probe() -> serde_json::Value {
    json!({"name": "probe", "description": "An isolated test tool", "inputSchema": {
        "type": "object", "properties": {"value": {"type": "integer", "minimum": 1}},
        "required": ["value"], "additionalProperties": false,
    }})
}

#[tokio::test]
async fn mcp_agent_idle_disconnect_is_visible_before_the_next_turn() {
    let mut fixture = Fixture::new(vec![probe()], json!({"content": []})).await;
    let (_, peer) = (&mut fixture.ready).await.unwrap().unwrap();
    fixture.server.abort();
    let _ = fixture.server.await;
    // A closed peer lets the page discard this transport on the next acquisition.
    assert!(
        tokio::time::timeout(Duration::from_secs(3), peer.list_tools(None))
            .await
            .unwrap()
            .is_err()
    );
    assert!(peer.is_transport_closed());
    fixture.cancellation.cancel();
    fixture.owner.await.unwrap().unwrap();
}

#[tokio::test]
async fn mcp_agent_discovers_and_calls_tools_on_one_connection() {
    let mut fixture = Fixture::new(
        vec![probe()],
        json!({"content": [{"type": "text", "text": "answer-42"}]}),
    )
    .await;
    let (tools, _) = (&mut fixture.ready)
        .await
        .expect("ready")
        .expect("discovery");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "probe");
    for _ in 0..2 {
        let reply = fixture
            .call("probe", json!({"value": 21}))
            .await
            .expect("tool result");
        assert!(!reply.is_error);
        assert!(reply.output.contains("answer-42"));
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 2);
    fixture.close().await;
}

#[tokio::test]
async fn mcp_agent_catalog_crosses_the_former_count_and_schema_budgets() {
    let tools = (0..187)
        .map(|index| {
            let mut tool = probe();
            tool["name"] = json!(format!("probe_{index}"));
            tool["inputSchema"]["properties"]["value"]["description"] = json!("x".repeat(3000));
            tool
        })
        .collect::<Vec<_>>();
    assert!(serde_json::to_vec(&tools).unwrap().len() > 512 * 1024);
    let mut fixture = Fixture::new(tools, json!({"content":[{"type":"text","text":"last"}]})).await;
    let (definitions, _) = (&mut fixture.ready).await.unwrap().unwrap();
    assert_eq!(definitions.len(), 187);
    let invalid = fixture.call("probe_186", json!({"value":"bad"})).await;
    assert_eq!(invalid.err().unwrap().code, "mcp_plugin.tool_arguments_invalid");
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    let receipt = fixture.call("probe_186", json!({"value":1})).await.unwrap();
    assert!(receipt.output.contains("last"));
    fixture.close().await;
}

#[tokio::test]
async fn mcp_agent_rejects_unknown_tools_and_invalid_schema_arguments_before_dispatch() {
    let mut fixture = Fixture::new(vec![probe()], json!({"content": []})).await;
    (&mut fixture.ready).await.unwrap().unwrap();
    assert_eq!(
        fixture
            .call("unselected", json!({"value": 1}))
            .await
            .err()
            .unwrap()
            .code,
        "mcp_plugin.tool_not_allowed"
    );
    for invalid in [
        json!({}),
        json!({"value": "21"}),
        json!({"value": 0}),
        json!({"value": 21, "extra": true}),
        json!([]),
    ] {
        assert_eq!(
            fixture.call("probe", invalid).await.err().unwrap().code,
            "mcp_plugin.tool_arguments_invalid"
        );
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    fixture.close().await;
}

#[tokio::test]
async fn mcp_agent_preserves_tool_errors_and_redacts_credentials() {
    let mut fixture = Fixture::new(
        vec![probe()],
        json!({"isError": true,
        "content": [{"type": "text", "text": "fixture-secret and escaped-\"secret\\value\n were rejected"}]}),
    )
    .await;
    (&mut fixture.ready).await.unwrap().unwrap();
    let reply = fixture.call("probe", json!({"value": 1})).await.unwrap();
    assert!(reply.is_error);
    assert!(!reply.output.contains("fixture-secret"));
    assert!(!reply.output.contains("escaped-"));
    assert!(serde_json::from_str::<serde_json::Value>(&reply.output).is_ok());
    assert!(reply.output.contains("[REDACTED]"));
    fixture.close().await;
}

#[test]
fn mcp_agent_serialized_result_boundary_includes_envelope() {
    use rmcp::model::{CallToolResult, ContentBlock};
    assert_eq!(MAX_TOOL_RESULT_BYTES, 200 * 1024 * 1024);
    let make = |size| CallToolResult::success(vec![ContentBlock::text("x".repeat(size))]);
    let payload = MAX_TOOL_RESULT_BYTES - serde_json::to_vec(&make(0)).unwrap().len();
    let reply = encode_tool_reply(make(payload), &[]).unwrap();
    assert_eq!(reply.output.len(), MAX_TOOL_RESULT_BYTES);
    drop(reply);
    let error = encode_tool_reply(make(payload + 1), &[]).err().unwrap();
    assert_eq!(error.code, "mcp_plugin.tool_result_too_large");
    let secrets = [zeroize::Zeroizing::new("x".to_string())];
    let error = encode_tool_reply(make(payload / 10 + 1), &secrets)
        .err()
        .unwrap();
    assert_eq!(error.code, "mcp_plugin.tool_result_too_large");
}

#[tokio::test]
async fn mcp_agent_rejects_external_schema_references_and_duplicate_tools() {
    let mut external = probe();
    external["inputSchema"] = json!({"$ref": "http://127.0.0.1:9/schema"});
    for tools in [vec![external], vec![probe(), probe()]] {
        let mut fixture = Fixture::new(tools, json!({"content": []})).await;
        let result = (&mut fixture.ready).await.unwrap();
        assert_eq!(result.err().unwrap().code, "mcp_plugin.tool_schema_invalid");
        assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
        fixture.close().await;
    }
}

#[tokio::test]
async fn mcp_agent_checks_the_serialized_argument_boundary() {
    let mut tool = probe();
    tool["inputSchema"]["properties"]["value"] = json!({"type": "string"});
    let mut fixture = Fixture::new(vec![tool], json!({"content": []})).await;
    (&mut fixture.ready).await.unwrap().unwrap();

    let overhead = json!({"value": ""}).to_string().len();
    let max_text = MAX_TOOL_ARGUMENT_BYTES - overhead;
    let allowed = fixture
        .call("probe", json!({"value": "x".repeat(max_text)}))
        .await
        .unwrap();
    assert!(!allowed.is_error);
    let rejected = fixture
        .call("probe", json!({"value": "x".repeat(max_text + 1)}))
        .await
        .err()
        .unwrap();
    assert_eq!(rejected.code, "mcp_plugin.tool_arguments_invalid");
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    fixture.close().await;
}

#[tokio::test]
async fn mcp_agent_accepts_results_above_previous_limits() {
    for size in [16 * 1024 + 1, 10 * 1024 * 1024 + 1] {
        let empty = json!({"content": [{"type": "text", "text": ""}]});
        let overhead = serde_json::to_string(&empty).unwrap().len();
        let mut fixture = Fixture::new(
            vec![probe()],
            json!({"content": [{"type": "text", "text": "x".repeat(size - overhead)}]}),
        )
        .await;
        (&mut fixture.ready).await.unwrap().unwrap();
        let reply = fixture.call("probe", json!({"value": 1})).await.unwrap();
        assert!(!reply.is_error);
        assert_eq!(reply.output.len(), size);
        fixture.close().await;
    }
}

#[tokio::test]
async fn t11_f8_empty_page_with_cursor_continues_to_registered_tool() {
    let mut fixture = Fixture::with_pages(vec![probe()], json!({"content":[]}), 12).await;
    let (tools, _) = (&mut fixture.ready).await.unwrap().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "probe");
    assert!(
        !fixture
            .call("probe", json!({"value":1}))
            .await
            .unwrap()
            .is_error
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    fixture.close().await;
}

#[tokio::test]
async fn mcp_agent_enforces_one_dispatch_deadline_for_a_slow_service() {
    let mut fixture = Fixture::new(
        vec![json!({"name":"slow","inputSchema":{"type":"object"}})],
        json!({"content":[{"type":"text","text":"late"}]}),
    ).await;
    (&mut fixture.ready).await.unwrap().unwrap();
    let (reply, result) = tokio::sync::oneshot::channel();
    fixture.requests.send(agent::ToolRequest {
        name: "slow".into(),
        arguments: json!({}),
        deadline: tokio::time::Instant::now() + Duration::from_millis(50),
        reply,
    }).await.unwrap();
    let deadline_error = tokio::time::timeout(Duration::from_secs(2), result)
        .await.unwrap().unwrap().err().unwrap();
    assert_eq!(deadline_error.code, "mcp_plugin.tool_timeout");
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    fixture.close().await;
}
