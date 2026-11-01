use super::*;
use crate::modules::{
    api_capture::CaptureService,
    api_collections::{body::CollectionHttpConfiguration, protocol::CollectionProtocol},
};

async fn setup(
    root: Option<reqwest::Certificate>,
    proxy: Option<String>,
    bypass: &str,
) -> (tempfile::TempDir, CaptureService, Fixture) {
    let dir = tempfile::tempdir().unwrap();
    let capture = CaptureService::collection_fixture(dir.path(), proxy, bypass, root).await;
    let fixture = Fixture::with_capture(Duration::from_secs(10), true, Some(capture.clone())).await;
    (dir, capture, fixture)
}
async fn follow(fixture: &Fixture, url: &str) -> StartCollectionHttpRequest {
    let mut request = fixture.request(url).await;
    let mut http = CollectionHttpConfiguration::default();
    http.settings.follow_debug = true;
    request.http = Some(http);
    request
}
async fn close(fixture: Fixture, capture: CaptureService) {
    fixture.close().await;
    capture.shutdown();
    capture.wait_for_shutdown().await;
    assert_eq!(capture.collection_fixture_connections(), 0);
    assert!(!capture.status().running);
}
#[tokio::test]
async fn following_http_correlates_request_without_injecting_internal_headers() {
    let (_dir, capture, fixture) = setup(None, None, "").await;
    let mut server = Server::new().await;
    let request = follow(&fixture, &format!("{}/echo?p=中文", server.url)).await;
    let node = request.node_id.clone();
    let execution = request.execution_id.clone();
    let response = fixture.send(request).await;
    assert_eq!(response.execution.status, Some(200));
    let wire = server.next().await;
    assert!(wire.starts_with("GET /echo?p=%E4%B8%AD%E6%96%87 HTTP/1.1"));
    assert!(!wire.contains(&execution));
    assert!(!wire.contains(&node));
    let records = capture.list();
    assert_eq!(records.len(), 1);
    let source = records[0].collection_source.as_ref().unwrap();
    assert_eq!(source.execution_id, execution);
    assert_eq!(source.node_id, node);
    assert_eq!(capture.collection_fixture_connections(), 0);
    let off = fixture.request(&format!("{}/off", server.url)).await;
    fixture.send(off).await;
    server.next().await;
    assert_eq!(capture.list().len(), 1);
    close(fixture, capture).await;
    server.close().await;
}
#[tokio::test]
async fn following_https_uses_private_ca_and_preserves_upstream_ssl_verification() {
    use super::protocol_tests::wire_fixture::ProtocolFixture;
    let mut server = ProtocolFixture::new().await.unwrap();
    let root = reqwest::Certificate::from_der(&server.root).unwrap();
    let (_dir, capture, fixture) = setup(Some(root), None, "").await;
    let url = format!("https://localhost:{}/echo", server.https_port);
    let response = fixture.send(follow(&fixture, &url).await).await;
    assert_eq!(response.execution.status, Some(200));
    assert_eq!(response.execution.protocol.as_deref(), Some("HTTP/1.1"));
    let wire = server.received.recv().await.unwrap();
    assert_eq!(wire.protocol, "HTTP/2.0");
    assert_eq!(
        capture.list()[0]
            .collection_source
            .as_ref()
            .unwrap()
            .execution_id,
        response.execution.execution_id
    );
    let mismatch = format!("https://127.0.0.1:{}/echo", server.https_port);
    let rejected = fixture.send(follow(&fixture, &mismatch).await).await;
    assert_eq!(rejected.execution.status, Some(502));
    let mut unchecked = follow(&fixture, &mismatch).await;
    unchecked.http.as_mut().unwrap().settings.verify_ssl = false;
    assert_eq!(fixture.send(unchecked).await.execution.status, Some(200));
    assert_eq!(
        fixture
            .send(follow(&fixture, &mismatch).await)
            .await
            .execution
            .status,
        Some(502)
    );
    assert_eq!(capture.collection_fixture_connections(), 0);
    close(fixture, capture).await;
    server.close().await;
}
#[tokio::test]
async fn pause_stop_and_explicit_protocol_errors_do_not_send_or_create_history() {
    let (_dir, capture, fixture) = setup(None, None, "").await;
    let server = Server::new().await;
    for protocol in [CollectionProtocol::Http2, CollectionProtocol::Http3] {
        let mut request = follow(&fixture, &server.url).await;
        request.http.as_mut().unwrap().settings.protocol = protocol;
        let id = request.execution_id.clone();
        fixture.service.start(request).await.unwrap();
        assert_eq!(
            fixture.finish(&id).await.error.unwrap().code,
            "collection.capture_protocol_incompatible"
        );
    }
    capture.pause(true).unwrap();
    let request = follow(&fixture, &server.url).await;
    let id = request.execution_id.clone();
    fixture.service.start(request).await.unwrap();
    assert_eq!(
        fixture.finish(&id).await.error.unwrap().code,
        "collection.capture_paused"
    );
    capture.pause(false).unwrap();
    capture.stop().await.unwrap();
    let request = follow(&fixture, &server.url).await;
    let id = request.execution_id.clone();
    fixture.service.start(request).await.unwrap();
    assert_eq!(
        fixture.finish(&id).await.error.unwrap().code,
        "collection.capture_stopped"
    );
    assert_eq!(
        fixture
            .repo
            .history_page(
                crate::modules::api_collections::history::ListCollectionHistoryRequest {
                    collection_id: fixture.root.id.clone(),
                    offset: 0,
                    limit: 25
                }
            )
            .await
            .unwrap()
            .total,
        0
    );
    assert!(capture.list().is_empty());
    close(fixture, capture).await;
    server.close().await;
}
#[tokio::test]
async fn stopping_capture_ends_inflight_follow_and_releases_socket_and_source() {
    let (_dir, capture, fixture) = setup(None, None, "").await;
    let address: std::net::SocketAddr = capture.status().address.parse().unwrap();
    let mut server = Server::new().await;
    let request = follow(&fixture, &format!("{}/stall", server.url)).await;
    let id = request.execution_id.clone();
    fixture.service.start(request).await.unwrap();
    server.next().await;
    capture.stop().await.unwrap();
    let meta = fixture.finish(&id).await;
    assert_eq!(meta.state, CollectionHttpState::Failed);
    assert_eq!(meta.error.unwrap().code, "collection.capture_stopped");
    assert_eq!(capture.collection_fixture_connections(), 0);
    let listener = TcpListener::bind(address).await.unwrap();
    drop(listener);
    close(fixture, capture).await;
    server.close().await;
}
#[tokio::test]
async fn disabling_follow_retains_original_proxy_and_its_bypass() {
    let mut upstream = Server::new().await;
    let mut origin = Server::new().await;
    let (_dir, capture, fixture) = setup(None, Some(upstream.url.clone()), "localhost").await;
    fixture
        .send(fixture.request(&format!("{}/original", origin.url)).await)
        .await;
    let wire = upstream.next().await;
    assert!(wire.starts_with(&format!("GET {}/original HTTP/1.1", origin.url)));
    let local = origin.url.replace("127.0.0.1", "localhost");
    fixture
        .send(fixture.request(&format!("{local}/bypass")).await)
        .await;
    assert!(origin.next().await.starts_with("GET /bypass HTTP/1.1"));
    assert!(capture.list().is_empty());
    close(fixture, capture).await;
    upstream.close().await;
    origin.close().await;
}
#[tokio::test]
async fn following_preview_and_curl_mask_known_credentials_but_wire_keeps_them() {
    let (_dir, capture, fixture) = setup(None, None, "").await;
    let mut server = Server::new().await;
    let mut request = follow(&fixture, &format!("{}/echo", server.url)).await;
    let secret = "fixture-follow-private-value";
    request.configuration.authorization.kind = CollectionAuthType::Bearer;
    request.configuration.authorization.has_secret = true;
    request.configuration.authorization.secret_draft = Some(fixture.repo.stage_secret(crate::modules::api_collections::configuration::StageCollectionSecretRequest {
        node_id: request.node_id.clone(),
        purpose: crate::modules::api_collections::configuration::CollectionSecretPurpose::Authorization { kind: CollectionAuthType::Bearer }, value: secret.into(),
    }).await.unwrap());
    fixture.send(request).await;
    assert!(server.next().await.contains(secret));
    let records = capture.list();
    let detail = capture.detail(records[0].id).unwrap();
    assert!(!serde_json::to_string(&detail).unwrap().contains(secret));
    assert!(
        !capture
            .export_curl(vec![records[0].id])
            .unwrap()
            .contains(secret)
    );
    close(fixture, capture).await;
    server.close().await;
}

#[tokio::test]
async fn followed_connect_is_an_attributed_proxy_tunnel_and_is_closed_after_headers() {
    let (_dir, capture, fixture) = setup(None, None, "").await;
    let server = Server::new().await;
    let mut request = follow(&fixture, &server.url).await;
    request.method = CollectionHttpMethod::Connect;
    let response = fixture.send(request).await;
    assert_eq!(response.execution.status, Some(200));
    assert!(response.body.is_empty());
    let records = capture.list();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].method, "CONNECT");
    assert_eq!(
        records[0].collection_source.as_ref().unwrap().execution_id,
        response.execution.execution_id
    );
    assert_eq!(capture.collection_fixture_connections(), 0);
    close(fixture, capture).await;
    server.close().await;
}
