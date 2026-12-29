use super::*;
use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
use crate::modules::api_collections::{
    configuration::*, domain::*, protocol::CollectionHttpMethod,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[path = "body_tests.rs"]
mod body_tests;
#[path = "capture_tests.rs"]
mod capture_tests;
mod environment_tests;
mod navigation_tests;
#[path = "protocol_tests.rs"]
mod protocol_tests;
#[cfg(windows)]
mod script_tests;
#[path = "settings_tests.rs"]
mod settings_tests;
mod websocket_tests;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Persistence,
    repo: ApiCollectionRepository,
    service: CollectionHttpService,
    owner: String,
    root: CollectionNode,
    acknowledger: JoinHandle<()>,
}
impl Fixture {
    async fn new(timeout: Duration, acknowledge: bool) -> Self {
        Self::with_capture(timeout, acknowledge, None).await
    }
    async fn with_capture(
        timeout: Duration,
        acknowledge: bool,
        capture: Option<crate::modules::api_capture::CaptureService>,
    ) -> Self {
        Self::with_services(timeout, acknowledge, capture, false).await
    }
    #[cfg(windows)]
    async fn with_python() -> Self {
        Self::with_services(Duration::from_secs(30), true, None, true).await
    }
    async fn with_services(
        timeout: Duration,
        acknowledge: bool,
        capture: Option<crate::modules::api_capture::CaptureService>,
        python: bool,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db =
            Persistence::for_test(&dir.path().join("http.db"), Arc::new(TestDataProtector)).await;
        let blocking = capture
            .as_ref()
            .map(|service| service.collection_fixture_blocking())
            .unwrap_or_else(|| Arc::new(Semaphore::new(4)));
        let repo =
            ApiCollectionRepository::new(&db, blocking.clone()).with_environment_path(dir.path());
        let tasks = TaskRegistry::default();
        let python = python.then(|| {
            super::super::python::environment::PythonEnvironmentService::new(
                dir.path(),
                tasks.clone(),
                blocking.clone(),
            )
        });
        let mut service =
            CollectionHttpService::new(repo.clone(), tasks, blocking, capture, python);
        let inner = Arc::get_mut(&mut service.inner).unwrap();
        inner.timeout = timeout;
        if !acknowledge {
            inner.ack_timeout = Duration::from_millis(100);
        }
        let root = create(&repo, None, CollectionNodeKind::Collection, "test").await;
        let (tx, mut rx) = mpsc::channel::<(String, u32)>(64);
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body {
                let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                let _ = tx.try_send((
                    value["sessionId"].as_str().unwrap().into(),
                    value["sequence"].as_u64().unwrap() as u32,
                ));
            }
            Ok(())
        });
        let owner = service.subscribe(channel).await.unwrap();
        let ack_service = service.clone();
        let acknowledger = tokio::spawn(async move {
            while let Some((owner, sequence)) = rx.recv().await {
                if acknowledge {
                    let _ = ack_service.acknowledge(&owner, sequence).await;
                }
            }
        });
        Self {
            _dir: dir,
            db,
            repo,
            service,
            owner,
            root,
            acknowledger,
        }
    }
    async fn request(&self, url: &str) -> StartCollectionHttpRequest {
        let node = create(
            &self.repo,
            Some(&self.root),
            CollectionNodeKind::Http,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await;
        StartCollectionHttpRequest {
            http: None,
            owner_id: self.owner.clone(),
            execution_id: uuid::Uuid::new_v4().to_string(),
            node_id: node.id,
            expected_revision: node.revision,
            method: CollectionHttpMethod::Get,
            url: url.into(),
            configuration: CollectionConfiguration::defaults(CollectionNodeKind::Http),
        }
    }
    async fn finish(&self, id: &str) -> CollectionHttpExecution {
        let done = self
            .service
            .inner
            .state
            .lock()
            .active
            .get(id)
            .map(|run| run.done.clone());
        if let Some(done) = done {
            tokio::time::timeout(Duration::from_secs(20), done.cancelled())
                .await
                .unwrap();
        }
        self.service
            .inner
            .state
            .lock()
            .finished
            .iter()
            .find(|run| run.meta.execution_id == id)
            .unwrap()
            .meta
            .clone()
    }
    async fn send(&self, request: StartCollectionHttpRequest) -> CollectionHttpResponse {
        let id = request.execution_id.clone();
        self.service.start(request).await.unwrap();
        let meta = self.finish(&id).await;
        assert_eq!(
            meta.state,
            CollectionHttpState::Completed,
            "{:?}",
            meta.error
        );
        self.service.response(&self.owner, &id).unwrap()
    }
    async fn close(self) {
        self.service.disconnect(&self.owner).await.unwrap();
        self.service.shutdown();
        self.service.wait_for_shutdown().await;
        assert!(self.service.inner.state.lock().active.is_empty());
        assert_eq!(self.service.inner.slots.available_permits(), 4);
        assert_eq!(self.service.inner.ws_slots.available_permits(), 4);
        if let Some(python) = &self.service.inner.python {
            python.shutdown();
            python.wait_for_shutdown().await;
        }
        self.acknowledger.abort();
        let _ = self.acknowledger.await;
        self.db.close().await;
    }
}
async fn create(
    repo: &ApiCollectionRepository,
    parent: Option<&CollectionNode>,
    kind: CollectionNodeKind,
    name: &str,
) -> CollectionNode {
    repo.create(CreateCollectionNodeRequest {
        id: uuid::Uuid::new_v4().to_string(),
        parent_id: parent.map(|node| node.id.clone()),
        kind,
        name: name.into(),
    })
    .await
    .unwrap()
}
fn row(key: &str, value: &str) -> CollectionKeyValue {
    CollectionKeyValue {
        id: uuid::Uuid::new_v4().to_string(),
        enabled: true,
        key: key.into(),
        value: value.into(),
        secret: false,
        has_secret: false,
        secret_draft: None,
    }
}
async fn save(
    repo: &ApiCollectionRepository,
    node: &CollectionNode,
    configuration: CollectionConfiguration,
) {
    repo.save(SaveCollectionDefinitionRequest {
        websocket: None,
        http: None,
        node_id: node.id.clone(),
        expected_revision: node.revision,
        name: node.name.clone(),
        method: CollectionHttpMethod::Get,
        url: String::new(),
        configuration,
    })
    .await
    .unwrap();
}
async fn auth(
    repo: &ApiCollectionRepository,
    node: &str,
    config: &mut CollectionConfiguration,
    kind: CollectionAuthType,
    value: &str,
) {
    config.authorization.kind = kind;
    config.authorization.secret_draft = Some(
        repo.stage_secret(StageCollectionSecretRequest {
            node_id: node.into(),
            purpose: CollectionSecretPurpose::Authorization { kind },
            value: value.into(),
        })
        .await
        .unwrap(),
    );
}

