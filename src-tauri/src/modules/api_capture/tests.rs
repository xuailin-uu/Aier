use super::*;
use http::{HeaderMap, HeaderValue};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn fixture(response: &'static [u8]) -> (SocketAddr, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 8192];
        let n = stream.read(&mut request).await.unwrap();
        request.truncate(n);
        stream.write_all(response).await.unwrap();
        stream.shutdown().await.unwrap();
        request
    });
    (address, task)
}
pub(super) async fn capture(
    ca: Option<Arc<Authority>>,
    client: connection::ClientFactory,
) -> (SocketAddr, Arc<Inner>, CancellationToken, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let inner = Arc::new(Inner {
        store: Mutex::new(CaptureStore::default()),
        changed: Notify::new(),
        blocking: Arc::new(Semaphore::new(4)),
        shutdown: CancellationToken::new(),
        tls_jobs: tokio_util::task::TaskTracker::new(),
        follows: Mutex::new(Default::default()),
    });
    inner.store.lock().status.running = true;
    let cancel = CancellationToken::new();
    let worker_inner = inner.clone();
    let worker_cancel = cancel.clone();
    let task = tokio::spawn(async move {
        proxy::run(
            listener,
            client,
            ca,
            Default::default(),
            worker_inner,
            worker_cancel,
        )
        .await
    });
    (address, inner, cancel, task)
}
fn direct() -> connection::ClientFactory {
    connection::ClientFactory::default()
}
fn proxied(address: SocketAddr) -> reqwest::Client {
    reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
        .build()
        .unwrap()
}

