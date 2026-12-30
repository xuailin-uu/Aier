use super::agent::*;
#[cfg(windows)]
use super::*;
#[cfg(windows)]
use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
#[cfg(windows)]
use serde_json::json;

#[test]
fn mcp_agent_selection_distinguishes_capacity_from_duplicates_and_invalid_ids() {
    assert!(validate_agent_plugin_ids(&["first".into(), "second".into()]).is_ok());
    assert!(validate_agent_plugin_ids(&["same".into(), "same".into()]).is_err());
    assert!(validate_agent_plugin_ids(&["first".into(), "second".into(), "third".into()]).is_ok());
    let ids = (0..super::MAX_AGENT_CONNECTIONS)
        .map(|index| format!("service-{index}"))
        .collect::<Vec<_>>();
    assert!(validate_agent_plugin_ids(&ids).is_ok());
    let mut too_many = ids;
    too_many.push("excess".into());
    assert!(validate_agent_plugin_ids(&too_many).is_ok());
    assert!(validate_agent_plugin_ids(&["../foreign".into()]).is_err());
}

#[cfg(windows)]
struct InstalledFixture {
    directory: tempfile::TempDir,
    persistence: Persistence,
    service: McpPluginService,
    blocking_slots: Arc<Semaphore>,
    ids: Vec<String>,
    markers: Vec<String>,
}

#[cfg(windows)]
impl InstalledFixture {
    async fn new() -> Self {
        Self::with_count(2).await
    }

    async fn with_count(count: usize) -> Self {
        let directory = tempfile::tempdir().expect("isolated app directory");
        let persistence = Persistence::for_test(
            &directory.path().join("mcp-agent.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking_slots = Arc::new(Semaphore::new(4));
        let repository =
            McpPluginRepository::from_persistence(&persistence, blocking_slots.clone());
        let service = McpPluginService::new(
            repository.clone(),
            TaskRegistry::default(),
            directory.path(),
        )
        .unwrap();
        let server = directory.path().join("verification.cjs");
        std::fs::write(
            &server,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../test/fixtures/agent-mcp.cjs"
            )),
        )
        .unwrap();
        let node = Path::new(r"C:\Program Files\nodejs\node.exe");
        assert!(
            node.is_file(),
            "Windows Node is required for the isolated MCP fixture"
        );
        let mut ids = Vec::new();
        let mut markers = Vec::new();
        for index in 0..count {
            let name = format!("verification_{index}");
            let id = uuid::Uuid::new_v4().to_string();
            let marker = format!("MCP-VERIFIED-{}", uuid::Uuid::new_v4());
            repository
                .insert(NewMcpPluginRecord {
                    id: id.clone(),
                    market_identifier: name.clone(),
                    canonical_name: name.clone(),
                    display_name: name.into(),
                    description: "Isolated Agent MCP verification service".into(),
                    icon: None,
                    source: McpPluginSource::Curated,
                    repository_url: None,
                    version: "1.0.0".into(),
                    install_kind: McpInstallKind::Mcpb,
                    transport: McpTransportKind::Stdio,
                    install_spec: StoredInstallSpec {
                        agent_timeouts: Default::default(),
                        schema_version: 1,
                        fields: vec![McpConfigField {
                            id: "marker".into(),
                            label: "Marker".into(),
                            description: None,
                            kind: McpConfigFieldKind::Text,
                            path_kind: None,
                            required: true,
                            secret: false,
                            advanced: false,
                            default_value: None,
                            placeholder: None,
                            choices: vec![],
                        }],
                        transport: McpTransportKind::Stdio,
                        oauth_supported: false,
                        launch: StoredLaunchSpec::Stdio {
                            command: node.to_string_lossy().into_owned(),
                            args: vec![
                                StoredArgument::literal(server.to_string_lossy()),
                                StoredArgument::literal("{marker}"),
                            ],
                            environment: Default::default(),
                            working_directory: None,
                            cleanup: None,
                        },
                    },
                    config: [("marker".into(), marker.clone())].into(),
                    secrets: Default::default(),
                    artifact_path: Some(directory.path().to_string_lossy().into_owned()),
                })
                .await
                .expect("install fixture record");
            ids.push(id);
            markers.push(marker);
        }
        Self {
            directory,
            persistence,
            service,
            blocking_slots,
            ids,
            markers,
        }
    }

