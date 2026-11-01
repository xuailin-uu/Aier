use super::*;
use crate::modules::api_collections::{body::CollectionHttpConfiguration, history::*};

#[tokio::test]
async fn settings_defaults_and_disabled_flags_change_wire_and_history() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let defaults = CollectionHttpConfiguration::default().settings;
    assert!(
        defaults.save_history
            && defaults.use_cookies
            && defaults.request_id
            && defaults.verify_ssl
            && defaults.omit_empty_equals
            && defaults.url_suggestions
    );
    let mut request = fixture
        .request(&format!("{}/echo?empty=", server.url))
        .await;
    let mut http = CollectionHttpConfiguration::default();
    http.settings.save_history = false;
    http.settings.use_cookies = false;
    http.settings.request_id = false;
    http.settings.omit_empty_equals = false;
    http.settings.url_suggestions = false;
    request.http = Some(http);
    fixture.send(request).await;
    let wire = server.next().await;
    assert!(wire.starts_with("GET /echo?empty= HTTP/1.1"));
    assert!(!wire.to_lowercase().contains("request-id:"));
    assert_eq!(
        fixture
            .repo
            .history_page(ListCollectionHistoryRequest {
                collection_id: fixture.root.id.clone(),
                offset: 0,
                limit: 25
            })
            .await
            .unwrap()
            .total,
        0
    );
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn history_records_success_failure_and_cancel_but_not_validation_failures() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let request = fixture
        .request(&format!("{}/echo?token=fixture-private", server.url))
        .await;
    let id = request.execution_id.clone();
    fixture.send(request).await;
    server.next().await;
    let detail = fixture
        .repo
        .history_detail(fixture.root.id.clone(), id)
        .await
        .unwrap();
    assert!(
        !serde_json::to_string(&detail)
            .unwrap()
            .contains("fixture-private")
    );
    assert_eq!(detail.entry.state, CollectionHttpState::Completed);
    let mut invalid = fixture.request(&format!("{}/echo", server.url)).await;
    let mut http = CollectionHttpConfiguration::default();
    http.body.kind = crate::modules::api_collections::body::CollectionBodyKind::Json;
    http.body.text.json = "{".into();
    invalid.http = Some(http);
    let id = invalid.execution_id.clone();
    fixture.service.start(invalid).await.unwrap();
    assert_eq!(fixture.finish(&id).await.state, CollectionHttpState::Failed);
    let request = fixture.request("http://127.0.0.1:0/fail").await;
    let id = request.execution_id.clone();
    fixture.service.start(request).await.unwrap();
    assert_eq!(fixture.finish(&id).await.state, CollectionHttpState::Failed);
    let request = fixture.request(&format!("{}/stall", server.url)).await;
    let id = request.execution_id.clone();
    let node = request.node_id.clone();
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
    let page = fixture
        .repo
        .history_page(ListCollectionHistoryRequest {
            collection_id: fixture.root.id.clone(),
            offset: 0,
            limit: 25,
        })
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    assert!(
        page.items
            .iter()
            .any(|entry| entry.state == CollectionHttpState::Failed)
    );
    assert!(
        page.items
            .iter()
            .any(|entry| entry.state == CollectionHttpState::Cancelled)
    );
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn history_storage_failure_keeps_a_successful_http_result() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    sqlx::query("CREATE TRIGGER reject_history BEFORE INSERT ON api_collection_history BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&fixture.db.pool_handle().unwrap()).await.unwrap();
    let request = fixture.request(&format!("{}/echo", server.url)).await;
    let response = fixture.send(request).await;
    assert_eq!(response.execution.status, Some(200));
    assert_eq!(
        response.execution.warning.as_ref().unwrap().code,
        "collection.history_save_failed"
    );
    server.next().await;
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn cookie_flag_manual_override_and_response_redaction_are_independent() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    let url = reqwest::Url::parse(&server.url).unwrap();
    fixture
        .repo
        .store_cookies(
            &fixture.root.id,
            &url,
            vec!["session=fixture-cookie-secret; Path=/".into()],
        )
        .await
        .unwrap();
    let request = fixture.request(&format!("{}/echo", server.url)).await;
    let response = fixture.send(request).await;
    assert!(
        server
            .next()
            .await
            .contains("cookie: session=fixture-cookie-secret")
    );
    assert!(!response.body.contains("fixture-cookie-secret"));
    let mut request = fixture.request(&format!("{}/echo", server.url)).await;
    let mut http = CollectionHttpConfiguration::default();
    http.settings.use_cookies = false;
    request.http = Some(http);
    fixture.send(request).await;
    assert!(!server.next().await.contains("cookie:"));
    let mut request = fixture.request(&format!("{}/echo", server.url)).await;
    let mut cookie = row("Cookie", "");
    cookie.secret = true;
    cookie.has_secret = true;
    cookie.secret_draft = Some(
        fixture
            .repo
            .stage_secret(StageCollectionSecretRequest {
                node_id: request.node_id.clone(),
                purpose: CollectionSecretPurpose::Header {
                    row_id: cookie.id.clone(),
                },
                value: "manual=private".into(),
            })
            .await
            .unwrap(),
    );
    request.configuration.headers.push(cookie);
    fixture.send(request).await;
    let wire = server.next().await;
    assert!(wire.contains("cookie: manual=private"));
    assert!(!wire.contains("fixture-cookie-secret"));
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn ssl_setting_only_affects_its_own_execution() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert.cert.der().clone()], key.into())
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (socket, _) = listener.accept().await.unwrap();
            if let Ok(mut tls) = acceptor.accept(socket).await {
                let mut bytes = [0; 8192];
                let _ = tls.read(&mut bytes).await;
                let _ = tls
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            }
        }
    });
    for verify in [true, false, true] {
        let mut request = fixture.request(&url).await;
        let mut http = CollectionHttpConfiguration::default();
        http.settings.verify_ssl = verify;
        request.http = Some(http);
        let id = request.execution_id.clone();
        fixture.service.start(request).await.unwrap();
        let meta = fixture.finish(&id).await;
        assert_eq!(
            meta.state,
            if verify {
                CollectionHttpState::Failed
            } else {
                CollectionHttpState::Completed
            }
        );
        if verify {
            assert_eq!(meta.error.unwrap().code, "collection.tls_failed");
        }
    }
    server.await.unwrap();
    fixture.close().await;
}