struct Server {
    url: String,
    requests: mpsc::Receiver<String>,
    closed: Arc<AtomicUsize>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}
impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, requests) = mpsc::channel(64);
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        let closed = Arc::new(AtomicUsize::new(0));
        let finished = closed.clone();
        let task = tokio::spawn(async move {
            let mut clients = tokio::task::JoinSet::new();
            loop {
                tokio::select! { biased;
                    _ = stopping.cancelled() => break,
                    Some(_) = clients.join_next(), if !clients.is_empty() => {},
                    accepted = listener.accept(), if clients.len() < 8 => {
                        let Ok((mut socket, _)) = accepted else { break; };
                        let tx = tx.clone(); let closed = finished.clone();
                        clients.spawn(async move {
                            struct Count(Arc<AtomicUsize>); impl Drop for Count { fn drop(&mut self) { self.0.fetch_add(1, Ordering::SeqCst); } }
                            let _count = Count(closed);
                            let mut bytes = Vec::new(); let mut buffer = [0; 4096];
                            while !bytes.windows(4).any(|bytes| bytes == b"\r\n\r\n") && bytes.len() < 64 * 1024 {
                                let Ok(size) = socket.read(&mut buffer).await else { return; }; if size == 0 { return; } bytes.extend_from_slice(&buffer[..size]);
                            }
                            let text = String::from_utf8(bytes).unwrap(); let line = text.lines().next().unwrap();
                            let _ = tx.try_send(text.clone());
                            if line.contains("/stall") { let _ = socket.read(&mut buffer).await; return; }
                            let (status, content_type, body) = if line.contains("/404") { ("404 Not Found", "text/plain", b"missing".to_vec()) }
                                else if line.contains("/500") { ("500 Internal Server Error", "text/plain", b"failed".to_vec()) }
                                else if line.contains("/binary") { ("200 OK", "application/octet-stream", vec![0, 255, 1]) }
                                else if line.contains("/basic-value") { let value=text.lines().find_map(|line|line.strip_prefix("authorization: Basic ")).unwrap_or("");("200 OK","text/plain",value.as_bytes().to_vec()) }
                                else if line.contains("/escaped") { ("200 OK","application/json",serde_json::to_vec("quoted\"\\value").unwrap()) }
                                else if line.contains("/boundary") { let mut value=vec![b'z';MAX_HTTP_PREVIEW_BYTES-5];value.extend_from_slice(b"fixture-private-token-tail");("200 OK","text/plain",value) }
                                else if line.contains("/utf8") { let mut value=vec![b'a';MAX_HTTP_PREVIEW_BYTES-1];value.extend_from_slice("中文".as_bytes());("200 OK","text/plain",value) }
                                else if line.contains("/oversize") { ("200 OK","text/plain",vec![b'z';MAX_HTTP_READ_BYTES+1]) }
                                else if line.contains("/large") { ("200 OK", "text/plain", vec![b'z'; MAX_HTTP_PREVIEW_BYTES + 32]) }
                                else if line.contains("/redirect") { ("302 Found", "text/plain", b"redirect".to_vec()) }
                                else { ("200 OK", "text/plain", text.as_bytes().to_vec()) };
                            let extra = if line.contains("/redirect") { "Location: /echo\r\n".to_owned() } else if line.contains("/header-limit") { format!("X-Pad: {}\r\n", "a".repeat(33*1024)) } else { String::new() };
                            let head = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n", body.len());
                            if socket.write_all(head.as_bytes()).await.is_err() { return; }
                            if !line.starts_with("HEAD ") && !line.starts_with("CONNECT ") { let _ = socket.write_all(&body).await; }
                            let _ = socket.shutdown().await;
                        });
                    }
                }
            }
            clients.abort_all();
            while clients.join_next().await.is_some() {}
        });
        Self {
            url,
            requests,
            closed,
            stop,
            task,
        }
    }
    async fn next(&mut self) -> String {
        tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn close(self) {
        self.stop.cancel();
        self.task.await.unwrap();
    }
}

