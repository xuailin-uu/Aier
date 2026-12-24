use super::*;
use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
use tokio::{io::AsyncReadExt, net::TcpListener};

pub(super) async fn respond(listener: &TcpListener, path: &str, body: &str) -> String {
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut request = String::new();
    let mut buffer = [0; 4096];
    loop {
        let count = stream.read(&mut buffer).await.unwrap();
        assert!(count > 0);
        request.push_str(std::str::from_utf8(&buffer[..count]).unwrap());
        if let Some((head, data)) = request.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .strip_prefix("content-length: ")?
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or_default();
            if data.len() >= length {
                break;
            }
        }
    }
    assert!(request.starts_with(path), "{request}");
    let kind = if body.starts_with("data:") {
        "text/event-stream"
    } else {
        "application/json"
    };
    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
    request
}

#[tokio::test]
async fn openrouter_pkce_rejects_forged_callback_and_exchanges_once() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let client = Client::builder().no_proxy().build().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let browser = |link: String| async move {
        let url = reqwest::Url::parse(&link).unwrap();
        assert_eq!(url.host_str(), Some("openrouter.ai"));
        let params = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
        assert_eq!(params["code_challenge_method"], "S256");
        let callback = params["callback_url"].clone();
        tx.send((params["code_challenge"].clone(), callback.clone()))
            .unwrap();
        tokio::spawn(async move {
            let client = Client::builder().no_proxy().build().unwrap();
            for query in [
                "state=fake&code=bad".to_owned(),
                format!("state={}&code=x&code=y", params["state"]),
            ] {
                assert_eq!(
                    client
                        .get(format!("{callback}?{query}"))
                        .send()
                        .await
                        .unwrap()
                        .status(),
                    400
                );
            }
            client
                .get(callback)
                .query(&[("state", params["state"].as_str()), ("code", "example")])
                .send()
                .await
                .unwrap();
        });
        Ok(())
    };
    let cancel = CancellationToken::new();
    let (result, request) = tokio::join!(
        router_login(&client, &base, browser, &cancel),
        respond(
            &listener,
            "POST /auth/keys ",
            r#"{"key":"test-issued-key"}"#
        )
    );
    assert_eq!(*result.unwrap(), "test-issued-key");
    let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["code"], "example");
    let (challenge, callback) = rx.await.unwrap();
    assert_eq!(
        challenge,
        URL_SAFE_NO_PAD.encode(Sha256::digest(
            body["code_verifier"].as_str().unwrap().as_bytes()
        ))
    );
    assert!(client.get(callback).send().await.is_err());
}

#[tokio::test]
async fn openrouter_catalog_uses_user_endpoint_and_rejects_key_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let db = Persistence::for_test(
        &dir.path().join("oauth.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let repo = AiRepository::from_persistence(&db);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api/v1", listener.local_addr().unwrap());
    let provider = repo
        .insert_provider(
            "test",
            None,
            &base,
            AiApiFormat::ChatCompletions,
            "test-issued-key",
            Some(("openrouter", None)),
        )
        .await
        .unwrap();
    let service = AiInvocationService::new(repo).unwrap();
    let (result, request) = tokio::join!(
        service.fetch_provider_models(AiProviderIdRequest {
            provider_id: provider.id.clone()
        }),
        respond(
            &listener,
            "GET /api/v1/models/user ",
            r#"{"data":[{"id":"org/model"}]}"#
        )
    );
    assert_eq!(result.unwrap().models[0].id, "org/model");
    assert!(
        request
            .to_lowercase()
            .contains("authorization: bearer test-issued-key")
    );
    let replacement = UpdateAiProviderRequest {
        id: provider.id,
        name: provider.name,
        icon: None,
        api_format: provider.api_format,
        base_url: base,
        api_key_change: ApiKeyChange::Replace {
            value: "different".into(),
        },
    };
    assert_eq!(
        service.update_provider(replacement).await.unwrap_err().code,
        "ai.oauth_locked"
    );
}

#[test]
fn codex_selects_listed_slugs_only() {
    let data = json!({"models":[{"slug":"visible","visibility":"list"},{"slug":"hidden","visibility":"hide"}]});
    let models = catalog(data, Some(OAuthService::Codex)).unwrap().models;
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "visible");
}