#[test]
fn invalid_listen_addresses_are_rejected() {
    for (ip, port) in [
        ("0.0.0.0", 9000),
        ("::", 9000),
        ("224.0.0.1", 9000),
        ("example.com", 9000),
        ("127.0.0.1", 0),
        ("127.0.0.1", 80),
    ] {
        assert!(
            proxy::listen_address(&CaptureListenRequest {
                system_proxy: false,
                ip: ip.into(),
                port
            })
            .is_err()
        );
    }
    assert!(
        proxy::listen_address(&CaptureListenRequest {
            system_proxy: false,
            ip: "127.0.0.1".into(),
            port: 9000
        })
        .is_ok()
    );
    assert!(
        proxy::listen_address(&CaptureListenRequest {
            system_proxy: false,
            ip: "::1".into(),
            port: 9000
        })
        .is_ok()
    );
}
#[test]
fn unknown_input_fields_are_rejected() {
    assert!(
        serde_json::from_str::<CaptureListenRequest>(
            r#"{"ip":"127.0.0.1","port":9000,"shell":"cmd"}"#
        )
        .is_err()
    );
}
#[test]
fn hop_by_hop_and_proxy_credentials_are_not_forwarded() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "connection",
        HeaderValue::from_static("x-private, keep-alive"),
    );
    headers.insert("x-private", HeaderValue::from_static("secret"));
    headers.insert(
        "proxy-authorization",
        HeaderValue::from_static("Basic secret"),
    );
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer forwarded"),
    );
    proxy::strip_hop_headers(&mut headers, false);
    assert!(!headers.contains_key("connection"));
    assert!(!headers.contains_key("x-private"));
    assert!(!headers.contains_key("proxy-authorization"));
    assert!(headers.contains_key("authorization"));
}
#[tokio::test]
async fn forwards_http_and_captures_headers_and_json() {
    let (upstream, source) = fixture(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nConnection: close\r\n\r\n{\"ok\":true}").await;
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let result = proxied(address)
        .get(format!("http://{upstream}/hello?q=one&q=two"))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 200);
    assert_eq!(result.text().await.unwrap(), "{\"ok\":true}");
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    let store = inner.store.lock();
    assert_eq!(store.records.len(), 1);
    let record = store.records[0].lock().snapshot();
    assert_eq!(record.response_body, "{\"ok\":true}");
    assert_eq!(record.summary.status, Some(200));
    assert_eq!(
        record
            .response_headers
            .iter()
            .filter(|h| h.name == "set-cookie")
            .count(),
        2
    );
    assert_eq!(record.summary.state, "completed");
    assert!(TcpListener::bind(address).await.is_ok());
}
#[tokio::test]
async fn pause_keeps_proxy_forwarding_without_new_records() {
    let (upstream, source) = fixture(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").await;
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    inner.store.lock().status.paused = true;
    assert_eq!(
        proxied(address)
            .get(format!("http://{upstream}/"))
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    assert!(inner.store.lock().records.is_empty());
}
#[tokio::test]
async fn clearing_does_not_resurrect_an_inflight_record() {
    let (upstream, source) =
        fixture(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let response = proxied(address)
        .get(format!("http://{upstream}/"))
        .send()
        .await
        .unwrap();
    inner.store.lock().clear();
    assert_eq!(response.text().await.unwrap(), "ok");
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    assert!(inner.store.lock().records.is_empty());
}
#[tokio::test]
async fn certificate_signed_https_is_decrypted() {
    crate::install_rustls_crypto_provider();
    let source_ca = Arc::new(Authority::generate().unwrap());
    let config = source_ca.server_config("localhost").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let source = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut stream = tokio_rustls::TlsAcceptor::from(config)
            .accept(socket)
            .await
            .unwrap();
        let mut request = [0; 8192];
        stream.read(&mut request).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsecret")
            .await
            .unwrap();
        stream.shutdown().await.unwrap();
    });
    let capture_ca = Arc::new(Authority::generate().unwrap());
    let client = connection::ClientFactory::default()
        .with_root(reqwest::Certificate::from_der(&source_ca.der).unwrap());
    let (address, inner, cancel, worker) = capture(Some(capture_ca.clone()), client).await;
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
        .add_root_certificate(reqwest::Certificate::from_der(&capture_ca.der).unwrap())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("https://localhost:{}/secure", upstream.port()))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "secret"
    );
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    let store = inner.store.lock();
    assert_eq!(store.records.len(), 1);
    let record = store.records[0].lock().snapshot();
    assert_eq!(record.response_body, "secret");
    assert!(record.summary.url.starts_with("https://localhost:"));
}
#[tokio::test]
async fn shutdown_releases_idle_connections_and_listener() {
    let (address, inner, _, worker) = capture(None, direct()).await;
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.write_all(b"GET ").await.unwrap();
    inner.shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(TcpListener::bind(address).await.is_ok());
    let mut byte = [0];
    assert!(matches!(socket.read(&mut byte).await, Ok(0) | Err(_)));
}
#[tokio::test]
async fn refuses_proxy_recursion() {
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let result = proxied(address)
        .get(format!("http://{address}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 400);
    cancel.cancel();
    worker.await.unwrap();
    assert!(inner.store.lock().records.is_empty());
}
#[tokio::test]
async fn upstream_failure_is_visible_in_capture() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unavailable = listener.local_addr().unwrap();
    drop(listener);
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    assert_eq!(
        proxied(address)
            .get(format!("http://{unavailable}/"))
            .send()
            .await
            .unwrap()
            .status(),
        502
    );
    cancel.cancel();
    worker.await.unwrap();
    assert_eq!(
        inner.store.lock().records[0].lock().data.summary.state,
        "failed"
    );
}

#[tokio::test]
async fn previews_are_bounded_and_forwarding_is_not_truncated() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let source = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 8192];
        socket.read(&mut request).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 131072\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        socket.write_all(&vec![b'x'; 131072]).await.unwrap();
        socket.shutdown().await.unwrap();
    });
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let bytes = proxied(address)
        .get(format!("http://{upstream}/"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.len(), 131072);
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    let store = inner.store.lock();
    let record = store.records[0].lock();
    assert_eq!(record.response.len(), store::MAX_PREVIEW);
    assert!(record.data.response_truncated);
    assert_eq!(record.data.summary.size, 131072);
}
#[tokio::test]
async fn ring_retention_and_favorites_are_bounded() {
    let (upstream, source) = fixture(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").await;
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    proxied(address)
        .get(format!("http://{upstream}/"))
        .send()
        .await
        .unwrap();
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    let mut store = inner.store.lock();
    let template = store.records[0].lock().data.clone();
    for _ in 0..400 {
        let r = store.insert(template.clone());
        r.lock().data.summary.favorite = true;
    }
    assert_eq!(store.records.len(), store::MAX_RECORDS);
    assert_eq!(store.status.evicted, 101);
    store.clear();
    assert_eq!(store.status.count, 0);
    assert_eq!(store.status.evicted, 0);
}
#[tokio::test]
async fn start_requires_a_live_consumer() {
    let directory = tempfile::tempdir().unwrap();
    let service = CaptureService::new(
        directory.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
    );
    assert!(
        matches!(service.start(CaptureListenRequest { system_proxy: false, ip: "127.0.0.1".into(), port: 19009 }).await, Err(e) if e.code == "capture.channel_closed")
    );
    service.stop().await.unwrap();
    service.stop().await.unwrap();
}
#[tokio::test]
async fn trust_changes_require_confirmation() {
    let directory = tempfile::tempdir().unwrap();
    let service = CaptureService::new(
        directory.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
    );
    let result = service.certificate_trust(true, false).await;
    assert!(matches!(result, Err(e) if e.code == "capture.confirmation_required"));
    assert!(!directory.path().join("capture-ca.dpapi").exists());
}
async fn owned_capture() -> (tempfile::TempDir, CaptureService, SocketAddr, String) {
    let directory = tempfile::tempdir().unwrap();
    let service = CaptureService::new(
        directory.path(), TaskRegistry::default(), Arc::new(Semaphore::new(4)),
    );
    let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = probe.local_addr().unwrap();
    drop(probe);
    let id = service.subscribe(Channel::new(|_| Ok(()))).await.unwrap();
    service.start(CaptureListenRequest {
        ip: "127.0.0.1".into(),
        port: address.port(),
        system_proxy: false,
    }).await.unwrap();
    (directory, service, address, id)
}

#[tokio::test]
async fn active_capture_handoff_joins_the_consumer_but_keeps_one_listener_across_the_ack_deadline() {
    let (_profile, service, address, id) = owned_capture().await;
    assert!(service.detach("stale").await.is_err());
    assert!(!service.tasks.detach_if_idle(|| {}));
    service.pause(true).unwrap();
    service.detach(&id).await.unwrap();
    service.detach(&id).await.unwrap();
    assert!(service.tasks.detach_if_idle(|| {}));
    assert!(service.tasks.has_update_blockers());
    assert_eq!(service.tasks.active_counts().get("capture-listener"), Some(&1));
    assert!(!service.tasks.active_counts().contains_key("capture-channel"));
    service.disconnect(&id).await;
    tokio::time::sleep(Duration::from_millis(10_250)).await;
    assert!(service.status().paused && service.status().running);
    assert!(TcpListener::bind(address).await.is_err());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let output = observed.clone();
    let next = service.subscribe(Channel::new(move |notice| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = notice {
            output.lock().push(serde_json::from_str::<serde_json::Value>(&raw).unwrap());
        }
        Ok(())
    })).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while observed.lock().is_empty() { tokio::task::yield_now().await; }
    }).await.unwrap();
    let notice = observed.lock()[0].clone();
    assert_eq!(notice["sessionId"], next);
    assert_eq!(notice["status"]["revision"], service.status().revision);
    assert_eq!(notice["status"]["paused"], true);
    assert!(service.acknowledge(&id, 1).await.is_err());
    assert!(service.detach(&id).await.is_err());
    service.disconnect(&id).await;
    service.close_detached().await.unwrap();
    assert!(service.status().running);
    service.acknowledge(&next, 1).await.unwrap();
    service.detach(&next).await.unwrap();
    service.close_detached().await.unwrap();
    service.close_detached().await.unwrap();
    assert!(TcpListener::bind(address).await.is_ok());
    assert!(!service.status().running);
    assert!(!service.tasks.has_update_blockers());
    assert!(service.tasks.active_counts().is_empty());
}

