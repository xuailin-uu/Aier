use super::agent::*;
#[cfg(windows)]
use super::*;
#[cfg(windows)]
use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
#[cfg(windows)]
use serde_json::json;

#[test]
fn mcp_agent_selection_rejects_duplicates_invalid_ids_and_excess_connections() {
    assert!(validate_agent_plugin_ids(&["first".into(), "second".into()]).is_ok());
    assert!(validate_agent_plugin_ids(&["same".into(), "same".into()]).is_err());
    assert!(validate_agent_plugin_ids(&["first".into(), "second".into(), "third".into()]).is_ok());
    let ids = (0..MAX_SELECTED_MCP_PLUGINS)
        .map(|index| format!("service-{index}"))
        .collect::<Vec<_>>();
    assert!(validate_agent_plugin_ids(&ids).is_ok());
    let mut too_many = ids;
    too_many.push("excess".into());
    assert!(validate_agent_plugin_ids(&too_many).is_err());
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
                        schema_version: 1,
                        fields: Vec::new(),
                        transport: McpTransportKind::Stdio,
                        oauth_supported: false,
                        launch: StoredLaunchSpec::Stdio {
                            command: node.to_string_lossy().into_owned(),
                            args: vec![
                                StoredArgument::literal(server.to_string_lossy()),
                                StoredArgument::literal(marker.clone()),
                            ],
                            environment: Default::default(),
                            working_directory: None,
                            cleanup: None,
                        },
                    },
                    config: Default::default(),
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
    let raw = zeroize::Zeroizing::new(
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env"))
            .expect("test model configuration"),
    );
    let values: std::collections::BTreeMap<_, _> = raw
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            ["MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"]
                .contains(&key)
                .then(|| {
                    (
                        key.to_owned(),
                        zeroize::Zeroizing::new(value.trim().trim_matches(['\'', '"']).to_owned()),
                    )
                })
        })
        .collect();
    for key in ["MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"] {
        assert!(
            values.get(key).is_some_and(|value| !value.is_empty()),
            "Missing test model configuration"
        );
    }
    verify_model_roundtrip(
        values["MODEL"].as_str(),
        values["OPENAI_BASE_URL"].as_str(),
        values["OPENAI_API_KEY"].as_str(),
    )
    .await;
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
    let message = crate::modules::ai::chat::agent_tests::project_mcp_roundtrip(
        &base,
        fixture.service.clone(),
        fixture.ids.clone(),
    )
    .await;
    assert!(message.content.contains("project fixture"), "{message:?}");
    for marker in &fixture.markers {
        assert!(
            message.content.contains(&format!("{marker}=42")),
            "{message:?}"
        );
        let reply = message
            .tool_calls
            .iter()
            .filter(|call| call.name.starts_with("mcp__"))
            .filter_map(|call| call.output.as_deref())
            .map(reply_value)
            .find(|reply| reply["marker"] == *marker)
            .expect("expected service receipt");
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
async fn verify_model_roundtrip(model: &str, base_url: &str, key: &str) {
    let fixture = InstalledFixture::new().await;
    fixture.enable_all().await;
    let cancellation = CancellationToken::new();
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
        crate::modules::ai::agent::RuntimeLaunch {
            journal: None,
            blocking_slots: fixture.blocking_slots.clone(),
            project: None,
            memory: None,
            mcp_session: Some(&session),
            prepared: None,
            security_review: false,
        },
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
    let reaped_ms = started.elapsed().as_secs_f64() * 1000.;
    let completed: Vec<_> = calls
        .iter()
        .filter(|call| {
            call.status == crate::modules::ai::agent::AgentToolStatus::Completed
                && call.name.starts_with("mcp__")
        })
        .collect();
    let (text, _) = result.expect("Agent must complete after MCP calls");
    assert!(
        completed.len() >= 2,
        "Both selected MCP services must be called"
    );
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
        assert_process_exited(output["pid"].as_u64().unwrap() as u32);
    }
    fixture.close().await;
    println!(
        "MCP_MODEL_ROUNDTRIP reaped_ms={reaped_ms} tools={}",
        calls.len() / 2
    );
}