#[test]
fn native_wire_contracts() {
    for service in [
        OAuthService::Codex,
        OAuthService::Claude,
        OAuthService::Antigravity,
        OAuthService::Xai,
    ] {
        let (base, format) = service.api();
        let c = AiProviderCredentials {
            provider: AiProvider {
                id: "id".into(),
                name: "test".into(),
                icon: None,
                base_url: base.into(),
                api_format: format,
                oauth_service: Some(service),
                model_prefix: None,
                has_api_key: false,
                api_keys: Vec::new(),
                model_count: 0,
                has_testable_model: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            api_key: Zeroizing::new("test-access".to_string()),
            project: Some("project".into()),
        };
        let request = auth(Client::new().get(base), &c).build().unwrap();
        assert_eq!(request.headers()["authorization"], "Bearer test-access");
        assert!(!request.headers().contains_key("x-api-key"));
        let mut config = json!({"apiKey":"test-access"});
        let mut refs = HashMap::new();
        agent_connection(&mut config, &c, &mut refs);
        assert!(!config.to_string().contains("test-access"));
        assert_eq!(
            refs.get(config["apiKey"].as_str().unwrap()).unwrap().1,
            service
        );
        let mut endpoint = base.to_owned();
        let mut body = json!({"model":"test","messages":[{"role":"user","content":"Hello"}],"temperature":0,"stream":true});
        prepare_stream(&c, &mut endpoint, &mut body).unwrap();
        if service == OAuthService::Xai {
            assert_eq!(request.headers()["x-xai-token-auth"], "xai-grok-cli");
            assert!(!request.headers().contains_key("x-grok-model-override"));
            let req = stream_auth(Client::new().post(base), &c, &body)
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(req.headers()["x-grok-model-override"], "test");
            assert!(stream_auth(Client::new().post(base), &c, &json!({"model":"a\nb"})).is_err());
        }
        if service == OAuthService::Codex {
            assert_eq!(body["store"], false);
            assert_eq!(body["stream"], true);
            let mut probe = json!({
                "model": "test",
                "input": "请仅回复：OK",
                "max_output_tokens": 16,
                "stream": true
            });
            prepare_stream(&c, &mut endpoint, &mut probe).unwrap();
            assert_eq!(
                probe["input"],
                json!([{
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "请仅回复：OK" }]
                }])
            );
            assert_eq!(probe["store"], false);
            assert_eq!(probe["stream"], true);
            assert_eq!(probe["max_output_tokens"], 16);
            let existing = probe["input"].clone();
            prepare_stream(&c, &mut endpoint, &mut probe).unwrap();
            assert_eq!(probe["input"], existing);
            let mut invalid = json!({"model": "test", "input": "hi", "store": true});
            assert_eq!(
                prepare_stream(&c, &mut endpoint, &mut invalid)
                    .unwrap_err()
                    .code,
                "ai.unsupported_parameter"
            );
        }
        if service == OAuthService::Antigravity {
            assert_eq!(body["request"]["generationConfig"]["temperature"], 0);
            assert_eq!(body["project"], "project");
            assert_eq!(body["request"]["contents"][0]["parts"][0]["text"], "Hello");
            assert!(endpoint.ends_with(":streamGenerateContent?alt=sse"));
        }
    }
}

#[tokio::test]
async fn native_grant_protected_storage_and_legacy_reauthorization() {
    let dir = tempfile::tempdir().unwrap();
    let db =
        Persistence::for_test(&dir.path().join("test.sqlite"), Arc::new(TestDataProtector)).await;
    let repo = AiRepository::from_persistence(&db);
    let host = repo.oauth_host().await.unwrap();
    assert_eq!(host, repo.oauth_host().await.unwrap());
    let p = repo
        .insert_provider(
            "legacy",
            None,
            "http://127.0.0.1:8317/v1",
            AiApiFormat::ChatCompletions,
            "test-old",
            Some(("codex", Some("dt-test/"))),
        )
        .await
        .unwrap();
    assert!(repo.provider_credentials(&p.id).await.is_err());
    let model = repo
        .create_model(AiModelInput {
            provider_id: &p.id,
            api_key_id: None,
            model_id: "dt-test/example",
            display_name: "Example",
            icon: None,
            category: AiModelCategory::Text,
            is_default: true,
            config: &AiModelConfig::default(),
        })
        .await
        .unwrap();
    let (base, format) = OAuthService::Codex.api();
    let secret = json!({"service":"codex","version":1,"client_id":"example","access":"test-new","refresh":"test-rotation","expires":chrono::Utc::now().timestamp()+3600});
    let saved = repo
        .save_authorization(&p, &p.name, None, base, format, &secret.to_string())
        .await
        .unwrap();
    assert_eq!(repo.get_model(&model.id).await.unwrap().model_id, "example");
    assert_eq!(saved.api_format, AiApiFormat::Responses);
    let reopened = AiRepository::from_persistence(&db);
    assert_eq!(
        *reopened.provider_credentials(&p.id).await.unwrap().api_key,
        "test-new"
    );
    assert!(
        repo.save_authorization(&p, &p.name, None, base, format, &secret.to_string())
            .await
            .is_err()
    );
}