#[tokio::test]
async fn missing_ack_still_stops_capture_and_releases_the_socket() {
    let (_profile, service, address, id) = owned_capture().await;
    tokio::time::timeout(Duration::from_secs(15), service.tasks.wait_for_window_idle())
        .await.expect("unacknowledged consumer must terminate");
    assert!(!service.status().running);
    assert!(service.detach(&id).await.is_err());
    assert!(service.tasks.active_counts().is_empty());
    assert!(TcpListener::bind(address).await.is_ok());
}

#[tokio::test]
async fn shutdown_joins_a_listener_that_no_longer_has_a_page() {
    let (_profile, service, address, id) = owned_capture().await;
    service.detach(&id).await.unwrap();
    service.shutdown();
    service.wait_for_shutdown().await;
    assert!(service.tasks.active_counts().is_empty());
    assert!(TcpListener::bind(address).await.is_ok());
}

#[tokio::test]
async fn disconnect_waits_for_port_release_and_start_is_exclusive() {
    let directory = tempfile::tempdir().unwrap();
    let service = CaptureService::new(
        directory.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
    );
    let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = probe.local_addr().unwrap();
    drop(probe);
    let channel = Channel::new(|_| Ok(()));
    let id = service.subscribe(channel).await.unwrap();
    let request = CaptureListenRequest {
        system_proxy: false,
        ip: "127.0.0.1".into(),
        port: address.port(),
    };
    service.start(request.clone()).await.unwrap();
    assert!(matches!(service.start(request).await, Err(e) if e.code == "capture.already_running"));
    service.disconnect(&id).await;
    assert!(!service.status().running);
    assert!(TcpListener::bind(address).await.is_ok());
    service.disconnect(&id).await;
}

