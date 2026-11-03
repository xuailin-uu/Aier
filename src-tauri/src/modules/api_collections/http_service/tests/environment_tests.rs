use super::*;
use crate::modules::api_collections::environment::*;
#[tokio::test]
async fn environment_request_substitutes_url_headers_query_and_redacts_echo() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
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
                value: "environment private/fixture".into(),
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
                variables: vec![
                    row("base", &server.url),
                    row("header", "X-Environment"),
                    row("scope", "selected"),
                    secret,
                ],
            },
        })
        .await
        .unwrap();
    let mut request = fixture
        .request("[base]/echo/[token]?scope=[scope]&opaque=[token]")
        .await;
    request.configuration.environment_id = Some(GLOBAL_ENVIRONMENT.into());
    request
        .configuration
        .headers
        .push(row("[header]", "[token]"));
    let response = fixture.send(request).await;
    let wire = server.next().await;
    assert!(wire.contains("scope=selected"));
    assert!(
        wire.to_ascii_lowercase()
            .contains("x-environment: environment private/fixture")
    );
    assert!(response.redacted);
    assert!(!response.body.contains("environment private/fixture"));
    assert!(!response.body.contains("environment%20private/fixture"));
    assert!(!response.body.contains("environment+private%2Ffixture"));
    fixture.close().await;
    server.close().await;
}
#[tokio::test]
async fn environment_expansion_cannot_inject_headers_or_unsafe_url_schemes() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = Server::new().await;
    fixture
        .repo
        .mutate_environment(MutateCollectionEnvironmentRequest {
            expected_revision: 0,
            action: CollectionEnvironmentAction::Save {
                id: GLOBAL_ENVIRONMENT.into(),
                variables: vec![
                    row("base", "file:///c:/private"),
                    row("inject", "value\r\nX-Injection: 1"),
                ],
            },
        })
        .await
        .unwrap();
    for url in ["[base]".to_owned(), server.url.clone()] {
        let mut request = fixture.request(&url).await;
        request.configuration.environment_id = Some(GLOBAL_ENVIRONMENT.into());
        request
            .configuration
            .headers
            .push(row("X-Test", "[inject]"));
        fixture.service.start(request.clone()).await.unwrap();
        assert_eq!(
            fixture.finish(&request.execution_id).await.state,
            CollectionHttpState::Failed
        );
    }
    assert!(server.requests.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}
