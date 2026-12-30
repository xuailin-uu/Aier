//! Replay published registry connection definitions against isolated TLS MCP peers.
//! No public host is contacted. Both overrides are scoped to this test future.
use super::{McpPluginService, domain::*};
use crate::{
    infrastructure::{
        database::Persistence, mcp_plugin_repository::McpPluginRepository,
        protection::TestDataProtector,
    },
    tasks::TaskRegistry,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{Notify, Semaphore},
};
use tokio_rustls::TlsAcceptor;

tokio::task_local! {
    pub(super) static REGISTRY: Value;
    pub(super) static REMOTE: Peer;
}

#[derive(Clone)]
pub(super) struct Peer {
    endpoint: String,
    url: reqwest::Url,
    client: reqwest::Client,
}

impl Peer {
    pub(super) fn connect(&self, endpoint: &str) -> (reqwest::Url, reqwest::Client) {
        assert_eq!(endpoint, self.endpoint);
        (self.url.clone(), self.client.clone())
    }
}

#[derive(Default)]
struct PausedPing {
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

async fn serve(
    listener: TcpListener,
    tls: TlsAcceptor,
    name: String,
    required: Option<String>,
    legacy: bool,
    pause: Arc<PausedPing>,
) {
    let mut events = None;
    loop {
        let (socket, _) = listener.accept().await.unwrap();
        let mut pipe = tls.accept(socket).await.unwrap();
        let mut data = Vec::new();
        let mut buf = [0; 4096];
        let (head, body) = loop {
            let n = pipe.read(&mut buf).await.unwrap();
            assert!(n > 0 && data.len() < 65536);
            data.extend_from_slice(&buf[..n]);
            let Some(pos) = data.windows(4).position(|v| v == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&data[..pos]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|v| v.strip_prefix("content-length: "))
                .map_or(0, |v| v.parse::<usize>().unwrap());
            if data.len() >= pos + 4 + len {
                break (head, &data[pos + 4..]);
            }
        };
        if required
            .as_ref()
            .is_some_and(|v| !head.lines().any(|line| line == v))
        {
            pipe.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer resource_metadata=\"https://mcp.test/resource\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        } else if legacy && head.starts_with("get ") {
            pipe.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: endpoint\ndata: /messages\n\n").await.unwrap();
            events = Some(pipe);
            continue;
        } else {
            let msg: Value = serde_json::from_slice(body).unwrap();
            let result = match msg["method"].as_str().unwrap() {
                "initialize" => {
                    json!({"protocolVersion":msg["params"]["protocolVersion"],"serverInfo":{"name":name,"version":"1.0.0"},"capabilities":{"tools":{}}})
                }
                "tools/list" => {
                    json!({"tools":[{"name":"inspect","description":name,"inputSchema":{"type":"object"}}]})
                }
                "tools/call" => {
                    assert_eq!(msg["params"]["name"], "inspect");
                    json!({"content":[{"type":"text","text":format!("MCP_ROUNDTRIP_{name}")}]})
                }
                "ping" => {
                    if pause.armed.swap(false, Ordering::AcqRel) {
                        pause.entered.notify_one();
                        pause.release.notified().await;
                    }
                    json!({})
                }
                "notifications/initialized" => json!({}),
                other => panic!("unexpected MCP request {other}"),
            };
            let answer = json!({"jsonrpc":"2.0","id":msg["id"],"result":result}).to_string();
            if legacy || msg.get("id").is_none() {
                pipe.write_all(
                    b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
                if legacy && msg.get("id").is_some() {
                    events
                        .as_mut()
                        .unwrap()
                        .write_all(format!("event: message\ndata: {answer}\n\n").as_bytes())
                        .await
                        .unwrap();
                }
            } else {
                pipe.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",answer.len()).as_bytes()).await.unwrap();
            }
        }
        let _ = pipe.shutdown().await;
    }
}

async fn verify_large_selection(template: StoredInstallSpec, name: &str) {
    use crate::infrastructure::mcp_plugin_repository::NewMcpPluginRecord;
    let directory = tempfile::tempdir().unwrap();
    let persistence = Persistence::for_test(
        &directory.path().join("capacity.sqlite"), Arc::new(TestDataProtector),
    ).await;
    let slots = Arc::new(Semaphore::new(4));
    let repository = McpPluginRepository::from_persistence(&persistence, slots.clone());
    let service = McpPluginService::new(repository.clone(), TaskRegistry::default(), directory.path()).unwrap();
    let mut ids = Vec::new();
    let capability = McpPluginTestResult {
        status: McpPluginTestStatus::Healthy,
        tested_at: chrono::Utc::now().to_rfc3339(), latency_ms: 1,
        server_name: Some(name.into()), server_version: Some("1.0.0".into()),
        protocol_version: None, warning: None, error_code: None, error_message: None,
        capabilities: McpCapabilitySnapshot {
            tools: vec![McpCapabilityItem { name: "inspect".into(), description: Some(name.into()), uri: None }],
            ..Default::default()
        },
    };
    for i in 0..187 {
        let id = uuid::Uuid::new_v4().to_string();
        let key = format!("fixture-mcp-capacity-{i}");
        repository.insert(NewMcpPluginRecord {
            id: id.clone(), market_identifier: key.clone(), canonical_name: key, display_name: format!("Capacity {i}"),
            description: "Isolated capacity test".into(), icon: None, source: McpPluginSource::Curated,
            repository_url: None, version: "1.0.0".into(), install_kind: McpInstallKind::Remote,
            transport: template.transport, install_spec: template.clone(), config: BTreeMap::new(),
            secrets: BTreeMap::new(), artifact_path: None,
        }).await.unwrap();
        repository.save_test_result(&id, &capability).await.unwrap();
        repository.set_enabled(&id, true).await.unwrap();
        ids.push(id);
    }
    let cancel = tokio_util::sync::CancellationToken::new();
    let deadline = || tokio::time::Instant::now() + Duration::from_secs(10);
    service.set_chat_page_plugins(vec![ids[0].clone()], 1, slots.clone()).await.unwrap();
    let busy = service.leave_one_fixture_connection_permit();
    let borrowed = service.page_agent_tools(&ids[..1], &cancel, deadline()).await.unwrap();
    service.set_chat_page_plugins(ids.clone(), 2, slots.clone()).await.unwrap();
    let catalog = service.page_agent_tools(&ids, &cancel, deadline()).await.unwrap();
    assert_eq!(catalog.tools().len(), 187);
    assert!(catalog.model_tools().as_array().unwrap().iter().all(|tool| tool["deferred"] == true));
    let last = &catalog.tools()[186].name;
    assert_eq!(catalog.tool_schema(last).await.unwrap_err().code, "mcp_plugin.operation_busy");
    assert!(!borrowed.call(&borrowed.tools()[0].name, json!({})).await.unwrap().is_error);
    drop(borrowed);
    assert_eq!(catalog.tool_schema(last).await.unwrap()["type"], "object");
    assert!(catalog.call(last, json!({})).await.unwrap().output.contains("MCP_ROUNDTRIP_"));
    service.set_chat_page_plugins(vec![ids[0].clone()], 3, slots.clone()).await.unwrap();
    assert_eq!(catalog.tool_schema(last).await.unwrap_err().code, "mcp_plugin.tool_not_allowed");
    service.set_chat_page_plugins(Vec::new(), 4, slots).await.unwrap();
    drop(busy);
    service.shutdown();
    service.wait_for_shutdown().await;
    println!("MCP_CAPACITY selected=187 active_fixture_limit=1 borrowed_connection_preserved=true");
}

#[tokio::test]
async fn registry_and_manual_install_matrix() {
    let directory = tempfile::tempdir().unwrap();
    let persistence = Persistence::for_test(
        &directory.path().join("matrix.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let repository =
        McpPluginRepository::from_persistence(&persistence, Arc::new(Semaphore::new(4)));
    let service = McpPluginService::new(
        repository.clone(),
        TaskRegistry::default(),
        directory.path(),
    )
    .unwrap();
    let cert = rcgen::generate_simple_self_signed(vec!["mcp.test".into()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let tls = TlsAcceptor::from(Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key.into())
        .unwrap(),
    ));
    let mut names = HashSet::new();
    let mut hosts = HashSet::new();
    let mut management_verified = false;
    for (index, line) in include_str!("../../../../test/fixtures/mcp-registry-remotes.jsonl")
        .lines()
        .enumerate()
    {
        let server: Value = serde_json::from_str(line).unwrap();
        let name = server["name"].as_str().unwrap().to_owned();
        assert!(names.insert(name.clone()));
        let remote = &server["remotes"][0];
        let endpoint = remote["url"].as_str().unwrap().to_owned();
        assert!(
            hosts.insert(
                reqwest::Url::parse(&endpoint)
                    .unwrap()
                    .host_str()
                    .unwrap()
                    .to_owned()
            )
        );
        let legacy = remote["type"] == "sse";
        let header = remote["headers"][0]["name"]
            .as_str()
            .map(str::to_ascii_lowercase);
        let retry = header.is_none() && !legacy && index % 2 == 0;
        let required = match header.as_deref() {
            Some("authorization") => Some("authorization: bearer fixture-key".into()),
            Some(key) => Some(format!("{key}: fixture-key")),
            None if retry => Some("authorization: bearer fixture-key".into()),
            None => None,
        };
        let verify_management = !management_verified && !legacy && required.is_none();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = Peer {
            endpoint: endpoint.clone(),
            url: reqwest::Url::parse(&format!("https://mcp.test:{}/mcp", addr.port())).unwrap(),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .tls_certs_only([reqwest::Certificate::from_der(cert.cert.der()).unwrap()])
                .resolve("mcp.test", addr)
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
        };
        let pause = Arc::new(PausedPing::default());
        let task = tokio::spawn(serve(listener, tls.clone(), name.clone(), required, legacy, pause.clone()));
        let entry = json!({"server":server,"_meta":{"io.modelcontextprotocol.registry/official":{"status":"active"}}});
        let run = REGISTRY.scope(
            entry,
            REMOTE.scope(peer, async {
                for target in [
                    McpInstallTarget::Registry {
                        registry_name: name.clone(),
                    },
                    McpInstallTarget::Direct {
                        direct: ManualMcpInstallRequest {
                            display_name: name.clone(),
                            config: ManualMcpInstallConfig::Remote {
                                url: endpoint.clone(),
                                transport: if legacy {
                                    McpTransportKind::LegacySse
                                } else {
                                    McpTransportKind::StreamableHttp
                                },
                                header_names: header.clone().into_iter().collect(),
                            },
                        },
                    },
                ] {
                    let request = PrepareMcpPluginInstallRequest {
                        owner_id: "matrix".into(),
                        target,
                    };
                    let plan = service.prepare_install(request.clone()).await.unwrap();
                    let option = &plan.options[0];
                    let values = option
                        .fields
                        .iter()
                        .map(|f| {
                            assert!(f.secret);
                            let key = if header.as_deref() == Some("authorization")
                                && f.id.starts_with("header.")
                            {
                                "Bearer fixture-key"
                            } else {
                                "fixture-key"
                            };
                            (f.id.clone(), key.to_owned())
                        })
                        .collect();
                    let mut installed = service
                        .install(InstallMcpPluginRequest {
                            owner_id: "matrix".into(),
                            plan_id: plan.plan_id,
                            option_id: option.id.clone(),
                            values,
                        })
                        .await
                        .unwrap();
                    let id = installed.summary.id.clone();
                    if retry {
                        assert_eq!(
                            installed.summary.test_status,
                            McpPluginTestStatus::AuthRequired
                        );
                        assert!(installed.oauth_supported && !installed.summary.enabled);
                        let saved = repository.get(&id).await.unwrap();
                        let oauth =
                            BTreeMap::from([("__oauth_access_token".into(), "fixture-key".into())]);
                        let cancel = tokio_util::sync::CancellationToken::new();
                        let rejected =
                            BTreeMap::from([("__oauth_access_token".into(), "wrong".into())]);
                        assert!(
                            service
                                .verify_authorization(saved.clone(), &rejected, &cancel)
                                .await
                                .is_err()
                        );
                        assert!(repository.get(&id).await.unwrap().secrets.is_empty());
                        let authorized = service
                            .verify_authorization(saved, &oauth, &cancel)
                            .await
                            .unwrap();
                        assert!(authorized.oauth_configured && !authorized.summary.enabled);
                        for key in ["incorrect", "fixture-key"] {
                            let updated = service
                                .update(UpdateMcpPluginRequest {
                                    owner_id: "matrix".into(),
                                    plugin_id: id.clone(),
                                    values: BTreeMap::from([("header.bearer".into(), key.into())]),
                                })
                                .await;
                            if key == "incorrect" {
                                assert!(updated.is_err());
                                assert_eq!(repository.get(&id).await.unwrap().secrets, oauth);
                            } else {
                                assert!(!updated.unwrap().oauth_configured);
                            }
                        }
                        installed = service
                            .set_enabled(SetMcpPluginEnabledRequest {
                                owner_id: "matrix".into(),
                                plugin_id: id.clone(),
                                enabled: true,
                            })
                            .await
                            .unwrap();
                    }
                    assert_eq!(
                        installed.summary.test_status,
                        McpPluginTestStatus::Healthy,
                        "{name} {:?}",
                        installed.last_error_message
                    );
                    assert!(installed.summary.enabled);
                    assert_eq!(installed.server_name.as_ref(), Some(&name));
                    assert_eq!(installed.summary.tool_count, 1);
                    assert_eq!(
                        service
                            .prepare_install(request)
                            .await
                            .unwrap()
                            .existing_plugin_id
                            .as_ref(),
                        Some(&id)
                    );
                    let preview = service
                        .preview_uninstall(PreviewUninstallMcpPluginRequest {
                            plugin_id: id.clone(),
                        })
                        .await
                        .unwrap();
                    service
                        .uninstall(UninstallMcpPluginRequest {
                            owner_id: "matrix".into(),
                            plugin_id: id,
                            confirmation_token: preview.confirmation_token,
                        })
                        .await
                        .unwrap();
                    assert_eq!(repository.count().await.unwrap(), 0);
                }
                if verify_management {
                    let mut manager = service.agent_manager("matrix-management", Arc::new(Semaphore::new(4)), None);
                    let cancel = tokio_util::sync::CancellationToken::new();
                    let handoff = manager.call(json!({"action":"prepare","target":{"direct":{
                        "displayName":name,"config":{"type":"remote","url":endpoint,"transport":"streamableHttp","headerNames":[]}
                    }}}), &cancel).await.unwrap();
                    let handoff: Value = serde_json::from_str(&handoff.output).unwrap();
                    assert_eq!(service.pending_agent_plans()[0].plan_id, handoff["planId"]);
                    let installed = manager.call(json!({"action":"install","planId":handoff["planId"],
                        "optionId":handoff["options"][0]["optionId"]}), &cancel).await.unwrap();
                    let installed: Value = serde_json::from_str(&installed.output).unwrap();
                    let id = installed["pluginId"].as_str().unwrap().to_owned();
                    verify_large_selection(repository.get(&id).await.unwrap().install_spec, &name).await;
                    let picker = || service.list(ListMcpPluginsRequest {
                        query: None, filter: McpPluginListFilter::Enabled, page: 1, page_size: 50,
                    });
                    assert_eq!(picker().await.unwrap().items[0].id, id);
                    assert!(service.pending_agent_plans().is_empty());
                    let connected = manager.call(json!({"action":"connect","pluginId":id}), &cancel).await.unwrap();
                    let connected: Value = serde_json::from_str(&connected.output).unwrap();
                    let alias = &connected["tools"][0]["name"];
                    let schema = manager.call(json!({"action":"describe","tool":alias}), &cancel).await.unwrap();
                    assert_eq!(serde_json::from_str::<Value>(&schema.output).unwrap()["inputSchema"]["type"], "object");
                    let reply = manager.call(json!({"action":"call","tool":alias,"arguments":{}}), &cancel).await.unwrap();
                    assert!(reply.output.contains(&format!("MCP_ROUNDTRIP_{name}")));
                    manager.call(json!({"action":"setEnabled","pluginId":id,"enabled":false}), &cancel).await.unwrap();
                    assert!(picker().await.unwrap().items.is_empty());
                    assert!(manager.call(json!({"action":"call","tool":alias,"arguments":{}}), &cancel).await.is_err());
                    service.set_enabled(SetMcpPluginEnabledRequest {
                        owner_id: "matrix-settings".into(), plugin_id: id.clone(), enabled: true,
                    }).await.unwrap();
                    let list = manager.call(json!({"action":"list"}), &cancel).await.unwrap();
                    let list: Value = serde_json::from_str(&list.output).unwrap();
                    assert_eq!(list["items"][0]["pluginId"], id);
                    assert_eq!(list["items"][0]["enabled"], true);
                    pause.armed.store(true, Ordering::Release);
                    let test = service.test_connection(McpPluginOperationRequest {
                        owner_id: "matrix-settings".into(), plugin_id: id.clone(),
                    });
                    let open = async {
                        pause.entered.notified().await;
                        let opening = service.set_chat_page_plugins(vec![id.clone()], 1, Arc::new(Semaphore::new(4)));
                        tokio::pin!(opening);
                        let while_busy = tokio::time::timeout(Duration::from_millis(40), &mut opening).await;
                        pause.release.notify_one();
                        assert!(while_busy.is_err(), "page must wait for the running connection test");
                        opening.await.unwrap();
                    };
                    let (result, ()) = tokio::join!(test, open);
                    assert_eq!(result.unwrap().status, McpPluginTestStatus::Healthy);
                    let unavailable = "removed-plugin".to_owned();
                    let selection = vec![id.clone(), unavailable.clone()];
                    service.set_chat_page_plugins(selection.clone(), 2, Arc::new(Semaphore::new(4))).await.unwrap();
                    let mut skipped = Vec::new();
                    let partial = service.collect_page_tools(&selection, &cancel, tokio::time::Instant::now() + Duration::from_secs(5), Some(&mut skipped)).await.unwrap();
                    assert_eq!(skipped, vec![(unavailable, "mcp_plugin.not_found".to_owned())]);
                    assert_eq!(partial.tools().len(), 1);
                    assert_eq!(partial.tools()[0].name, alias.as_str().unwrap());
                    drop(partial);
                    let selected = service.page_agent_tools(std::slice::from_ref(&id), &cancel, tokio::time::Instant::now() + Duration::from_secs(5)).await.unwrap();
                    assert_eq!(selected.tools()[0].name, alias.as_str().unwrap());
                    let unselected = service.page_agent_tools(&[], &cancel, tokio::time::Instant::now() + Duration::from_secs(5)).await.unwrap();
                    assert!(unselected.tools().is_empty());
                    assert!(unselected.call(alias.as_str().unwrap(), json!({})).await.is_err());
                    service.set_chat_page_plugins(vec![], 3, Arc::new(Semaphore::new(4))).await.unwrap();
                    let preview = service.preview_uninstall(PreviewUninstallMcpPluginRequest { plugin_id: id.clone() }).await.unwrap();
                    service.uninstall(UninstallMcpPluginRequest { owner_id: "matrix-settings".into(), plugin_id: id,
                        confirmation_token: preview.confirmation_token }).await.unwrap();
                    let list = manager.call(json!({"action":"list"}), &cancel).await.unwrap();
                    let list: Value = serde_json::from_str(&list.output).unwrap();
                    assert_eq!(list["items"], json!([]));
                    assert!(picker().await.unwrap().items.is_empty());
                    manager.close().await.unwrap();
                    println!("MCP_MANAGEMENT_SYNC agent install / real call / disable, settings enable / select / uninstall");
                    management_verified = true;
                }
            }),
        );
        tokio::time::timeout(Duration::from_secs(15), run)
            .await
            .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        println!(
            "MATRIX {name} {} {} registry+direct OK",
            if legacy { "sse" } else { "http" },
            if retry {
                "401-retry"
            } else {
                header.as_deref().unwrap_or("public")
            }
        );
    }
    assert_eq!(hosts.len(), 120);
    assert!(management_verified);
    service.shutdown();
    service.wait_for_shutdown().await;
    persistence.close().await;
}