#[tokio::test]
async fn stopping_and_disconnecting_archive_separate_sessions_without_duplicate_requests() {
    let directory = tempfile::tempdir().unwrap();
    let blocking = Arc::new(Semaphore::new(4));
    let mut service =
        CaptureService::new(directory.path(), TaskRegistry::default(), blocking.clone());
    service.history =
        crate::infrastructure::capture_history_repository::CaptureHistoryRepository::for_test(
            directory.path(),
            blocking.clone(),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    for index in 0..2 {
        let owner = service.subscribe(Channel::new(|_| Ok(()))).await.unwrap();
        service
            .start(CaptureListenRequest {
                ip: "127.0.0.1".into(),
                port: address.port(),
                system_proxy: false,
            })
            .await
            .unwrap();
        let record = serde_json::from_value(serde_json::json!({
            "summary":{"collectionSource":null,"id":0,"method":"GET","url":format!("http://127.0.0.1/session/{index}"),"protocol":"HTTP/1.1","status":200,"state":"completed","serverAddress":"127.0.0.1:80","application":null,"durationMs":1,"size":2,"contentType":"text/plain","startedAt":chrono::Utc::now().to_rfc3339(),"favorite":false,"highlight":"none"},
            "requestProtocol":"HTTP/1.1","requestHeaders":[],"responseHeaders":[],"requestBody":"","responseBody":"ok","requestTruncated":false,"responseTruncated":false,"requestBinary":false,"responseBinary":false,"error":null
        })).unwrap();
        service.inner.store.lock().insert(record);
        if index == 0 {
            service.stop().await.unwrap();
        }
        service.disconnect(&owner).await;
        assert!(!service.status().running);
        assert!(TcpListener::bind(address).await.is_ok());
        assert_eq!(service.history.list().await.unwrap().len(), index + 1);
    }
    service.stop().await.unwrap();
    let entries = service.history.list().await.unwrap();
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(
            service
                .history
                .detail(entry.id)
                .await
                .unwrap()
                .records
                .len(),
            1
        );
    }
    service.shutdown();
    service.wait_for_shutdown().await;
    assert_eq!(blocking.available_permits(), 4);
}

#[tokio::test]
async fn websocket_upgrade_remains_a_bidirectional_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let source = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).await.unwrap();
            request.push(byte[0]);
        }
        socket.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n").await.unwrap();
        let mut data = [0; 4];
        socket.read_exact(&mut data).await.unwrap();
        socket.write_all(&data).await.unwrap();
    });
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.write_all(format!("GET http://{upstream}/chat HTTP/1.1\r\nHost: {upstream}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let mut byte = [0];
    while !response.ends_with(b"\r\n\r\n") {
        tokio::time::timeout(Duration::from_secs(2), socket.read_exact(&mut byte))
            .await
            .unwrap()
            .unwrap();
        response.push(byte[0]);
    }
    assert!(response.starts_with(b"HTTP/1.1 101"));
    socket.write_all(&[1, 2, 3, 4]).await.unwrap();
    let mut echo = [0; 4];
    tokio::time::timeout(Duration::from_secs(2), socket.read_exact(&mut echo))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echo, [1, 2, 3, 4]);
    source.await.unwrap();
    drop(socket);
    cancel.cancel();
    worker.await.unwrap();
    assert_eq!(
        inner.store.lock().records[0].lock().data.summary.protocol,
        "WebSocket"
    );
}
#[tokio::test]
async fn https_without_certificate_stays_an_opaque_tunnel() {
    crate::install_rustls_crypto_provider();
    let ca = Authority::generate().unwrap();
    let config = ca.server_config("localhost").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let source = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_rustls::TlsAcceptor::from(config)
            .accept(socket)
            .await
            .unwrap();
        let mut buffer = [0; 8192];
        socket.read(&mut buffer).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsecret")
            .await
            .unwrap();
        socket.shutdown().await.unwrap();
    });
    let (address, inner, cancel, worker) = capture(None, direct()).await;
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
        .add_root_certificate(reqwest::Certificate::from_der(&ca.der).unwrap())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("https://localhost:{}/", upstream.port()))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "secret"
    );
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    let store = inner.store.lock();
    let record = store.records[0].lock().snapshot();
    assert_eq!(record.summary.method, "CONNECT");
    assert_eq!(record.response_body, "");
    assert!(record.error.unwrap().contains("未解密"));
}
