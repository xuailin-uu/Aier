use super::*;
use crate::modules::api_collections::{
    body::{CollectionBodyKind, CollectionHttpConfiguration},
    protocol::CollectionProtocol,
};
use sha2::Digest;
#[path = "../../../../../test/fixtures/api_collection_protocol.rs"]
pub(super) mod wire_fixture;
use wire_fixture::ProtocolFixture;

async fn request(
    fixture: &Fixture,
    url: String,
    protocol: CollectionProtocol,
) -> StartCollectionHttpRequest {
    let mut request = fixture.request(&url).await;
    let mut http = CollectionHttpConfiguration::default();
    http.settings.protocol = protocol;
    request.http = Some(http);
    request
}
#[tokio::test]
async fn real_protocol_matrix_negotiates_tls_alpn_and_quic_without_fallback() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    *fixture.service.inner.test_roots.lock() = vec![server.root.clone()];
    for (protocol, scheme, port, expected) in [
        (
            CollectionProtocol::Auto,
            "http",
            server.http_port,
            "HTTP/1.1",
        ),
        (
            CollectionProtocol::Http11,
            "http",
            server.http_port,
            "HTTP/1.1",
        ),
        (
            CollectionProtocol::Http2,
            "http",
            server.http2_port,
            "HTTP/2.0",
        ),
        (
            CollectionProtocol::Auto,
            "https",
            server.https_port,
            "HTTP/2.0",
        ),
        (
            CollectionProtocol::Http11,
            "https",
            server.https_port,
            "HTTP/1.1",
        ),
        (
            CollectionProtocol::Http2,
            "https",
            server.https_port,
            "HTTP/2.0",
        ),
        (
            CollectionProtocol::Http3,
            "https",
            server.http3_port,
            "HTTP/3.0",
        ),
    ] {
        let request = request(
            &fixture,
            format!("{scheme}://localhost:{port}/echo?q=中文"),
            protocol,
        )
        .await;
        let response = fixture.send(request).await;
        let wire = server.next().await;
        assert_eq!(response.execution.protocol.as_deref(), Some(expected));
        assert_eq!(wire.protocol, expected);
        assert!(wire.target.contains("q=%E4%B8%AD%E6%96%87"));
        if protocol == CollectionProtocol::Http3 || expected == "HTTP/2.0" {
            assert!(
                !wire
                    .headers
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("connection"))
            );
        }
    }
    let request = request(
        &fixture,
        format!("http://localhost:{}/wrong", server.http_port),
        CollectionProtocol::Http2,
    )
    .await;
    let id = request.execution_id.clone();
    fixture.service.start(request).await.unwrap();
    assert_eq!(fixture.finish(&id).await.state, CollectionHttpState::Failed);
    assert!(server.received.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn http2_http3_stream_utf8_bodies_and_nine_method_semantics() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    *fixture.service.inner.test_roots.lock() = vec![server.root.clone()];
    for (protocol, port) in [
        (CollectionProtocol::Http2, server.https_port),
        (CollectionProtocol::Http3, server.http3_port),
    ] {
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
            let mut request =
                request(&fixture, format!("https://localhost:{port}/echo"), protocol).await;
            request.method = method;
            if matches!(
                method,
                CollectionHttpMethod::Post
                    | CollectionHttpMethod::Put
                    | CollectionHttpMethod::Patch
            ) {
                let http = request.http.as_mut().unwrap();
                http.body.kind = CollectionBodyKind::Text;
                http.body.text.text = "中文\r\nprotocol body".repeat(8192);
            }
            let response = fixture.send(request).await;
            let wire = server.next().await;
            assert_eq!(wire.method, method.wire_method().as_str());
            if matches!(
                method,
                CollectionHttpMethod::Post
                    | CollectionHttpMethod::Put
                    | CollectionHttpMethod::Patch
            ) {
                assert_eq!(wire.size, "中文\r\nprotocol body".len() * 8192);
                assert_eq!(
                    wire.sha256,
                    format!(
                        "{:x}",
                        sha2::Sha256::digest("中文\r\nprotocol body".repeat(8192).as_bytes())
                    )
                );
            }
            if matches!(
                method,
                CollectionHttpMethod::Head | CollectionHttpMethod::Connect
            ) {
                assert!(response.body.is_empty());
            }
            if method == CollectionHttpMethod::Connect {
                assert!(wire.target.contains(&format!("localhost:{port}")));
            }
        }
    }
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn trusted_root_still_enforces_hostname_and_ssl_disable_is_execution_local() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    *fixture.service.inner.test_roots.lock() = vec![server.root.clone()];
    for (protocol, port) in [
        (CollectionProtocol::Http11, server.https_port),
        (CollectionProtocol::Http2, server.https_port),
        (CollectionProtocol::Http3, server.http3_port),
    ] {
        let valid = request(
            &fixture,
            format!("https://localhost:{port}/valid"),
            protocol,
        )
        .await;
        fixture.send(valid).await;
        server.next().await;
        for verify in [true, false, true] {
            let mut wrong = request(
                &fixture,
                format!("https://127.0.0.1:{port}/wrong-host"),
                protocol,
            )
            .await;
            wrong.http.as_mut().unwrap().settings.verify_ssl = verify;
            let id = wrong.execution_id.clone();
            fixture.service.start(wrong).await.unwrap();
            assert_eq!(
                fixture.finish(&id).await.state,
                if verify {
                    CollectionHttpState::Failed
                } else {
                    CollectionHttpState::Completed
                }
            );
            if !verify {
                server.next().await;
            }
        }
    }
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn protocol_header_and_cleartext_quic_errors_do_not_send_or_enter_history() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    for protocol in [CollectionProtocol::Http2, CollectionProtocol::Http3] {
        let mut bad = request(
            &fixture,
            format!("https://localhost:{}/echo", server.https_port),
            protocol,
        )
        .await;
        bad.configuration.headers.push(row("Connection", "close"));
        let id = bad.execution_id.clone();
        fixture.service.start(bad).await.unwrap();
        assert_eq!(
            fixture.finish(&id).await.error.unwrap().code,
            "collection.protocol_header"
        );
    }
    let bad = request(
        &fixture,
        format!("http://localhost:{}/echo", server.http_port),
        CollectionProtocol::Http3,
    )
    .await;
    let id = bad.execution_id.clone();
    fixture.service.start(bad).await.unwrap();
    assert_eq!(
        fixture.finish(&id).await.error.unwrap().code,
        "collection.protocol_requires_https"
    );
    assert!(server.received.try_recv().is_err());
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
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn http2_and_quic_cancellation_await_all_owned_drivers() {
    let fixture = Fixture::new(Duration::from_secs(10), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    *fixture.service.inner.test_roots.lock() = vec![server.root.clone()];
    for (protocol, port) in [
        (CollectionProtocol::Http2, server.https_port),
        (CollectionProtocol::Http3, server.http3_port),
    ] {
        let request = request(
            &fixture,
            format!("https://localhost:{port}/stall"),
            protocol,
        )
        .await;
        let node = request.node_id.clone();
        let id = request.execution_id.clone();
        fixture.service.start(request).await.unwrap();
        server.next().await;
        fixture
            .service
            .stop_node(&fixture.owner, &node)
            .await
            .unwrap();
        assert_eq!(
            fixture.finish(&id).await.state,
            CollectionHttpState::Cancelled
        );
        assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn cancelling_http2_and_http3_backpressure_releases_the_real_upload_handle() {
    use crate::modules::api_collections::{body::MAX_UPLOAD_BYTES, files};
    let fixture = Fixture::new(Duration::from_secs(10), true).await;
    let mut server = ProtocolFixture::new().await.unwrap();
    *fixture.service.inner.test_roots.lock() = vec![server.root.clone()];
    let path = fixture._dir.path().join("protocol-upload.bin");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(MAX_UPLOAD_BYTES)
        .unwrap();
    for (protocol, port) in [
        (CollectionProtocol::Http2, server.https_port),
        (CollectionProtocol::Http3, server.http3_port),
    ] {
        let mut request = request(
            &fixture,
            format!("https://localhost:{port}/backpressure"),
            protocol,
        )
        .await;
        request.method = CollectionHttpMethod::Post;
        let http = request.http.as_mut().unwrap();
        http.body.kind = CollectionBodyKind::File;
        http.body.file = Some(
            fixture
                .repo
                .file_grants
                .stage(
                    &fixture.owner,
                    &request.node_id,
                    files::inspect_selected(&path).unwrap(),
                )
                .unwrap(),
        );
        let node = request.node_id.clone();
        let id = request.execution_id.clone();
        fixture.service.start(request).await.unwrap();
        server.next().await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        fixture
            .service
            .stop_node(&fixture.owner, &node)
            .await
            .unwrap();
        assert_eq!(
            fixture.finish(&id).await.state,
            CollectionHttpState::Cancelled
        );
        // Windows' upload handle denies write sharing until its destructor.
        let writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        drop(writer);
        assert_eq!(fixture.service.inner.slots.available_permits(), 4);
    }
    fixture.close().await;
    server.close().await;
}
