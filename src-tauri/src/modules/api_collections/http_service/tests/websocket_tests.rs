use super::*;
use crate::modules::api_collections::websocket::*;
use futures::{SinkExt, StreamExt};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

struct Wire {
    frame: CollectionWsFrame,
    bytes: usize,
    hash: [u8; 32],
}
#[derive(Clone, Copy)]
enum Mode {
    Echo,
    Fragments,
    Flood(usize, usize),
    Oversize,
    InvalidUtf8,
    Stall,
}
struct Echo {
    url: String,
    root: Option<Vec<u8>>,
    headers: mpsc::Receiver<(String, reqwest::header::HeaderMap)>,
    wire: mpsc::Receiver<Wire>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
    jobs: TaskTracker,
    slots: Arc<Semaphore>,
}
impl Echo {
    async fn new(mode: Mode) -> Self {
        Self::with_tls(mode, false).await
    }
    async fn with_tls(mode: Mode, tls: bool) -> Self {
        let (acceptor, root) = if tls {
            let key = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            let cert = key.cert.der().clone();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
            )
            .unwrap();
            (
                Some(tokio_rustls::TlsAcceptor::from(Arc::new(config))),
                Some(cert.to_vec()),
            )
        } else {
            (None, None)
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = if tls {
            format!("wss://localhost:{port}/socket")
        } else {
            format!("ws://127.0.0.1:{port}/socket")
        };
        let (headers_tx, headers) = mpsc::channel(8);
        let (wire_tx, wire) = mpsc::channel(32);
        let cancel = CancellationToken::new();
        let stopping = cancel.clone();
        let jobs = TaskTracker::new();
        let workers = jobs.clone();
        let slots = Arc::new(Semaphore::new(4));
        let permits = slots.clone();
        let task = tokio::spawn(async move {
            loop {
                let stream = tokio::select! {biased;_=stopping.cancelled()=>break,result=listener.accept()=>result.unwrap().0};
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let headers = headers_tx.clone();
                let wire = wire_tx.clone();
                let cancelled = stopping.clone();
                let acceptor = acceptor.clone();
                workers.spawn(async move {
                    let _permit = permit;
                    let operation = async {
                        if matches!(mode, Mode::Stall) {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            return;
                        }
                        let stream: Box<
                            dyn crate::modules::api_collections::http_connection::Transport,
                        > = if let Some(acceptor) = acceptor {
                            let Ok(stream) = acceptor.accept(stream).await else {
                                return;
                            };
                            Box::new(stream)
                        } else {
                            Box::new(stream)
                        };
                        let Ok(mut socket) = accept_hdr_async(
                            stream,
                            move |request: &Request, response: Response| {
                                let _ = headers.try_send((
                                    request.uri().to_string(),
                                    request.headers().clone(),
                                ));
                                Ok(response)
                            },
                        )
                        .await
                        else {
                            return;
                        };
                        match mode {
                            Mode::Fragments => {
                                socket
                                    .get_mut()
                                    .write_all(&[
                                        0x01, 2, b'h', b'e', 0x89, 1, b'p', 0x80, 3, b'l', b'l',
                                        b'o',
                                    ])
                                    .await
                                    .unwrap();
                            }
                            Mode::Flood(count, size) => {
                                for _ in 0..count {
                                    socket
                                        .send(Message::Binary(vec![b'x'; size].into()))
                                        .await
                                        .unwrap();
                                }
                            }
                            Mode::Oversize => {
                                let mut header = vec![0x82, 127];
                                header.extend_from_slice(
                                    &((MAX_WS_MESSAGE_BYTES + 1) as u64).to_be_bytes(),
                                );
                                socket.get_mut().write_all(&header).await.unwrap();
                            }
                            Mode::InvalidUtf8 => {
                                socket
                                    .get_mut()
                                    .write_all(&[0x81, 2, 0xff, 0xff])
                                    .await
                                    .unwrap();
                            }
                            _ => {}
                        }
                        while let Some(Ok(message)) = socket.next().await {
                            let frame = match &message {
                                Message::Text(_) => CollectionWsFrame::Text,
                                Message::Binary(_) => CollectionWsFrame::Binary,
                                Message::Pong(_) => CollectionWsFrame::Pong,
                                Message::Close(_) => break,
                                _ => continue,
                            };
                            let bytes = message.clone().into_data();
                            let value = Wire {
                                frame,
                                bytes: bytes.len(),
                                hash: Sha256::digest(&bytes).into(),
                            };
                            let _ = wire.try_send(value);
                            if matches!(frame, CollectionWsFrame::Text | CollectionWsFrame::Binary)
                                && socket.send(message).await.is_err()
                            {
                                break;
                            }
                            if frame == CollectionWsFrame::Pong {
                                let _ = socket.close(None).await;
                                break;
                            }
                        }
                    };
                    tokio::select! {biased;_=cancelled.cancelled()=>{},_=operation=>{}}
                });
            }
        });
        Self {
            url,
            root,
            headers,
            wire,
            cancel,
            task,
            jobs,
            slots,
        }
    }
    async fn header(&mut self) -> (String, reqwest::header::HeaderMap) {
        tokio::time::timeout(Duration::from_secs(5), self.headers.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn next(&mut self) -> Wire {
        tokio::time::timeout(Duration::from_secs(5), self.wire.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn close(self) {
        self.cancel.cancel();
        self.task.await.unwrap();
        self.jobs.close();
        self.jobs.wait().await;
        assert_eq!(self.slots.available_permits(), 4);
    }
}
impl Fixture {
    async fn ws_request(&self, url: &str) -> StartCollectionWsRequest {
        let node = create(
            &self.repo,
            Some(&self.root),
            CollectionNodeKind::Websocket,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await;
        StartCollectionWsRequest {
            owner_id: self.owner.clone(),
            session_id: uuid::Uuid::new_v4().to_string(),
            node_id: node.id,
            expected_revision: node.revision,
            url: url.into(),
            configuration: CollectionConfiguration::defaults(CollectionNodeKind::Websocket),
            follow_debug: false,
        }
    }
    fn ws_meta(&self, id: &str) -> CollectionWsSession {
        self.service
            .inner
            .websockets
            .lock()
            .metadata(&self.owner)
            .into_iter()
            .find(|session| session.session_id == id)
            .unwrap()
    }
    async fn ws_wait(
        &self,
        id: &str,
        condition: impl Fn(&CollectionWsSession) -> bool,
    ) -> CollectionWsSession {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let meta = self.ws_meta(id);
            if condition(&meta) {
                return meta;
            }
            assert!(
                Instant::now() < deadline,
                "WS state {:?}, error {:?}",
                meta.state,
                meta.error
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    async fn ws_send(
        &self,
        id: &str,
        format: CollectionWsFormat,
        content: &str,
    ) -> CollectionWsSendReceipt {
        self.service
            .send_websocket(SendCollectionWsRequest {
                owner_id: self.owner.clone(),
                session_id: id.into(),
                message_id: uuid::Uuid::new_v4().to_string(),
                message: CollectionWsOutgoing {
                    format,
                    content: content.into(),
                    file: None,
                },
            })
            .await
            .unwrap()
    }
    fn ws_page(&self, id: &str) -> CollectionWsMessagePage {
        self.service
            .websocket_messages(ListCollectionWsMessagesRequest {
                owner_id: self.owner.clone(),
                session_id: id.into(),
                before_sequence: None,
                limit: 100,
            })
            .unwrap()
    }
}

#[tokio::test]
async fn websocket_inherits_handshake_and_sends_real_formats_with_masked_previews() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let mut server = Echo::new(Mode::Echo).await;
    let mut root = CollectionConfiguration::defaults(CollectionNodeKind::Collection);
    root.parameters.push(row("scope", "root"));
    root.headers.push(row("X-Scope", "parent"));
    auth(
        &fixture.repo,
        &fixture.root.id,
        &mut root,
        CollectionAuthType::Bearer,
        "ws-private-token",
    )
    .await;
    save(&fixture.repo, &fixture.root, root).await;
    let mut request = fixture
        .ws_request(&format!("{}?local=中文", server.url))
        .await;
    request.configuration.headers.push(row("x-scope", "leaf"));
    fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    fixture
        .ws_wait(&request.session_id, |meta| {
            meta.state == CollectionWsState::Connected
        })
        .await;
    let (url, headers) = server.header().await;
    assert!(url.contains("scope=root") && url.contains("local=%E4%B8%AD%E6%96%87"));
    assert_eq!(headers["x-scope"], "leaf");
    assert_eq!(headers["authorization"], "Bearer ws-private-token");
    for (format, content, expected, frame) in [
        (
            CollectionWsFormat::Text,
            "中文 ws-private-token",
            "中文 ws-private-token".as_bytes(),
            CollectionWsFrame::Text,
        ),
        (
            CollectionWsFormat::Json,
            "{\"a\":1}",
            b"{\"a\":1}",
            CollectionWsFrame::Text,
        ),
        (
            CollectionWsFormat::Xml,
            "<a/>",
            b"<a/>",
            CollectionWsFrame::Text,
        ),
        (
            CollectionWsFormat::BinaryBase64,
            "AAH/",
            &[0, 1, 255],
            CollectionWsFrame::Binary,
        ),
        (
            CollectionWsFormat::BinaryHex,
            "00 01 FF",
            &[0, 1, 255],
            CollectionWsFrame::Binary,
        ),
    ] {
        fixture.ws_send(&request.session_id, format, content).await;
        let wire = server.next().await;
        assert_eq!(wire.frame, frame);
        assert_eq!(wire.bytes, expected.len());
        assert_eq!(wire.hash, <[u8; 32]>::from(Sha256::digest(expected)));
    }
    fixture
        .ws_wait(&request.session_id, |meta| meta.received_messages >= 5)
        .await;
    let page = fixture.ws_page(&request.session_id);
    assert_eq!(page.items.len(), 10);
    assert!(
        !serde_json::to_string(&page)
            .unwrap()
            .contains("ws-private-token")
    );
    assert!(page.items.iter().any(|row| row.redacted));
    let message = page.items.iter().find(|row| row.redacted).unwrap();
    let content = fixture
        .service
        .websocket_content(GetCollectionWsContentRequest {
            owner_id: fixture.owner.clone(),
            session_id: request.session_id.clone(),
            sequence: message.sequence,
            format: CollectionWsContentFormat::Text,
        })
        .await
        .unwrap();
    assert!(content.text.unwrap().contains("<redacted>"));
    fixture
        .service
        .disconnect_websocket(fixture.owner.clone(), request.session_id.clone())
        .await
        .unwrap();
    fixture
        .service
        .disconnect_websocket(fixture.owner.clone(), request.session_id)
        .await
        .unwrap();
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn websocket_fragment_ping_pong_close_and_protocol_limits_release_slots() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    for mode in [Mode::Fragments, Mode::Oversize, Mode::InvalidUtf8] {
        let mut server = Echo::new(mode).await;
        let request = fixture.ws_request(&server.url).await;
        fixture
            .service
            .start_websocket(request.clone())
            .await
            .unwrap();
        server.header().await;
        let meta = fixture
            .ws_wait(&request.session_id, |meta| !meta.state.active())
            .await;
        if matches!(mode, Mode::Fragments) {
            assert_eq!(server.next().await.frame, CollectionWsFrame::Pong);
            let rows = fixture.ws_page(&request.session_id);
            assert!(rows.items.iter().any(|message| message.preview == "hello"));
            assert_eq!(meta.state, CollectionWsState::Disconnected);
        } else {
            assert_eq!(meta.state, CollectionWsState::Failed);
            assert_eq!(
                meta.error.unwrap().code,
                if matches!(mode, Mode::Oversize) {
                    "collection.ws_message_limit"
                } else {
                    "collection.ws_protocol_failed"
                }
            );
        }
        assert_eq!(fixture.service.inner.ws_slots.available_permits(), 4);
        server.close().await;
    }
    fixture.close().await;
}

#[tokio::test]
async fn websocket_ring_enforces_count_bytes_pages_and_evicted_message_boundaries() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    for (count, size) in [(600, 16), (8, MAX_WS_MESSAGE_BYTES)] {
        let mut server = Echo::new(Mode::Flood(count, size)).await;
        let request = fixture.ws_request(&server.url).await;
        fixture
            .service
            .start_websocket(request.clone())
            .await
            .unwrap();
        server.header().await;
        let meta = fixture
            .ws_wait(&request.session_id, |meta| {
                meta.received_messages == count as u32
            })
            .await;
        assert!(
            meta.retained_messages <= MAX_WS_MESSAGES as u32
                && meta.retained_bytes <= MAX_WS_RING_BYTES as u32
        );
        assert!(meta.dropped_messages > 0);
        let page = fixture.ws_page(&request.session_id);
        assert!(page.items.len() <= 100);
        assert!(
            fixture
                .service
                .websocket_content(GetCollectionWsContentRequest {
                    owner_id: fixture.owner.clone(),
                    session_id: request.session_id.clone(),
                    sequence: 1,
                    format: CollectionWsContentFormat::Hex
                })
                .await
                .is_err()
        );
        fixture
            .service
            .disconnect_websocket(fixture.owner.clone(), request.session_id)
            .await
            .unwrap();
        server.close().await;
    }
    fixture.close().await;
}

#[tokio::test]
async fn websocket_bad_payloads_idempotence_ownership_and_four_connection_limit() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let mut server = Echo::new(Mode::Echo).await;
    let mut requests = Vec::new();
    for _ in 0..4 {
        let request = fixture.ws_request(&server.url).await;
        fixture
            .service
            .start_websocket(request.clone())
            .await
            .unwrap();
        fixture
            .ws_wait(&request.session_id, |meta| {
                meta.state == CollectionWsState::Connected
            })
            .await;
        server.header().await;
        requests.push(request);
    }
    let fifth = fixture.ws_request(&server.url).await;
    assert_eq!(
        fixture
            .service
            .start_websocket(fifth)
            .await
            .unwrap_err()
            .code,
        "collection.ws_session_limit"
    );
    let request = &requests[0];
    let duplicate = fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    assert_eq!(duplicate.session_id, request.session_id);
    assert!(server.headers.try_recv().is_err());
    for (format, content) in [
        (CollectionWsFormat::Json, "bad"),
        (CollectionWsFormat::Xml, "<a>"),
        (CollectionWsFormat::BinaryBase64, "?"),
        (CollectionWsFormat::BinaryHex, "g0"),
    ] {
        assert!(
            fixture
                .service
                .send_websocket(SendCollectionWsRequest {
                    owner_id: fixture.owner.clone(),
                    session_id: request.session_id.clone(),
                    message_id: uuid::Uuid::new_v4().to_string(),
                    message: CollectionWsOutgoing {
                        format,
                        content: content.into(),
                        file: None
                    }
                })
                .await
                .is_err()
        );
        assert!(server.wire.try_recv().is_err());
    }
    let data = SendCollectionWsRequest {
        owner_id: fixture.owner.clone(),
        session_id: request.session_id.clone(),
        message_id: uuid::Uuid::new_v4().to_string(),
        message: CollectionWsOutgoing {
            format: CollectionWsFormat::Text,
            content: "once".into(),
            file: None,
        },
    };
    fixture.service.send_websocket(data.clone()).await.unwrap();
    fixture.service.send_websocket(data).await.unwrap();
    server.next().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.wire.try_recv().is_err());
    assert!(
        fixture
            .service
            .websocket_messages(ListCollectionWsMessagesRequest {
                owner_id: uuid::Uuid::new_v4().to_string(),
                session_id: request.session_id.clone(),
                before_sequence: None,
                limit: 100
            })
            .is_err()
    );
    fixture.service.disconnect(&fixture.owner).await.unwrap();
    assert_eq!(fixture.service.inner.ws_slots.available_permits(), 4);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn websocket_cancelled_handshake_and_queued_decoder_are_joined_before_node_close() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let server = Echo::new(Mode::Stall).await;
    let request = fixture.ws_request(&server.url).await;
    fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    fixture
        .service
        .close_node(&fixture.owner, &request.node_id)
        .await
        .unwrap();
    assert_eq!(fixture.service.inner.ws_slots.available_permits(), 4);
    server.close().await;
    let mut server = Echo::new(Mode::Echo).await;
    let request = fixture.ws_request(&server.url).await;
    fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    fixture
        .ws_wait(&request.session_id, |meta| {
            meta.state == CollectionWsState::Connected
        })
        .await;
    server.header().await;
    let permits = fixture
        .service
        .inner
        .blocking
        .clone()
        .acquire_many_owned(4)
        .await
        .unwrap();
    let service = fixture.service.clone();
    let input = SendCollectionWsRequest {
        owner_id: fixture.owner.clone(),
        session_id: request.session_id.clone(),
        message_id: uuid::Uuid::new_v4().to_string(),
        message: CollectionWsOutgoing {
            format: CollectionWsFormat::BinaryHex,
            content: "ff".repeat(MAX_WS_MESSAGE_BYTES),
            file: None,
        },
    };
    let first = input.clone();
    let pending = tokio::spawn(async move { service.send_websocket(first).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut second = input;
    second.message_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        fixture
            .service
            .send_websocket(second)
            .await
            .unwrap_err()
            .code,
        "collection.ws_send_queue_full"
    );
    fixture
        .service
        .close_node(&fixture.owner, &request.node_id)
        .await
        .unwrap();
    assert!(pending.await.unwrap().is_err());
    assert_eq!(fixture.service.inner.ws_slots.available_permits(), 4);
    drop(permits);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn websocket_wss_checks_certificates_and_following_correlates_without_wire_markers() {
    use crate::modules::api_capture::CaptureService;
    for tls in [false, true] {
        let mut server = Echo::with_tls(Mode::Echo, tls).await;
        let dir = tempfile::tempdir().unwrap();
        let root = server
            .root
            .as_ref()
            .map(|der| reqwest::Certificate::from_der(der).unwrap());
        let capture = CaptureService::collection_fixture(dir.path(), None, "", root).await;
        let fixture =
            Fixture::with_capture(Duration::from_secs(30), true, Some(capture.clone())).await;
        if tls {
            let strict = fixture.ws_request(&server.url).await;
            fixture
                .service
                .start_websocket(strict.clone())
                .await
                .unwrap();
            let failed = fixture
                .ws_wait(&strict.session_id, |meta| !meta.state.active())
                .await;
            assert_eq!(failed.state, CollectionWsState::Failed);
            assert!(server.headers.try_recv().is_err());
            *fixture.service.inner.test_roots.lock() = vec![server.root.clone().unwrap().into()];
            let direct = fixture.ws_request(&server.url).await;
            fixture
                .service
                .start_websocket(direct.clone())
                .await
                .unwrap();
            fixture
                .ws_wait(&direct.session_id, |meta| {
                    meta.state == CollectionWsState::Connected
                })
                .await;
            server.header().await;
            fixture
                .service
                .disconnect_websocket(fixture.owner.clone(), direct.session_id)
                .await
                .unwrap();
            let mismatch = fixture
                .ws_request(&server.url.replace("localhost", "127.0.0.1"))
                .await;
            fixture
                .service
                .start_websocket(mismatch.clone())
                .await
                .unwrap();
            assert_eq!(
                fixture
                    .ws_wait(&mismatch.session_id, |meta| !meta.state.active())
                    .await
                    .state,
                CollectionWsState::Failed
            );
            fixture.service.inner.test_roots.lock().clear();
        }
        let mut request = fixture.ws_request(&server.url).await;
        request.follow_debug = true;
        fixture
            .service
            .start_websocket(request.clone())
            .await
            .unwrap();
        fixture
            .ws_wait(&request.session_id, |meta| {
                meta.state == CollectionWsState::Connected
            })
            .await;
        let (uri, headers) = server.header().await;
        let wire = format!("{uri} {headers:?}");
        assert!(!wire.contains(&request.node_id) && !wire.contains(&request.session_id));
        fixture
            .ws_send(&request.session_id, CollectionWsFormat::Text, "follow echo")
            .await;
        server.next().await;
        fixture
            .ws_wait(&request.session_id, |meta| meta.received_messages == 1)
            .await;
        let records = capture.list();
        assert_eq!(records.len(), 1);
        let source = records[0].collection_source.as_ref().unwrap();
        assert_eq!(source.execution_id, request.session_id);
        assert_eq!(source.node_id, request.node_id);
        capture.shutdown();
        capture.wait_for_shutdown().await;
        let stopped = fixture
            .ws_wait(&request.session_id, |meta| !meta.state.active())
            .await;
        assert_eq!(stopped.error.unwrap().code, "collection.capture_stopped");
        assert_eq!(capture.collection_fixture_connections(), 0);
        fixture.close().await;
        server.close().await;
    }
}

#[tokio::test]
async fn websocket_file_capability_persistence_scope_size_and_identity_are_enforced() {
    use crate::modules::api_collections::{body::CollectionBodyFile, files::inspect_selected};
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let mut server = Echo::new(Mode::Echo).await;
    let mut request = fixture.ws_request(&server.url).await;
    let path = fixture._dir.path().join("message.bin");
    std::fs::write(&path, [0, 1, 255]).unwrap();
    let file = fixture
        .repo
        .file_grants
        .stage(
            &fixture.owner,
            &request.node_id,
            inspect_selected(&path).unwrap(),
        )
        .unwrap();
    let mut ws = CollectionWsConfiguration::default();
    ws.message.format = CollectionWsFormat::BinaryFile;
    ws.message.file = Some(file.clone());
    ws.message.text.text = "独立 text".into();
    ws.message.text.json = "{\"a\":1}".into();
    let definition = fixture.repo.get(&request.node_id).await.unwrap();
    let saved = fixture
        .repo
        .save(SaveCollectionDefinitionRequest {
            node_id: request.node_id.clone(),
            expected_revision: request.expected_revision,
            name: definition.node.name,
            method: CollectionHttpMethod::Get,
            url: request.url.clone(),
            configuration: request.configuration.clone(),
            http: None,
            websocket: Some(ws.clone()),
        })
        .await
        .unwrap();
    fixture.repo.file_grants.clear();
    assert_eq!(
        serde_json::to_value(fixture.repo.get(&request.node_id).await.unwrap().websocket).unwrap(),
        serde_json::to_value(Some(ws)).unwrap()
    );
    assert!(
        !serde_json::to_string(&saved)
            .unwrap()
            .contains(&path.to_string_lossy().to_string())
    );
    request.expected_revision = saved.node.revision;
    fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    fixture
        .ws_wait(&request.session_id, |meta| {
            meta.state == CollectionWsState::Connected
        })
        .await;
    server.header().await;
    let send = |file: CollectionBodyFile| SendCollectionWsRequest {
        owner_id: fixture.owner.clone(),
        session_id: request.session_id.clone(),
        message_id: uuid::Uuid::new_v4().to_string(),
        message: CollectionWsOutgoing {
            format: CollectionWsFormat::BinaryFile,
            content: String::new(),
            file: Some(file),
        },
    };
    fixture
        .service
        .send_websocket(send(file.clone()))
        .await
        .unwrap();
    assert_eq!(
        server.next().await.hash,
        <[u8; 32]>::from(Sha256::digest([0, 1, 255]))
    );
    let mut forged = file.clone();
    forged.id = uuid::Uuid::new_v4().to_string();
    assert!(fixture.service.send_websocket(send(forged)).await.is_err());
    let mut oversized = file.clone();
    oversized.size = MAX_WS_MESSAGE_BYTES as u32 + 1;
    assert_eq!(
        fixture
            .service
            .send_websocket(send(oversized))
            .await
            .unwrap_err()
            .code,
        "collection.ws_message_limit"
    );
    std::fs::write(&path, [1, 2, 3, 4]).unwrap();
    assert!(fixture.service.send_websocket(send(file)).await.is_err());
    fixture
        .service
        .close_node(&fixture.owner, &request.node_id)
        .await
        .unwrap();
    std::fs::write(&path, b"released").unwrap();
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn observer_handoff_keeps_one_http_request_and_one_ordered_socket() {
    let fixture = Fixture::new(Duration::from_secs(45), true).await;
    let mut origin = Server::new().await;
    let mut echo = Echo::new(Mode::Echo).await;
    let request = fixture.request(&format!("{}/stall", origin.url)).await;
    let socket = fixture.ws_request(&echo.url).await;
    let service = &fixture.service;
    service.start(request.clone()).await.unwrap();
    origin.next().await;
    service.start_websocket(socket.clone()).await.unwrap();
    echo.header().await;
    fixture.ws_wait(&socket.session_id, |meta| meta.state == CollectionWsState::Connected).await;
    let owner = &fixture.owner;
    service.change_observer(owner, owner, None).await.unwrap();
    assert!(service.acknowledge(owner, 1).await.is_err());
    let token = uuid::Uuid::new_v4().to_string();
    assert!(service.change_observer(&token, owner, None).await.is_err());
    fixture.ws_send(&socket.session_id, CollectionWsFormat::Text, "first").await;
    assert_eq!(echo.next().await.bytes, 5);
    tokio::time::sleep(service.inner.ack_timeout + Duration::from_millis(100)).await;
    fixture.ws_wait(&socket.session_id, |meta| meta.received_messages == 1).await;
    assert_eq!(service.inner.state.lock().active.len(), 1);

    let (tx, mut rx) = mpsc::channel(1);
    let next = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(text) = body {
            let _ = tx.try_send(serde_json::from_str::<serde_json::Value>(&text).unwrap());
        }
        Ok(())
    });
    service.change_observer(owner, owner, Some((token.clone(), next))).await.unwrap();
    let snapshot = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap();
    assert_eq!(snapshot["sessionId"], token);
    assert_eq!(snapshot["executions"][0]["executionId"], request.execution_id);
    assert_eq!(snapshot["websockets"][0]["sessionId"], socket.session_id);
    service.acknowledge(&token, 1).await.unwrap();
    assert!(service.change_observer(owner, owner, None).await.is_err());
    service.disconnect(owner).await.unwrap();
    fixture.ws_send(&socket.session_id, CollectionWsFormat::Text, "second").await;
    assert_eq!(echo.next().await.bytes, 6);
    fixture.ws_wait(&socket.session_id, |meta| meta.received_messages == 2).await;
    let page = fixture.ws_page(&socket.session_id);
    assert_eq!(page.items.len(), 4);
    assert!(page.items.windows(2).all(|pair| pair[0].sequence > pair[1].sequence));
    assert!(origin.requests.try_recv().is_err());
    assert!(echo.headers.try_recv().is_err());
    assert!(echo.wire.try_recv().is_err());
    service.disconnect(&token).await.unwrap();
    assert!(service.inner.state.lock().active.is_empty());
    fixture.close().await;
    echo.close().await;
    origin.close().await;
}

#[tokio::test]
async fn websocket_lost_acknowledgements_cancel_and_join_active_transport() {
    let fixture = Fixture::new(Duration::from_secs(30), false).await;
    let server = Echo::new(Mode::Echo).await;
    let request = fixture.ws_request(&server.url).await;
    fixture.service.start_websocket(request).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while fixture.service.inner.ws_slots.available_permits() != 4 {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn simultaneous_http_and_websocket_starts_wait_for_consistent_snapshots() {
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let mut echo = Echo::new(Mode::Echo).await;
    let mut origin = Server::new().await;
    let mut sockets = Vec::new();
    let mut requests = Vec::new();
    for _ in 0..4 {
        sockets.push(fixture.ws_request(&echo.url).await);
        requests.push(fixture.request(&format!("{}/stall", origin.url)).await);
    }
    let starts = futures::future::join_all(sockets.iter().cloned().map(|request| {
        let service = fixture.service.clone();
        async move { service.start_websocket(request).await }
    }))
    .await;
    for started in starts {
        started.unwrap();
    }
    for request in sockets {
        let meta = fixture
            .ws_wait(&request.session_id, |meta| {
                meta.state == CollectionWsState::Connected || !meta.state.active()
            })
            .await;
        assert_eq!(meta.state, CollectionWsState::Connected, "{:?}", meta.error);
        echo.header().await;
    }
    let starts = futures::future::join_all(requests.iter().cloned().map(|request| {
        let service = fixture.service.clone();
        async move { service.start(request).await }
    }))
    .await;
    for started in starts {
        started.unwrap();
    }
    for _ in 0..4 {
        origin.next().await;
    }
    assert_eq!(fixture.service.inner.slots.available_permits(), 0);
    assert_eq!(fixture.service.inner.ws_slots.available_permits(), 0);
    fixture.close().await;
    origin.close().await;
    echo.close().await;
}

#[tokio::test]
async fn environment_websocket_freezes_variables_and_redacts_secret_message_echo() {
    use crate::modules::api_collections::environment::*;
    let fixture = Fixture::new(Duration::from_secs(30), true).await;
    let mut server = Echo::new(Mode::Echo).await;
    let mut secret = row("token", "");
    secret.secret = true;
    secret.has_secret = true;
    secret.secret_draft = Some(
        fixture
            .repo
            .stage_secret(StageCollectionSecretRequest {
                node_id: GLOBAL_ENVIRONMENT.into(),
                purpose: CollectionSecretPurpose::Parameter {
                    row_id: secret.id.clone(),
                },
                value: "ws-environment-private".into(),
            })
            .await
            .unwrap(),
    );
    fixture
        .repo
        .mutate_environment(MutateCollectionEnvironmentRequest {
            expected_revision: 0,
            action: CollectionEnvironmentAction::Save {
                id: GLOBAL_ENVIRONMENT.into(),
                variables: vec![row("socket", &server.url), secret],
            },
        })
        .await
        .unwrap();
    let mut request = fixture.ws_request("[socket]").await;
    request.configuration.environment_id = Some(GLOBAL_ENVIRONMENT.into());
    fixture
        .service
        .start_websocket(request.clone())
        .await
        .unwrap();
    fixture
        .ws_wait(&request.session_id, |meta| {
            meta.state == CollectionWsState::Connected
        })
        .await;
    server.header().await;
    fixture
        .ws_send(&request.session_id, CollectionWsFormat::Text, "[token]")
        .await;
    let wire = server.next().await;
    assert_eq!(
        wire.hash,
        <[u8; 32]>::from(Sha256::digest(b"ws-environment-private"))
    );
    fixture
        .ws_wait(&request.session_id, |meta| meta.received_messages >= 1)
        .await;
    let messages = fixture.ws_page(&request.session_id);
    assert!(
        messages
            .items
            .iter()
            .all(|item| !item.preview.contains("ws-environment-private"))
    );
    fixture.close().await;
    server.close().await;
}