    async fn enable_all(&self) {
        for id in &self.ids {
            let result = self
                .service
                .set_enabled(SetMcpPluginEnabledRequest {
                    owner_id: format!("fixture-enable-{id}"),
                    plugin_id: id.clone(),
                    enabled: true,
                })
                .await
                .expect("enable with real MCP handshake");
            assert!(result.summary.enabled);
            assert_eq!(result.summary.tool_count, 1);
        }
    }

    async fn close(self) {
        self.service.shutdown();
        tokio::time::timeout(Duration::from_secs(5), self.service.wait_for_shutdown())
            .await
            .expect("MCP slots released");
        assert!(self.service.0.operations.lock().is_empty());
        assert!(self.service.0.plugin_operations.lock().is_empty());
        self.persistence.close().await;
        drop(self.service);
        drop(self.persistence);
        self.directory.close().expect("isolated app files released");
    }
}

#[cfg(windows)]
fn reply_value(output: &str) -> serde_json::Value {
    let result: serde_json::Value = serde_json::from_str(output).expect("MCP result envelope");
    serde_json::from_str(result["content"][0]["text"].as_str().expect("text result"))
        .expect("verification result")
}

#[cfg(windows)]
fn assert_process_exited(pid: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: the PID came from this test's owned Node fixture. The handle grants
    // query-only access and is closed here; no unrelated process is signalled.
    if let Ok(handle) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        let mut code = 0;
        let result = unsafe { GetExitCodeProcess(handle, &mut code) };
        let _ = unsafe { CloseHandle(handle) };
        result.expect("query fixture process exit");
        assert_ne!(code, 259, "MCP fixture process survived cleanup");
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Isolated Windows Node MCP resource baseline for two and three services; no external model"]
async fn mcp_agent_windows_multiple_services_budget_and_cleanup() {
    for count in [2, 3] {
        let fixture = InstalledFixture::with_count(count).await;
        fixture.enable_all().await;
        let started = Instant::now();
        let mut session = fixture
            .service
            .open_agent_session(
                &fixture.ids,
                fixture.blocking_slots.clone(),
                &CancellationToken::new(),
            )
            .await
            .expect("multiple services connect");
        let startup_ms = started.elapsed().as_millis();
        assert_eq!(session.tools().len(), count);
        assert_eq!(
            fixture.service.0.slots.available_permits(),
            MAX_LIFECYCLE_OPERATIONS
        );
        assert_eq!(
            fixture.service.0.agent_slots.available_permits(),
            MAX_AGENT_CONNECTIONS - count
        );
        let mut pids = Vec::new();
        for (index, tool) in session.tools().iter().enumerate() {
            let reply = reply_value(
                &session
                    .call(&tool.name, json!({"value": 21}))
                    .await
                    .unwrap()
                    .output,
            );
            assert_eq!(reply["marker"], fixture.markers[index]);
            pids.push(reply["pid"].as_u64().unwrap() as u32);
        }
        // Sample only fixture-owned processes. PeakWorkingSet64 is the OS-reported
        // high-water mark; handle/thread/private-memory figures are live samples.
        let ids = pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let sample = tokio::task::spawn_blocking(move || {
            std::process::Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
                .args(["-NoProfile", "-Command", &format!(
                    "Get-Process -Id {ids} | Select-Object Id,PeakWorkingSet64,PrivateMemorySize64,HandleCount,@{{n='ThreadCount';e={{$_.Threads.Count}}}} | ConvertTo-Json -Compress"
                )]).output().expect("fixture resource sample")
        }).await.unwrap();
        assert!(sample.status.success());
        println!(
            "MCP_RESOURCE_SAMPLE count={count} startup_ms={startup_ms} processes={}",
            String::from_utf8_lossy(&sample.stdout).trim()
        );
        let cleanup_started = Instant::now();
        fixture.service.shutdown();
        tokio::time::timeout(Duration::from_secs(5), fixture.service.wait_for_shutdown())
            .await
            .expect("shutdown waits for all agent connections");
        session
            .close()
            .await
            .expect("idempotent cleanup after shutdown");
        for pid in pids {
            assert_process_exited(pid);
        }
        assert_eq!(
            fixture.service.0.agent_slots.available_permits(),
            MAX_AGENT_CONNECTIONS
        );
        println!(
            "MCP_RESOURCE_RELEASE count={count} cleanup_ms={} remaining_connections=0",
            cleanup_started.elapsed().as_millis()
        );
        fixture.close().await;
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Starts two isolated Windows Node MCP fixtures; never calls an external model"]
async fn mcp_agent_windows_lifecycle_selection_disable_and_cleanup() {
    let fixture = InstalledFixture::new().await;
    assert!(
        fixture
            .service
            .open_agent_session(
                &fixture.ids,
                fixture.blocking_slots.clone(),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    fixture.enable_all().await;
    let mut session = fixture
        .service
        .open_agent_session(
            &fixture.ids,
            fixture.blocking_slots.clone(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let tools = session.tools().to_vec();
    assert_eq!(tools.len(), 2);
    assert_ne!(
        tools[0].name, tools[1].name,
        "identical tool names from different services must be namespaced"
    );
    assert_eq!(
        session
            .call("mcp__unselected__probe", json!({"value": 21}))
            .await
            .err()
            .unwrap()
            .code,
        "mcp_plugin.tool_not_allowed"
    );
    assert_eq!(
        session
            .call(&tools[0].name, json!({"value": "invalid"}))
            .await
            .err()
            .unwrap()
            .code,
        "mcp_plugin.tool_arguments_invalid"
    );
    let first = reply_value(
        &session
            .call(&tools[0].name, json!({"value": 21}))
            .await
            .unwrap()
            .output,
    );
    let again = reply_value(
        &session
            .call(&tools[0].name, json!({"value": 22}))
            .await
            .unwrap()
            .output,
    );
    assert_eq!(first["pid"], again["pid"]);
    assert_eq!(again["calls"], 2);
    let second = reply_value(
        &session
            .call(&tools[1].name, json!({"value": 21}))
            .await
            .unwrap()
            .output,
    );
    let disabled = fixture
        .service
        .set_enabled(SetMcpPluginEnabledRequest {
            owner_id: "fixture-disable".into(),
            plugin_id: fixture.ids[0].clone(),
            enabled: false,
        })
        .await
        .unwrap();
    assert!(!disabled.summary.enabled);
    assert_eq!(
        session
            .call(&tools[0].name, json!({"value": 21}))
            .await
            .err()
            .unwrap()
            .code,
        "mcp_plugin.disabled"
    );
    assert_process_exited(first["pid"].as_u64().unwrap() as u32);
    session.close().await.unwrap();
    assert_process_exited(second["pid"].as_u64().unwrap() as u32);
    fixture.close().await;
    println!(
        "PASS MCP selection, schema validation, connection reuse, disable and process cleanup"
    );
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Explicit opt-in: calls the configured live model with isolated MCP fixtures"]
async fn mcp_agent_windows_live_model_roundtrip() {
    assert_eq!(
        std::env::var("TOOLS_DESKTOP_ALLOW_LIVE_MCP_AGENT").as_deref(),
        Ok("1"),
        "Live model tests require explicit authorization"
    );
    let values: std::collections::BTreeMap<_, _> = ["MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"]
        .into_iter()
        .map(|name| (name, zeroize::Zeroizing::new(std::env::var(name).expect("isolated live model configuration"))))
        .collect();
    verify_model_roundtrip(
        values["MODEL"].as_str(),
        values["OPENAI_BASE_URL"].as_str(),
        values["OPENAI_API_KEY"].as_str(),
    )
    .await;
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Starts an isolated local Windows stdio MCP fixture"]
async fn mcp_agent_windows_handoff_retains_only_the_running_task() {
    let fixture = InstalledFixture::with_count(1).await;
    fixture.enable_all().await;
    let page = &fixture.service;
    page.set_chat_page_plugins(fixture.ids.clone(), 1, fixture.blocking_slots.clone()).await.unwrap();
    let scope = page.for_chat_run(&fixture.ids);
    let turn = scope.page_agent_tools(&fixture.ids, &CancellationToken::new(), tokio::time::Instant::now() + Duration::from_secs(10)).await.unwrap();
    let tool = &turn.tools()[0].name;
    let first = reply_value(&turn.call(tool, json!({"value":1})).await.unwrap().output);
    let pid = first["pid"].as_u64().unwrap() as u32;
    page.set_chat_page_plugins(Vec::new(), 2, fixture.blocking_slots.clone()).await.unwrap();
    assert!(page.chat_page_plugin(&fixture.ids[0]).is_none());
    let next = reply_value(&turn.call(tool, json!({"value":2})).await.unwrap().output);
    assert_eq!(next["pid"], pid);
    assert_eq!(next["calls"], 2);
    drop(turn);
    drop(scope);
    tokio::time::timeout(Duration::from_secs(10), page.wait_for_shutdown()).await.unwrap();
    assert!(page.0.plugin_operations.lock().is_empty());
    assert_process_exited(pid);
    fixture.close().await;
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Starts isolated Windows stdio MCP services; no external model"]
async fn mcp_agent_windows_page_reuses_connections_and_releases_selection() {
    let fixture = InstalledFixture::new().await;
    fixture.enable_all().await;
    let sync = |ids: Vec<String>, rev| {
        fixture
            .service
            .set_chat_page_plugins(ids, rev, fixture.blocking_slots.clone())
    };
    let turn_cancel = CancellationToken::new();
    let acquire = |ids| {
        fixture.service.page_agent_tools(
            ids,
            &turn_cancel,
            tokio::time::Instant::now() + Duration::from_secs(10),
        )
    };
    sync(fixture.ids.clone(), 1).await.unwrap();
    assert_eq!(
        fixture.service.0.plugin_operations.lock().len(),
        2,
        "page connects before the first turn"
    );
    let first = acquire(&fixture.ids).await.unwrap();
    let probe = |reply: McpToolReply| reply_value(&reply.output);
    let first_pid = probe(
        first
            .call(&first.tools()[0].name, json!({"value": 1}))
            .await
            .unwrap(),
    )["pid"]
        .as_u64()
        .unwrap() as u32;
    let second_tool = first.tools()[1].name.clone();
    let second_pid = probe(first.call(&second_tool, json!({"value": 2})).await.unwrap())["pid"]
        .as_u64()
        .unwrap() as u32;
    drop(first);

    sync(vec![fixture.ids[0].clone()], 3).await.unwrap();
    sync(fixture.ids.clone(), 2).await.unwrap();
    assert_process_exited(second_pid);
    assert!(acquire(&fixture.ids[1..]).await.is_err());
    let next = acquire(&fixture.ids[..1]).await.unwrap();
    assert!(next.call(&second_tool, json!({"value": 3})).await.is_err());
    let reply = probe(
        next.call(&next.tools()[0].name, json!({"value": 4}))
            .await
            .unwrap(),
    );
    assert_eq!(reply["pid"], first_pid);
    assert_eq!(reply["calls"], 2);

    sync(Vec::new(), 4).await.unwrap();
    assert_process_exited(first_pid);
    assert!(
        next.call(&next.tools()[0].name, json!({"value": 5}))
            .await
            .is_err()
    );
    assert!(fixture.service.0.plugin_operations.lock().is_empty());
    fixture.close().await;
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Starts isolated Windows stdio MCP services; no external model"]
async fn mcp_agent_windows_page_reopen_settings_and_shutdown() {
    let fixture = InstalledFixture::with_count(1).await;
    fixture.enable_all().await;
    let id = &fixture.ids[0];
    let sync = |ids, rev| {
        fixture
            .service
            .set_chat_page_plugins(ids, rev, fixture.blocking_slots.clone())
    };
    sync(fixture.ids.clone(), 1).await.unwrap();
    let token = CancellationToken::new();
    let get_pid = || async {
        let turn = fixture
            .service
            .page_agent_tools(
                &fixture.ids,
                &token,
                tokio::time::Instant::now() + Duration::from_secs(5),
            )
            .await
            .unwrap();
        let reply = turn
            .call(&turn.tools()[0].name, json!({"value": 1}))
            .await
            .unwrap();
        reply_value(&reply.output)["pid"].as_u64().unwrap() as u32
    };
    let original = get_pid().await;
    let (close, reopen) = tokio::join!(biased; sync(Vec::new(), 2), sync(fixture.ids.clone(), 3));
    close.unwrap();
    reopen.unwrap();
    assert_process_exited(original);
    let reopened = get_pid().await;
    fixture
        .service
        .test_connection(McpPluginOperationRequest {
            owner_id: "page-settings-check".into(),
            plugin_id: id.clone(),
        })
        .await
        .unwrap();
    assert_process_exited(reopened);
    let restored = get_pid().await;
    fixture.close().await;
    assert_process_exited(restored);
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Local HTTP model, two installed Windows MCP fixtures and the packaged runtime"]
async fn mcp_agent_windows_local_model_roundtrip() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut model = tokio::process::Command::new(r"C:\Program Files\nodejs\node.exe")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-runtime/test/mcp-model-fixture.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .spawn()
        .expect("start isolated local model");
    let pid = model.id().unwrap();
    let mut lines = BufReader::new(model.stdout.take().unwrap()).lines();
    let base = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("local model starts")
        .unwrap()
        .unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    verify_model_roundtrip("fixture", &base, "fixture").await;
    let fixture = InstalledFixture::new().await;
    fixture.enable_all().await;
    fixture
        .service
        .set_chat_page_plugins(fixture.ids.clone(), 1, fixture.blocking_slots.clone())
        .await
        .unwrap();
    let message = crate::modules::ai::chat::agent_tests::project_mcp_roundtrip(
        &base,
        fixture.service.clone(),
        fixture.ids.clone(),
    )
    .await;
    fixture
        .service
        .set_chat_page_plugins(Vec::new(), 2, fixture.blocking_slots.clone())
        .await
        .unwrap();
    assert!(message.content.contains("project fixture"), "{message:?}");
    for marker in &fixture.markers {
        assert!(
            message.content.contains(&format!("{marker}=42")),
            "{message:?}"
        );
        let reply = message
            .tool_calls
            .iter()
            .filter(|call| is_verification_probe(call))
            .filter_map(|call| call.output.as_deref())
            .map(reply_value)
            .find(|reply| reply["marker"] == *marker)
            .expect("expected service receipt");
        assert_eq!(reply["calls"], 1);
        assert_process_exited(reply["pid"].as_u64().unwrap() as u32);
    }
    fixture.close().await;
    drop(model.stdin.take());
    assert!(
        tokio::time::timeout(Duration::from_secs(5), model.wait())
            .await
            .expect("local model exits")
            .unwrap()
            .success()
    );
    assert_process_exited(pid);
}

#[cfg(windows)]
fn is_verification_probe(call: &crate::modules::ai::agent::AgentToolCall) -> bool {
    call.mcp_tool
        .as_ref()
        .is_some_and(|tool| tool.tool_name == "verification_probe")
}

#[cfg(windows)]
async fn verify_model_roundtrip(model: &str, base_url: &str, key: &str) {
    let fixture = InstalledFixture::new().await;
    fixture.enable_all().await;
    let cancellation = CancellationToken::new();
    let (chat, active) = crate::modules::ai::chat::agent_tests::mcp_runtime_test_context(
        &fixture.persistence,
        fixture.directory.path(),
        fixture.blocking_slots.clone(),
        cancellation.clone(),
    );
    let started = Instant::now();
    let mut session = fixture
        .service
        .open_agent_session(&fixture.ids, fixture.blocking_slots.clone(), &cancellation)
        .await
        .unwrap();
    let config = json!({
        "model": model, "baseUrl": base_url,
        "apiKey": key, "format": "chatCompletions",
        "contextLimit": 128000, "parameters": {"max_tokens": 1024}, "mcpTools": session.tools(),
        "messages": [{"role": "user", "content": "这是隔离的 MCP 接入测试。请分别调用 verification_a 和 verification_b 服务的 verification_probe 工具，参数 value=21。必须实际调用两个服务，最后逐字列出两个工具返回的 marker 和数值，不要猜测 marker。"}],
    });
    let encoded = zeroize::Zeroizing::new(serde_json::to_string(&config).unwrap());
    drop(config);
    let (_control, receiver) = tokio::sync::watch::channel(false);
    let mut calls = Vec::new();
    let result = crate::modules::ai::agent::stream(
        encoded,
        &cancellation,
        receiver,
        crate::modules::ai::agent::RuntimeLaunch::mcp_fixture(
            (&chat, &active),
            fixture.blocking_slots.clone(),
            &session,
        ),
        |_| Ok(()),
        |event| {
            if let crate::modules::ai::agent::AgentEvent::Tool { call, .. } = event {
                calls.push(call);
            }
            Ok(())
        },
    )
    .await;
    session
        .close()
        .await
        .expect("MCP cleanup after model calls");
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let reaped_ms = started.elapsed().as_secs_f64() * 1000.;
    let completed: Vec<_> = calls
        .iter()
        .filter(|call| {
            call.status == crate::modules::ai::agent::AgentToolStatus::Completed
                && is_verification_probe(call)
        })
        .collect();
    let (text, _) = result.expect("Agent must complete after MCP calls");
    assert!(
        completed.len() >= 2,
        "Both selected MCP services must be called"
    );
    if model == "fixture" {
        assert_eq!(completed.len(), 2, "Each local probe must run once");
    }
    for marker in &fixture.markers {
        assert!(
            text.contains(marker),
            "Final answer must contain the marker obtained only from MCP"
        );
        assert!(completed.iter().any(|call| {
            call.output
                .as_deref()
                .is_some_and(|output| reply_value(output)["marker"] == *marker)
        }));
    }
    for call in completed {
        let output = reply_value(call.output.as_deref().unwrap());
        assert_eq!(output["value"], 42);
        if model == "fixture" {
            assert_eq!(output["calls"], 1);
        }
        assert_process_exited(output["pid"].as_u64().unwrap() as u32);
    }
    fixture.close().await;
    println!(
        "MCP_MODEL_ROUNDTRIP reaped_ms={reaped_ms} tools={}",
        calls.len() / 2
    );
}

#[cfg(windows)]
#[tokio::test]
async fn mcp_agent_management_plan_handoff_is_scoped_and_manual_list_is_shared() {
    let fixture = InstalledFixture::new().await;
    let mut manager = fixture
        .service
        .agent_manager("first", fixture.blocking_slots.clone(), None);
    let cancel = CancellationToken::new();
    let list = manager
        .call(json!({"action":"list"}), &cancel)
        .await
        .unwrap();
    assert!(list.output.contains(&fixture.ids[0]));
    let plan = manager.call(json!({"action":"prepare", "target":{"direct":{"displayName":"Independent service",
        "config":{"type":"remote","transport":"streamableHttp","url":"https://example.invalid/mcp","headerNames":["Authorization"]}}}}), &cancel).await.unwrap();
    let plan: serde_json::Value = serde_json::from_str(&plan.output).unwrap();
    let pending = fixture.service.pending_agent_plans();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].plan_id, plan["planId"]);
    assert_eq!(pending[0].source, McpPluginSource::Direct);
    let install = json!({"action":"install","planId":plan["planId"],"optionId":"manual-remote"});
    let mut foreign = fixture
        .service
        .agent_manager("second", fixture.blocking_slots.clone(), None);
    assert!(foreign.call(install.clone(), &cancel).await.is_err());
    assert!(manager.call(install, &cancel).await.is_err()); // Requires the trusted credential form.
    assert!(
        manager
            .call(
                json!({"action":"connect","pluginId":fixture.ids[0]}),
                &cancel
            )
            .await
            .is_err()
    );
    assert_eq!(fixture.service.0.repository.count().await.unwrap(), 2);
    // .invalid is reserved. The real installer must persist the disabled plugin even when
    // the test handshake cannot reach a server. This never contacts a production service.
    let plan = manager.call(json!({"action":"prepare","target":{"direct":{"displayName":"Offline fixture",
        "config":{"type":"remote","transport":"streamableHttp","url":"https://offline.invalid/mcp","headerNames":[]}}}}), &cancel).await.unwrap();
    let plan: serde_json::Value = serde_json::from_str(&plan.output).unwrap();
    let installed = manager
        .call(
            json!({"action":"install","planId":plan["planId"],"optionId":"manual-remote"}),
            &cancel,
        )
        .await
        .unwrap();
    let installed: serde_json::Value = serde_json::from_str(&installed.output).unwrap();
    let saved = fixture
        .service
        .get(McpPluginIdRequest {
            plugin_id: installed["pluginId"].as_str().unwrap().into(),
        })
        .await
        .unwrap();
    assert_eq!(saved.summary.source, McpPluginSource::Direct);
    assert!(!saved.summary.enabled);
    assert!(saved.market_detail_identifier.is_none());
    fixture.enable_all().await;
    let connect = json!({"action":"connect","pluginId":fixture.ids[0]});
    let (id, _) = manager.connection_consent(&connect).await.unwrap().unwrap();
    manager.approve_connection(id);
    let connected = manager.call(connect, &cancel).await.unwrap();
    let tools: serde_json::Value = serde_json::from_str(&connected.output).unwrap();
    let alias = &tools["tools"][0]["name"];
    let schema = manager
        .call(json!({"action":"describe","tool":alias}), &cancel)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&schema.output).unwrap(),
        tools["tools"][0]
    );
    assert!(
        manager
            .call(json!({"action":"describe","tool":"unknown"}), &cancel)
            .await
            .is_err()
    );
    let reply = manager
        .call(
            json!({"action":"call","tool": tools["tools"][0]["name"], "arguments":{"value":21}}),
            &cancel,
        )
        .await
        .unwrap();
    let reply = reply_value(&reply.output);
    assert_eq!(reply["marker"], fixture.markers[0]);
    let pid = reply["pid"].as_u64().unwrap() as u32;
    let changed = manager
        .call(
            json!({"action":"setEnabled","pluginId":fixture.ids[0], "enabled":false}),
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&changed.output).unwrap()["enabled"],
        false
    );
    assert!(
        !fixture
            .service
            .get(McpPluginIdRequest {
                plugin_id: fixture.ids[0].clone()
            })
            .await
            .unwrap()
            .summary
            .enabled
    );
    assert_process_exited(pid);
    cancel.cancel();
    assert!(
        manager
            .call(json!({"action":"list"}), &cancel)
            .await
            .is_err()
    );
    manager.close().await.unwrap();
    drop(manager);
    drop(foreign);
    fixture.close().await;
}

#[cfg(windows)]
#[tokio::test]
async fn chat_page_skips_disabled_and_broken_stdio_without_losing_healthy_tools() {
    let fixture = InstalledFixture::new().await;
    let service = &fixture.service;
    let sync = |ids, revision| {
        service.set_chat_page_plugins(ids, revision, fixture.blocking_slots.clone())
    };
    sync(fixture.ids.clone(), 1).await.unwrap();
    assert!(service.0.plugin_operations.lock().is_empty());

    fixture.enable_all().await;
    sync(fixture.ids[..1].to_vec(), 2).await.unwrap();
    // The first server is running. Only subsequent launches fail the handshake.
    std::fs::write(
        fixture.directory.path().join("verification.cjs"),
        "process.exit(1)",
    )
    .unwrap();
    sync(fixture.ids.clone(), 3).await.unwrap();
    let mut skipped = Vec::new();
    let turn = service
        .collect_page_tools(
            &fixture.ids,
            &CancellationToken::new(),
            tokio::time::Instant::now() + Duration::from_secs(10),
            Some(&mut skipped),
        )
        .await
        .unwrap();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].0, fixture.ids[1]);
    assert_eq!(turn.tools().len(), 1);
    let reply = turn
        .call(&turn.tools()[0].name, json!({"value": 2}))
        .await
        .unwrap();
    assert_eq!(reply_value(&reply.output)["marker"], fixture.markers[0]);
    drop(turn);
    sync(Vec::new(), 4).await.unwrap();
    fixture.close().await;
}

#[cfg(windows)]
#[tokio::test]
async fn failed_selection_keeps_healthy_tools_available_to_the_turn() {
    let fixture = InstalledFixture::with_count(1).await;
    let mut manager = fixture
        .service
        .agent_manager("repair", fixture.blocking_slots.clone(), None);
    let cancel = CancellationToken::new();
    let id = &fixture.ids[0];
    let request = json!({"action":"inspect","pluginId":id});
    let before = manager.call(request.clone(), &cancel).await.unwrap();
    let before: serde_json::Value = serde_json::from_str(&before.output).unwrap();
    assert_eq!(before["values"]["marker"], fixture.markers[0]);
    manager
        .call(
            json!({"action":"configure","pluginId":id,"values":{"marker":"configured"}}),
            &cancel,
        )
        .await
        .unwrap();
    let after = manager.call(request, &cancel).await.unwrap();
    let after: serde_json::Value = serde_json::from_str(&after.output).unwrap();
    assert_eq!(after["values"]["marker"], "configured");
    fixture.enable_all().await;
    fixture
        .service
        .set_chat_page_plugins(fixture.ids.clone(), 1, fixture.blocking_slots.clone())
        .await
        .unwrap();
    let ids = vec!["missing".to_owned(), fixture.ids[0].clone()];
    let mut failures = Vec::new();
    let turn = fixture
        .service
        .collect_page_tools(
            &ids,
            &CancellationToken::new(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            Some(&mut failures),
        )
        .await
        .unwrap();
    assert_eq!(
        failures,
        [("missing".into(), "mcp_plugin.tool_not_allowed".into())]
    );
    assert_eq!(turn.tools().len(), 1);
    let reply = turn
        .call(&turn.tools()[0].name, json!({"value": 2}))
        .await
        .unwrap();
    assert_eq!(reply_value(&reply.output)["marker"], "configured");
    drop(turn);
    fixture
        .service
        .set_chat_page_plugins(Vec::new(), 2, fixture.blocking_slots.clone())
        .await
        .unwrap();
    fixture.close().await;
}
