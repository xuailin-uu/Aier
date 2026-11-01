use super::*;
use crate::modules::api_collections::protocol::CollectionHttpMethod;

fn node(name: &str) -> CollectionNode {
    CollectionNode {
        id: uuid::Uuid::new_v4().to_string(),
        collection_id: String::new(),
        parent_id: None,
        kind: CollectionNodeKind::Folder,
        name: name.into(),
        method: Some(CollectionHttpMethod::Get),
        position: 0,
        revision: 1,
        child_count: 0,
    }
}
fn row(key: &str, value: &str, enabled: bool) -> StoredKeyValue {
    StoredKeyValue {
        id: uuid::Uuid::new_v4().to_string(),
        enabled,
        key: key.into(),
        value: value.into(),
        secret: sensitive_key(key),
    }
}

#[test]
fn parameters_and_headers_inherit_independently_with_nearest_group_override() {
    let mut root = StoredConfiguration::defaults(CollectionNodeKind::Collection);
    root.parameters = vec![
        row("lang", "zh", true),
        row("same", "root", true),
        row("Lang", "upper", true),
    ];
    root.headers = vec![row("X-Team", "root", true)];
    let mut folder = StoredConfiguration::defaults(CollectionNodeKind::Folder);
    folder.parameters = vec![row("region", "cn", true), row("same", "disabled", false)];
    folder.headers = vec![row("x-team", "a", true), row("X-TEAM", "b", true)];
    let mut request = StoredConfiguration::defaults(CollectionNodeKind::Http);
    request.parameters = vec![row("lang", "en", true), row("lang", "fr", true)];
    let mut effective = ResolvedCollectionConfiguration::default();
    effective.push(&node("root"), root).unwrap();
    effective.push(&node("folder"), folder).unwrap();
    effective.push(&node("request"), request).unwrap();
    assert_eq!(
        effective
            .parameters
            .iter()
            .map(|row| (row.key.as_str(), row.value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("same", "root"),
            ("Lang", "upper"),
            ("region", "cn"),
            ("lang", "en"),
            ("lang", "fr")
        ]
    );
    assert_eq!(
        effective
            .headers
            .iter()
            .map(|row| row.value.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(effective.headers[0].source.name, "folder");
}

#[test]
fn explicit_none_stops_auth_inheritance_and_preview_never_returns_credentials() {
    let mut root = StoredConfiguration::defaults(CollectionNodeKind::Collection);
    root.authorization.kind = CollectionAuthType::Bearer;
    root.authorization.secret = Some("private-fixture".into());
    root.headers = vec![row("Authorization", "private-header", true)];
    root.script = CollectionScript {
        enabled: true,
        code: "root-code".into(),
    };
    let mut folder = StoredConfiguration::defaults(CollectionNodeKind::Folder);
    folder.authorization.kind = CollectionAuthType::None;
    folder.script = CollectionScript {
        enabled: true,
        code: "folder-code".into(),
    };
    let mut effective = ResolvedCollectionConfiguration::default();
    effective.push(&node("root"), root).unwrap();
    let before = effective.view();
    assert!(before.authorization.has_secret);
    assert!(!serde_json::to_string(&before).unwrap().contains("private-"));
    effective.push(&node("folder"), folder).unwrap();
    effective
        .push(
            &node("request"),
            StoredConfiguration::defaults(CollectionNodeKind::Http),
        )
        .unwrap();
    assert_eq!(effective.authorization.kind, CollectionAuthType::None);
    assert_eq!(
        effective.authorization_source.as_ref().unwrap().name,
        "folder"
    );
    assert_eq!(
        effective
            .scripts
            .iter()
            .map(|(source, _)| source.name.as_str())
            .collect::<Vec<_>>(),
        ["root", "folder"]
    );
}

#[test]
fn validation_rejects_injection_plaintext_sensitive_values_duplicates_and_root_inherit() {
    let mut config = CollectionConfiguration::defaults(CollectionNodeKind::Http);
    let value = row("X-Test", "valid", true).view();
    config.headers = vec![value.clone(), value];
    assert_eq!(
        validate_configuration(CollectionNodeKind::Http, &config)
            .unwrap_err()
            .code,
        "collection.duplicate_row"
    );
    config.headers.truncate(1);
    config.headers[0].value = "a\r\nInjected: true".into();
    assert_eq!(
        validate_configuration(CollectionNodeKind::Http, &config)
            .unwrap_err()
            .code,
        "collection.invalid_header"
    );
    config.headers[0].value = "fixture".into();
    config.headers[0].key = "Authorization".into();
    assert_eq!(
        validate_configuration(CollectionNodeKind::Http, &config)
            .unwrap_err()
            .code,
        "collection.secret_required"
    );
    config.headers[0].secret = true;
    assert_eq!(
        validate_configuration(CollectionNodeKind::Http, &config)
            .unwrap_err()
            .code,
        "collection.secret_required"
    );
    config.headers.clear();
    assert_eq!(
        validate_configuration(CollectionNodeKind::Collection, &config)
            .unwrap_err()
            .code,
        "collection.invalid_auth"
    );
    config.script.code = "x".repeat(MAX_SCRIPT_BYTES + 1);
    assert_eq!(
        validate_configuration(CollectionNodeKind::Http, &config)
            .unwrap_err()
            .code,
        "collection.script_limit"
    );
}

#[test]
fn merged_row_and_byte_budgets_fail_explicitly() {
    let mut effective = ResolvedCollectionConfiguration::default();
    for scope in 0..2 {
        let mut config = StoredConfiguration::defaults(CollectionNodeKind::Folder);
        config.parameters = (0..256)
            .map(|index| row(&format!("scope{scope}-{index}"), "v", true))
            .collect();
        effective.push(&node("folder"), config).unwrap();
    }
    let mut extra = StoredConfiguration::defaults(CollectionNodeKind::Folder);
    extra.parameters = vec![row("extra", "v", true)];
    assert_eq!(
        effective.push(&node("extra"), extra).unwrap_err().code,
        "collection.effective_row_limit"
    );
    let mut huge = StoredConfiguration::defaults(CollectionNodeKind::Folder);
    huge.parameters = (0..256)
        .map(|index| row(&format!("key{index}"), &"v".repeat(8192), true))
        .collect();
    assert_eq!(
        ResolvedCollectionConfiguration::default()
            .push(&node("large"), huge)
            .unwrap_err()
            .code,
        "collection.effective_payload_limit"
    );
}
