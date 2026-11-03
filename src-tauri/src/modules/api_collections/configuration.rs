use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use super::domain::{CollectionNode, CollectionNodeKind, error, validate_id};
use crate::error::AppResult;

pub const MAX_CONFIG_ROWS: usize = 256;
pub const MAX_EFFECTIVE_ROWS: usize = 512;
pub const MAX_VALUE_BYTES: usize = 8192;
pub const MAX_SCRIPT_BYTES: usize = 256 * 1024;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionAuthType {
    None,
    Inherit,
    Basic,
    Bearer,
    ApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionApiKeyLocation {
    Header,
    Query,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionKeyValue {
    pub id: String,
    pub enabled: bool,
    pub key: String,
    pub value: String,
    pub secret: bool,
    pub has_secret: bool,
    pub secret_draft: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionAuthorization {
    pub kind: CollectionAuthType,
    pub username: String,
    pub key_name: String,
    pub location: CollectionApiKeyLocation,
    pub has_secret: bool,
    pub secret_draft: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionScript {
    pub enabled: bool,
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionConfiguration {
    #[serde(default)]
    pub environment_id: Option<String>,
    pub parameters: Vec<CollectionKeyValue>,
    pub headers: Vec<CollectionKeyValue>,
    pub authorization: CollectionAuthorization,
    pub script: CollectionScript,
}

impl CollectionConfiguration {
    pub fn defaults(kind: CollectionNodeKind) -> Self {
        StoredConfiguration::defaults(kind).view()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CollectionSecretPurpose {
    Authorization { kind: CollectionAuthType },
    Parameter { row_id: String },
    Header { row_id: String },
    FormData { row_id: String },
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StageCollectionSecretRequest {
    pub node_id: String,
    pub purpose: CollectionSecretPurpose,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewCollectionConfigurationRequest {
    pub node_id: String,
    pub expected_revision: u32,
    pub configuration: CollectionConfiguration,
}

// Only these private persistence models contain plaintext credentials. Public DTOs
// always return presence flags and node-bound opaque draft references instead.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredKeyValue {
    pub id: String,
    pub enabled: bool,
    pub key: String,
    pub value: String,
    pub secret: bool,
}

impl StoredKeyValue {
    pub fn view(&self) -> CollectionKeyValue {
        CollectionKeyValue {
            id: self.id.clone(),
            enabled: self.enabled,
            key: self.key.clone(),
            value: if self.secret {
                String::new()
            } else {
                self.value.clone()
            },
            secret: self.secret,
            has_secret: self.secret,
            secret_draft: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredAuthorization {
    pub kind: CollectionAuthType,
    pub username: String,
    pub key_name: String,
    pub location: CollectionApiKeyLocation,
    pub secret: Option<String>,
}

impl StoredAuthorization {
    pub fn view(&self) -> CollectionAuthorization {
        CollectionAuthorization {
            kind: self.kind,
            username: self.username.clone(),
            key_name: self.key_name.clone(),
            location: self.location,
            has_secret: self.secret.is_some(),
            secret_draft: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredConfiguration {
    #[serde(default)]
    pub environment_id: Option<String>,
    pub parameters: Vec<StoredKeyValue>,
    pub headers: Vec<StoredKeyValue>,
    pub authorization: StoredAuthorization,
    pub script: CollectionScript,
}

impl StoredConfiguration {
    pub fn defaults(kind: CollectionNodeKind) -> Self {
        Self {
            environment_id: None,
            parameters: Vec::new(),
            headers: Vec::new(),
            authorization: StoredAuthorization {
                kind: if kind == CollectionNodeKind::Collection {
                    CollectionAuthType::None
                } else {
                    CollectionAuthType::Inherit
                },
                username: String::new(),
                key_name: String::new(),
                location: CollectionApiKeyLocation::Header,
                secret: None,
            },
            script: CollectionScript::default(),
        }
    }
    pub fn view(&self) -> CollectionConfiguration {
        CollectionConfiguration {
            environment_id: self.environment_id.clone(),
            parameters: self.parameters.iter().map(StoredKeyValue::view).collect(),
            headers: self.headers.iter().map(StoredKeyValue::view).collect(),
            authorization: self.authorization.view(),
            script: self.script.clone(),
        }
    }
}

pub fn sensitive_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "authorization",
        "proxyauthorization",
        "cookie",
        "setcookie",
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "clientsecret",
        "accesstoken",
        "refreshtoken",
        "xapikey",
    ]
    .iter()
    .any(|part| normalized == *part || normalized.ends_with(part))
}

pub fn validate_configuration(
    kind: CollectionNodeKind,
    configuration: &CollectionConfiguration,
) -> AppResult<()> {
    if let Some(id) = &configuration.environment_id {
        validate_id(id)?;
    }
    if configuration.parameters.len() > MAX_CONFIG_ROWS
        || configuration.headers.len() > MAX_CONFIG_ROWS
    {
        return Err(error("row_limit", "参数和请求头每类最多 256 行"));
    }
    let mut ids = HashSet::new();
    for (headers, rows) in [
        (false, &configuration.parameters),
        (true, &configuration.headers),
    ] {
        for row in rows {
            validate_id(&row.id)?;
            if !ids.insert(&row.id) {
                return Err(error("duplicate_row", "配置行标识不能重复"));
            }
            if row.key.is_empty()
                || row.key.len() > 256
                || row.key.chars().any(char::is_control)
                || row.value.len() > MAX_VALUE_BYTES
            {
                return Err(error(
                    "invalid_row",
                    "键须为 1–256 字节且无控制字符，值最多 8192 字节",
                ));
            }
            if headers && !super::environment::has_reference(&row.key) {
                reqwest::header::HeaderName::from_bytes(row.key.as_bytes())
                    .map_err(|_| error("invalid_header", "请求头名称无效"))?;
                reqwest::header::HeaderValue::from_str(&row.value)
                    .map_err(|_| error("invalid_header", "请求头值包含非法字符"))?;
            }
            if sensitive_key(&row.key) && !row.secret {
                return Err(error(
                    "secret_required",
                    "敏感参数或请求头须通过受保护输入填写",
                ));
            }
            if row.secret && !row.value.is_empty() {
                return Err(error("secret_required", "敏感值不能作为普通配置回传"));
            }
            if let Some(id) = &row.secret_draft {
                validate_id(id)?;
                if !row.secret {
                    return Err(error("invalid_secret", "普通行不能引用敏感值草稿"));
                }
            }
        }
    }
    let auth = &configuration.authorization;
    if kind == CollectionNodeKind::Collection && auth.kind == CollectionAuthType::Inherit {
        return Err(error("invalid_auth", "集合根不支持继承授权"));
    }
    if auth.username.len() > 256
        || auth.username.contains(':')
        || auth.username.chars().any(char::is_control)
        || auth.key_name.len() > 256
        || auth.key_name.chars().any(char::is_control)
    {
        return Err(error("invalid_auth", "授权用户名或 API Key 名称无效"));
    }
    if auth.kind == CollectionAuthType::ApiKey
        && !auth.key_name.is_empty()
        && auth.location == CollectionApiKeyLocation::Header
        && !super::environment::has_reference(&auth.key_name)
    {
        reqwest::header::HeaderName::from_bytes(auth.key_name.as_bytes())
            .map_err(|_| error("invalid_auth", "API Key 请求头名称无效"))?;
    }
    if let Some(id) = &auth.secret_draft {
        validate_id(id)?;
    }
    if configuration.script.code.len() > MAX_SCRIPT_BYTES
        || configuration.script.code.contains('\0')
    {
        return Err(error(
            "script_limit",
            "Python 脚本最多 256 KiB，不能包含空字符",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionConfigSource {
    pub node_id: String,
    pub name: String,
    pub revision: u32,
}

impl From<&CollectionNode> for CollectionConfigSource {
    fn from(node: &CollectionNode) -> Self {
        Self {
            node_id: node.id.clone(),
            name: node.name.clone(),
            revision: node.revision,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectiveCollectionRow {
    pub key: String,
    pub value: String,
    pub secret: bool,
    pub source: CollectionConfigSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectiveCollectionConfiguration {
    pub parameters: Vec<EffectiveCollectionRow>,
    pub headers: Vec<EffectiveCollectionRow>,
    pub authorization: CollectionAuthorization,
    pub authorization_source: Option<CollectionConfigSource>,
    pub scripts: Vec<CollectionConfigSource>,
    pub revisions: Vec<CollectionConfigSource>,
}

#[derive(Clone)]
pub struct ResolvedCollectionRow {
    pub key: String,
    pub value: String,
    pub secret: bool,
    pub source: CollectionConfigSource,
}
#[derive(Clone)]
pub struct ResolvedCollectionConfiguration {
    pub environment_id: Option<String>,
    pub parameters: Vec<ResolvedCollectionRow>,
    pub headers: Vec<ResolvedCollectionRow>,
    pub authorization: StoredAuthorization,
    pub authorization_source: Option<CollectionConfigSource>,
    pub scripts: Vec<(CollectionConfigSource, String)>,
    pub revisions: Vec<CollectionConfigSource>,
}

impl Default for ResolvedCollectionConfiguration {
    fn default() -> Self {
        Self {
            environment_id: None,
            parameters: Vec::new(),
            headers: Vec::new(),
            authorization: StoredConfiguration::defaults(CollectionNodeKind::Collection)
                .authorization,
            authorization_source: None,
            scripts: Vec::new(),
            revisions: Vec::new(),
        }
    }
}

impl ResolvedCollectionConfiguration {
    pub fn push(
        &mut self,
        node: &CollectionNode,
        configuration: StoredConfiguration,
    ) -> AppResult<()> {
        self.environment_id = configuration.environment_id.clone();
        let source = CollectionConfigSource::from(node);
        for (headers, rows, target) in [
            (false, configuration.parameters, &mut self.parameters),
            (true, configuration.headers, &mut self.headers),
        ] {
            let normalize = |key: &str| {
                if headers {
                    key.to_ascii_lowercase()
                } else {
                    key.to_owned()
                }
            };
            let keys: HashSet<_> = rows
                .iter()
                .filter(|row| row.enabled)
                .map(|row| normalize(&row.key))
                .collect();
            target.retain(|row| !keys.contains(&normalize(&row.key)));
            target.extend(rows.into_iter().filter(|row| row.enabled).map(|row| {
                ResolvedCollectionRow {
                    key: row.key,
                    value: row.value,
                    secret: row.secret,
                    source: source.clone(),
                }
            }));
            if target.len() > MAX_EFFECTIVE_ROWS {
                return Err(error(
                    "effective_row_limit",
                    "继承后的参数或请求头超过 512 行",
                ));
            }
        }
        let bytes: usize = self
            .parameters
            .iter()
            .chain(&self.headers)
            .map(|row| row.key.len() + row.value.len())
            .sum();
        if bytes > 2 * 1024 * 1024 {
            return Err(error("effective_payload_limit", "有效键值配置超过 2 MiB"));
        }
        if configuration.authorization.kind != CollectionAuthType::Inherit {
            self.authorization = configuration.authorization;
            self.authorization_source = Some(source.clone());
        }
        if configuration.script.enabled {
            self.scripts
                .push((source.clone(), configuration.script.code));
        }
        self.revisions.push(source);
        Ok(())
    }
    pub fn view(&self) -> EffectiveCollectionConfiguration {
        let rows = |values: &[ResolvedCollectionRow]| {
            values
                .iter()
                .map(|row| EffectiveCollectionRow {
                    key: row.key.clone(),
                    value: if row.secret {
                        "••••".into()
                    } else {
                        row.value.clone()
                    },
                    secret: row.secret,
                    source: row.source.clone(),
                })
                .collect()
        };
        EffectiveCollectionConfiguration {
            parameters: rows(&self.parameters),
            headers: rows(&self.headers),
            authorization: self.authorization.view(),
            authorization_source: self.authorization_source.clone(),
            scripts: self
                .scripts
                .iter()
                .map(|(source, _)| source.clone())
                .collect(),
            revisions: self.revisions.clone(),
        }
    }
}