#[tokio::test]
async fn nine_methods_use_wire_semantics_and_connect_closes() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    for method in [
        CollectionHttpMethod::Get,
        CollectionHttpMethod::Post,
        CollectionHttpMethod::Put,
        CollectionHttpMethod::Patch,
        CollectionHttpMethod::Delete,
        CollectionHttpMethod::Head,
        CollectionHttpMethod::Options,
        CollectionHttpMethod::Connect,
        CollectionHttpMethod::Trace,
    ] {
        let mut request = fixture.request(&format!("{}/echo", server.url)).await;
        request.method = method;
        let response = fixture.send(request).await;
        let wire = server.next().await;
        let target = if method == CollectionHttpMethod::Connect {
            server.url.trim_start_matches("http://").to_owned()
        } else {
            "/echo".into()
        };
        assert!(wire.starts_with(&format!("{} {target} HTTP/1.1\r\n", method.wire_method())));
        if matches!(
            method,
            CollectionHttpMethod::Head | CollectionHttpMethod::Connect
        ) {
            assert!(response.body.is_empty());
        }
        assert_eq!(response.execution.protocol.as_deref(), Some("HTTP/1.1"));
    }
    assert_eq!(server.closed.load(Ordering::SeqCst), 9);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn inherited_query_headers_and_credentials_match_wire_but_response_is_masked() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let mut root = CollectionConfiguration::defaults(CollectionNodeKind::Collection);
    root.parameters = vec![row("lang", "zh"), row("region", "cn"), row("empty", "")];
    root.headers = vec![row("X-Team", "A")];
    auth(
        &fixture.repo,
        &fixture.root.id,
        &mut root,
        CollectionAuthType::Bearer,
        "fixture-private-token",
    )
    .await;
    save(&fixture.repo, &fixture.root, root).await;
    let folder = create(
        &fixture.repo,
        Some(&fixture.root),
        CollectionNodeKind::Folder,
        "nested",
    )
    .await;
    let mut config = CollectionConfiguration::defaults(folder.kind);
    config.headers = vec![
        row("x-TEAM", "B"),
        row("X-Repeat", "one"),
        row("X-Repeat", "two"),
    ];
    save(&fixture.repo, &folder, config).await;
    let node = create(
        &fixture.repo,
        Some(&folder),
        CollectionNodeKind::Http,
        "child",
    )
    .await;
    let mut request = fixture
        .request(&format!(
            "{}/echo?lang=url&raw=%25&word=%E4%B8%AD%E6%96%87#fragment",
            server.url
        ))
        .await;
    request.node_id = node.id;
    request.expected_revision = node.revision;
    request.configuration.parameters = vec![row("lang", "en"), row("lang", "fr")];
    let response = fixture.send(request).await;
    let wire = server.next().await;
    assert!(
        wire.starts_with(
            "GET /echo?region=cn&empty&raw=%25&word=%E4%B8%AD%E6%96%87&lang=en&lang=fr HTTP/1.1"
        ),
        "{wire}"
    );
    assert!(wire.contains("x-team: B\r\n"));
    assert!(!wire.contains("x-team: A"));
    assert!(wire.contains("x-repeat: one\r\nx-repeat: two\r\n"));
    assert!(wire.contains("authorization: Bearer fixture-private-token\r\n"));
    assert!(!response.body.contains("fixture-private-token"));
    assert!(response.redacted);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn basic_bearer_api_key_and_explicit_none_are_applied() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    for kind in [
        CollectionAuthType::Basic,
        CollectionAuthType::Bearer,
        CollectionAuthType::ApiKey,
        CollectionAuthType::None,
    ] {
        for query in [false, true] {
            if query && kind != CollectionAuthType::ApiKey {
                continue;
            }
            let mut request = fixture.request(&format!("{}/echo", server.url)).await;
            request.configuration.authorization.username = "alice".into();
            request.configuration.authorization.key_name = "X-Access".into();
            request.configuration.authorization.location = if query {
                CollectionApiKeyLocation::Query
            } else {
                CollectionApiKeyLocation::Header
            };
            if kind != CollectionAuthType::None {
                auth(
                    &fixture.repo,
                    &request.node_id,
                    &mut request.configuration,
                    kind,
                    "private-value",
                )
                .await;
            } else {
                request.configuration.authorization.kind = kind;
            }
            let response = fixture.send(request).await;
            let wire = server.next().await;
            match kind {
                CollectionAuthType::Basic => {
                    assert!(wire.contains("authorization: Basic YWxpY2U6cHJpdmF0ZS12YWx1ZQ==\r\n"));
                    assert!(!response.body.contains("YWxpY2U6cHJpdmF0ZS12YWx1ZQ=="));
                }
                CollectionAuthType::Bearer => {
                    assert!(wire.contains("authorization: Bearer private-value\r\n"))
                }
                CollectionAuthType::ApiKey if query => {
                    assert!(wire.starts_with("GET /echo?X-Access=private-value HTTP/1.1"))
                }
                CollectionAuthType::ApiKey => assert!(wire.contains("x-access: private-value\r\n")),
                CollectionAuthType::None => assert!(!wire.contains("authorization:")),
                _ => unreachable!(),
            }
            assert!(!response.body.contains("private-value"));
        }
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn status_errors_binary_truncation_and_redirect_are_real_responses() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    for (path, status) in [
        ("404", 404),
        ("500", 500),
        ("binary", 200),
        ("large", 200),
        ("redirect", 302),
    ] {
        let response = fixture
            .send(fixture.request(&format!("{}/{path}", server.url)).await)
            .await;
        assert_eq!(response.execution.status, Some(status));
        server.next().await;
        if path == "binary" {
            assert!(matches!(response.encoding, CollectionHttpBodyEncoding::Hex));
            assert_eq!(response.body, "00FF01");
        }
        if path == "large" {
            assert!(response.execution.truncated);
            assert_eq!(response.body.len(), MAX_HTTP_PREVIEW_BYTES);
            assert_eq!(
                response.execution.received_bytes as usize,
                MAX_HTTP_PREVIEW_BYTES + 32
            );
        }
    }
    assert!(server.requests.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn duplicate_execution_and_per_node_limits_prevent_double_send() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    let meta = fixture.service.start(request.clone()).await.unwrap();
    server.next().await;
    assert_eq!(
        fixture
            .service
            .start(request.clone())
            .await
            .unwrap()
            .execution_id,
        meta.execution_id
    );
    let mut changed = request.clone();
    changed.url.push_str("?changed");
    assert_eq!(
        fixture.service.start(changed).await.unwrap_err().code,
        "collection.mutation_conflict"
    );
    let mut repeated = request.clone();
    repeated.execution_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        fixture.service.start(repeated).await.unwrap_err().code,
        "collection.request_busy"
    );
    fixture
        .service
        .stop_node(&fixture.owner, &request.node_id)
        .await
        .unwrap();
    assert_eq!(
        fixture.finish(&request.execution_id).await.state,
        CollectionHttpState::Cancelled
    );
    assert!(server.requests.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn cancellation_close_and_disconnect_release_all_four_slots() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let mut requests = Vec::new();
    for _ in 0..4 {
        let request = fixture.request(&format!("{}/stall", server.url)).await;
        fixture.service.start(request.clone()).await.unwrap();
        server.next().await;
        requests.push(request);
    }
    let excess = fixture.request(&format!("{}/stall", server.url)).await;
    assert_eq!(
        fixture.service.start(excess).await.unwrap_err().code,
        "collection.request_limit"
    );
    fixture
        .service
        .close_node(&fixture.owner, &requests[0].node_id)
        .await
        .unwrap();
    assert_eq!(fixture.service.inner.slots.available_permits(), 1);
    fixture.service.disconnect(&fixture.owner).await.unwrap();
    assert!(fixture.service.inner.state.lock().active.is_empty());
    assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    assert!(fixture.service.inner.state.lock().finished.is_empty());
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn timeout_and_missing_progress_ack_cancel_and_release() {
    let fixture = Fixture::new(Duration::from_millis(150), true).await;
    let mut server = Server::new().await;
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    fixture.service.start(request.clone()).await.unwrap();
    server.next().await;
    let result = fixture.finish(&request.execution_id).await;
    assert_eq!(result.state, CollectionHttpState::Failed);
    assert_eq!(result.error.unwrap().code, "collection.request_timeout");
    fixture.close().await;
    let fixture = Fixture::new(Duration::from_secs(5), false).await;
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    fixture.service.start(request).await.unwrap();
    server.next().await;
    {
        let subscriber = fixture
            .service
            .inner
            .subscriber
            .lock()
            .await
            .take()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), subscriber.task)
            .await
            .unwrap()
            .unwrap();
        fixture.service.inner.tasks.remove(&subscriber.registration);
    }
    assert!(fixture.service.inner.state.lock().active.is_empty());
    assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn preparation_rejects_invalid_or_unsafe_inputs_before_network() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let mut invalid = fixture.request(&format!("{}/echo", server.url)).await;
    invalid.url = "http://user:pass@127.0.0.1/".into();
    assert_eq!(
        fixture.service.start(invalid).await.unwrap_err().code,
        "collection.invalid_url"
    );
    let mut request = fixture.request(&format!("{}/echo", server.url)).await;
    request.configuration.headers = vec![row("Host", "other.example")];
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.managed_header"
    );
    request.execution_id = uuid::Uuid::new_v4().to_string();
    request.configuration.headers.clear();
    request.method = CollectionHttpMethod::Trace;
    auth(
        &fixture.repo,
        &request.node_id,
        &mut request.configuration,
        CollectionAuthType::Bearer,
        "private",
    )
    .await;
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.trace_credentials"
    );
    request.execution_id = uuid::Uuid::new_v4().to_string();
    request.configuration.authorization =
        CollectionConfiguration::defaults(CollectionNodeKind::Http).authorization;
    request.configuration.script.enabled = true;
    request.configuration.script.code = "pass".into();
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.python_unavailable"
    );
    assert!(server.requests.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn oversized_headers_and_bodies_fail_with_stable_codes() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    for (path, code) in [
        ("header-limit", "collection.response_header_limit"),
        ("oversize", "collection.response_limit"),
    ] {
        let request = fixture.request(&format!("{}/{path}", server.url)).await;
        fixture.service.start(request.clone()).await.unwrap();
        server.next().await;
        let result = fixture.finish(&request.execution_id).await;
        assert_eq!(result.state, CollectionHttpState::Failed);
        assert_eq!(result.error.unwrap().code, code);
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn truncation_masks_cross_boundary_secrets_and_keeps_valid_utf8() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let mut request = fixture.request(&format!("{}/boundary", server.url)).await;
    auth(
        &fixture.repo,
        &request.node_id,
        &mut request.configuration,
        CollectionAuthType::Bearer,
        "fixture-private-token",
    )
    .await;
    let response = fixture.send(request).await;
    server.next().await;
    assert!(response.execution.truncated);
    assert!(response.redacted);
    assert!(response.body.ends_with("<reda"));
    assert!(!response.body.contains("fixtu"));
    let response = fixture
        .send(fixture.request(&format!("{}/utf8", server.url)).await)
        .await;
    server.next().await;
    assert!(response.execution.truncated);
    assert_eq!(response.body.len(), MAX_HTTP_PREVIEW_BYTES - 1);
    assert!(!response.body.contains('\u{fffd}'));
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn encoded_basic_and_json_escaped_echoes_are_masked() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    for (path, secret) in [
        ("basic-value", "private-value"),
        ("escaped", "quoted\"\\value"),
    ] {
        let mut request = fixture.request(&format!("{}/{path}", server.url)).await;
        request.configuration.authorization.username = "alice".into();
        auth(
            &fixture.repo,
            &request.node_id,
            &mut request.configuration,
            CollectionAuthType::Basic,
            secret,
        )
        .await;
        let response = fixture.send(request).await;
        server.next().await;
        assert!(response.redacted);
        assert!(response.body.contains("<redacted>"));
        assert!(!response.body.contains("private-value"));
        assert!(!response.body.contains("quoted"));
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn parent_delete_awaits_descendant_release_and_replays_after_removal() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    fixture.service.start(request.clone()).await.unwrap();
    server.next().await;
    let preview = fixture
        .repo
        .deletion_preview(&fixture.root.id)
        .await
        .unwrap();
    let mutation = MutateCollectionNavigationRequest {
        mutation_id: uuid::Uuid::new_v4().to_string(),
        node_id: fixture.root.id.clone(),
        expected_revision: preview.node.revision,
        action: CollectionNavigationAction::Delete {
            expected_count: preview.count,
        },
        watched_ids: (0..32)
            .map(|_| uuid::Uuid::new_v4().to_string())
            .chain([request.node_id.clone()])
            .collect(),
    };
    let result = fixture
        .service
        .mutate_navigation(mutation.clone())
        .await
        .unwrap();
    assert_eq!(result.deleted_count, 2);
    assert_eq!(result.deleted_tabs, vec![request.node_id.clone()]);
    assert!(fixture.service.inner.state.lock().active.is_empty());
    assert!(fixture.service.inner.state.lock().finished.is_empty());
    assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    assert_eq!(
        fixture.repo.get(&request.node_id).await.unwrap_err().code,
        "collection.not_found"
    );
    assert_eq!(
        fixture
            .service
            .mutate_navigation(mutation)
            .await
            .unwrap()
            .deleted_count,
        2
    );
    fixture.close().await;
    server.close().await;
}
