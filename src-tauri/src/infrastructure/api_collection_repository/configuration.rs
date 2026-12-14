use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use super::*;
use crate::modules::api_collections::configuration::*;

const MAX_SECRET_DRAFTS: usize = 256;
const SECRET_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CollectionRowKind {
    Parameter,
    Header,
    FormData,
}
impl CollectionRowKind {
    fn purpose(self, row_id: String) -> CollectionSecretPurpose {
        match self {
            Self::Parameter => CollectionSecretPurpose::Parameter { row_id },
            Self::Header => CollectionSecretPurpose::Header { row_id },
            Self::FormData => CollectionSecretPurpose::FormData { row_id },
        }
    }
}

#[cfg(test)]
mod tests;

struct SecretDraft {
    node_id: String,
    purpose: CollectionSecretPurpose,
    protected: Vec<u8>,
    created: Instant,
}
#[derive(Default)]
pub(super) struct SecretDrafts {
    entries: HashMap<String, SecretDraft>,
}
impl SecretDrafts {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

impl ApiCollectionRepository {
    pub(super) fn forget_secret_ids(&self, ids: &HashSet<String>) -> AppResult<()> {
        self.secret_drafts
            .lock()
            .map_err(|_| error("storage_failed", "敏感值暂存不可用"))?
            .entries
            .retain(|id, _| !ids.contains(id));
        Ok(())
    }
    pub(super) fn forget_secrets(&self, ids: &HashSet<String>) -> AppResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.file_grants.release_nodes(ids);
        self.secret_drafts
            .lock()
            .map_err(|_| error("storage_failed", "敏感值暂存不可用"))?
            .entries
            .retain(|_, draft| !ids.contains(&draft.node_id));
        Ok(())
    }

    pub async fn release_secrets(&self, ids: Vec<String>) -> AppResult<()> {
        let _operation = self.admit()?;
        if ids.len() > 32 {
            return Err(error("tab_limit", "一次最多释放 32 个标签的敏感值草稿"));
        }
        for id in &ids {
            validate_id(id)?;
        }
        self.forget_secrets(&ids.into_iter().collect())
    }

    pub async fn stage_secret(&self, request: StageCollectionSecretRequest) -> AppResult<String> {
        let _operation = self.admit()?;
        validate_id(&request.node_id)?;
        if request.value.len() > MAX_VALUE_BYTES || request.value.contains('\0') {
            return Err(error("secret_limit", "敏感值最多 8192 字节且不能含空字符"));
        }
        let node = match self.node(&request.node_id).await {
            Ok(node) => node,
            Err(cause) if cause.code == "collection.not_found" => {
                self.environment_node(&request.node_id).await?
            }
            Err(cause) => return Err(cause),
        };
        if matches!(request.purpose, CollectionSecretPurpose::FormData { .. })
            && node.kind != CollectionNodeKind::Http
        {
            return Err(error(
                "invalid_operation",
                "只有 HTTP 接口支持 form-data 敏感字段",
            ));
        }
        match &request.purpose {
            CollectionSecretPurpose::Authorization {
                kind: CollectionAuthType::None | CollectionAuthType::Inherit,
            } => {
                return Err(error("invalid_auth", "当前授权类型不接收敏感值"));
            }
            CollectionSecretPurpose::Parameter { row_id }
            | CollectionSecretPurpose::Header { row_id }
            | CollectionSecretPurpose::FormData { row_id } => validate_id(row_id)?,
            _ => {}
        }
        if matches!(
            request.purpose,
            CollectionSecretPurpose::Header { .. }
                | CollectionSecretPurpose::Authorization {
                    kind: CollectionAuthType::Bearer | CollectionAuthType::ApiKey
                }
        ) {
            reqwest::header::HeaderValue::from_str(&request.value)
                .map_err(|_| error("invalid_header", "敏感请求头不能包含非法字符"))?;
        }
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let protector = self.protector.clone();
        let protected = self
            .jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let value = zeroize::Zeroizing::new(request.value);
                protector.protect(value.as_bytes())
            })
            .await
            .map_err(|_| error("storage_failed", "无法保护敏感值草稿"))??;
        if protected.len() > MAX_VALUE_BYTES + 4096 {
            return Err(error("secret_limit", "受保护的敏感值超过上限"));
        }
        let mut drafts = self
            .secret_drafts
            .lock()
            .map_err(|_| error("storage_failed", "敏感值暂存不可用"))?;
        if self.closing.load(Ordering::Acquire) {
            return Err(error("closing", "集合工作区正在关闭"));
        }
        drafts.entries.retain(|_, value| {
            value.created.elapsed() < SECRET_TTL
                && !(value.node_id == request.node_id && value.purpose == request.purpose)
        });
        if drafts.entries.len() >= MAX_SECRET_DRAFTS {
            return Err(error(
                "secret_limit",
                "敏感值草稿最多 256 项，请保存或关闭部分标签",
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        drafts.entries.insert(
            id.clone(),
            SecretDraft {
                node_id: request.node_id,
                purpose: request.purpose,
                protected,
                created: Instant::now(),
            },
        );
        Ok(id)
    }

    pub(crate) async fn editor_row(
        &self,
        node: &str,
        purpose: CollectionSecretPurpose,
        draft: Option<String>,
    ) -> AppResult<(String, bool)> {
        let _operation = self.admit()?;
        validate_id(node)?;
        let row_id = match &purpose {
            CollectionSecretPurpose::Authorization { .. } => {
                return Err(error("invalid_auth", "授权凭据不属于键值行"));
            }
            CollectionSecretPurpose::Parameter { row_id }
            | CollectionSecretPurpose::Header { row_id }
            | CollectionSecretPurpose::FormData { row_id } => row_id,
        };
        validate_id(row_id)?;
        // A draft has no trusted field name until saved. Never infer password
        // preview permissions from a WebView-supplied key.
        if let Some(id) = draft {
            return self
                .secret(&id, node, purpose)
                .await
                .map(|value| (value, false));
        }
        let rows = match self.payload(node).await {
            Ok((_, payload)) => match &purpose {
                CollectionSecretPurpose::Parameter { .. } => {
                    payload.configuration.map(|c| c.parameters)
                }
                CollectionSecretPurpose::Header { .. } => payload.configuration.map(|c| c.headers),
                CollectionSecretPurpose::FormData { .. } => {
                    payload.http.map(|http| http.body.form_data)
                }
                CollectionSecretPurpose::Authorization { .. } => None,
            }
            .unwrap_or_default(),
            Err(cause)
                if cause.code == "collection.not_found"
                    && matches!(purpose, CollectionSecretPurpose::Parameter { .. }) =>
            {
                self.editor_variables(node).await?
            }
            Err(cause) => return Err(cause),
        };
        let row = rows
            .into_iter()
            .find(|row| row.id == *row_id && row.secret)
            .ok_or_else(|| error("not_found", "未保存此字段的敏感值"))?;
        let key = row.key.to_lowercase().replace(['-', '_', ' '], "");
        let is_key = ["key", "secret", "token", "authorization", "密钥"]
            .iter()
            .any(|suffix| key.ends_with(suffix))
            && !["password", "passwd", "passphrase", "pwd", "密码", "口令"]
                .iter()
                .any(|word| key.contains(word));
        Ok((row.value, is_key))
    }

    pub(crate) async fn editor_authorization(
        &self,
        node: &str,
        kind: CollectionAuthType,
        draft: Option<String>,
    ) -> AppResult<String> {
        let _operation = self.admit()?;
        if matches!(kind, CollectionAuthType::Inherit | CollectionAuthType::None) {
            return Err(error("invalid_auth", "该授权类型没有独立凭据"));
        }
        let (_, payload) = self.payload(node).await?;
        if let Some(id) = draft {
            return self
                .secret(&id, node, CollectionSecretPurpose::Authorization { kind })
                .await;
        }
        payload
            .configuration
            .map(|value| value.authorization)
            .filter(|auth| auth.kind == kind)
            .and_then(|auth| auth.secret)
            .ok_or_else(|| error("invalid_auth", "未保存该授权凭据"))
    }

    async fn secret(
        &self,
        id: &str,
        node: &str,
        purpose: CollectionSecretPurpose,
    ) -> AppResult<String> {
        validate_id(id)?;
        let protected = {
            let mut drafts = self
                .secret_drafts
                .lock()
                .map_err(|_| error("storage_failed", "敏感值暂存不可用"))?;
            drafts
                .entries
                .retain(|_, value| value.created.elapsed() < SECRET_TTL);
            let draft = drafts
                .entries
                .get(id)
                .filter(|draft| draft.node_id == node && draft.purpose == purpose)
                .ok_or_else(|| {
                    error(
                        "secret_expired",
                        "敏感值草稿已过期或不属于当前字段，请重新输入",
                    )
                })?;
            draft.protected.clone()
        };
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let plain = zeroize::Zeroizing::new(protector.unprotect(&protected)?);
                if plain.len() > MAX_VALUE_BYTES {
                    return Err(error("secret_limit", "敏感值超过上限"));
                }
                std::str::from_utf8(&plain)
                    .map(str::to_owned)
                    .map_err(|_| error("invalid_data", "敏感值内容无效"))
            })
            .await
            .map_err(|_| error("storage_failed", "无法读取敏感值草稿"))?
    }

    pub(super) async fn materialize_rows(
        &self,
        node: &str,
        rows: Vec<CollectionKeyValue>,
        previous: &[StoredKeyValue],
        kind: CollectionRowKind,
    ) -> AppResult<Vec<StoredKeyValue>> {
        let mut stored = Vec::with_capacity(rows.len());
        for row in rows {
            let value = if row.secret {
                if let Some(id) = &row.secret_draft {
                    self.secret(id, node, kind.purpose(row.id.clone())).await?
                } else {
                    previous
                        .iter()
                        .find(|old| old.id == row.id && old.secret)
                        .map(|old| old.value.clone())
                        .unwrap_or_default()
                }
            } else {
                row.value
            };
            if kind == CollectionRowKind::Header {
                reqwest::header::HeaderValue::from_str(&value)
                    .map_err(|_| error("invalid_header", "请求头值包含非法字符"))?;
            }
            stored.push(StoredKeyValue {
                id: row.id,
                enabled: row.enabled,
                key: row.key,
                value,
                secret: row.secret,
            });
        }
        Ok(stored)
    }

    pub(super) async fn materialize_configuration(
        &self,
        node: &CollectionNode,
        configuration: CollectionConfiguration,
        previous: Option<StoredConfiguration>,
    ) -> AppResult<StoredConfiguration> {
        validate_configuration(node.kind, &configuration)?;
        let previous = previous.unwrap_or_else(|| StoredConfiguration::defaults(node.kind));
        let auth = configuration.authorization;
        let secret = if matches!(
            auth.kind,
            CollectionAuthType::None | CollectionAuthType::Inherit
        ) {
            None
        } else if let Some(id) = &auth.secret_draft {
            Some(
                self.secret(
                    id,
                    &node.id,
                    CollectionSecretPurpose::Authorization { kind: auth.kind },
                )
                .await?,
            )
        } else if auth.kind == previous.authorization.kind {
            previous.authorization.secret
        } else {
            None
        };
        let parameters = self
            .materialize_rows(
                &node.id,
                configuration.parameters,
                &previous.parameters,
                CollectionRowKind::Parameter,
            )
            .await?;
        let headers = self
            .materialize_rows(
                &node.id,
                configuration.headers,
                &previous.headers,
                CollectionRowKind::Header,
            )
            .await?;
        Ok(StoredConfiguration {
            environment_id: configuration.environment_id,
            parameters,
            headers,
            authorization: StoredAuthorization {
                kind: auth.kind,
                username: auth.username,
                key_name: auth.key_name,
                location: auth.location,
                secret,
            },
            script: configuration.script,
        })
    }

    pub(crate) async fn resolve_snapshot(
        &self,
        request: PreviewCollectionConfigurationRequest,
    ) -> AppResult<ResolvedCollectionConfiguration> {
        Ok(self.resolve_snapshot_inner(request, None, None).await?.0)
    }

    pub(crate) async fn resolve_http_snapshot(
        &self,
        request: PreviewCollectionConfigurationRequest,
        http: Option<crate::modules::api_collections::body::CollectionHttpConfiguration>,
    ) -> AppResult<(
        ResolvedCollectionConfiguration,
        crate::modules::api_collections::body::StoredHttpConfiguration,
        CollectionNode,
    )> {
        let (configuration, http, node) = self
            .resolve_snapshot_inner(request, Some(CollectionNodeKind::Http), http)
            .await?;
        Ok((configuration, http.unwrap_or_default(), node))
    }

    pub(crate) async fn resolve_ws_snapshot(
        &self,
        request: PreviewCollectionConfigurationRequest,
        http: Option<crate::modules::api_collections::body::CollectionHttpConfiguration>,
    ) -> AppResult<(
        ResolvedCollectionConfiguration,
        crate::modules::api_collections::body::StoredHttpConfiguration,
        CollectionNode,
    )> {
        let (configuration, _, node) = self
            .resolve_snapshot_inner(request, Some(CollectionNodeKind::Websocket), None)
            .await?;
        let mut handshake =
            crate::modules::api_collections::body::StoredHttpConfiguration::default();
        handshake.settings.protocol =
            crate::modules::api_collections::protocol::CollectionProtocol::Http11;
        handshake.settings.save_history = false;
        handshake.settings.follow_debug = http.is_some_and(|value| value.settings.follow_debug);
        for header in &mut handshake.default_headers {
            if header.kind
                == crate::modules::api_collections::body::CollectionDefaultHeaderKind::Connection
            {
                header.enabled = false;
            }
        }
        Ok((configuration, handshake, node))
    }

    async fn resolve_snapshot_inner(
        &self,
        request: PreviewCollectionConfigurationRequest,
        required_kind: Option<CollectionNodeKind>,
        http: Option<crate::modules::api_collections::body::CollectionHttpConfiguration>,
    ) -> AppResult<(
        ResolvedCollectionConfiguration,
        Option<crate::modules::api_collections::body::StoredHttpConfiguration>,
        CollectionNode,
    )> {
        let _operation = self.admit()?;
        validate_id(&request.node_id)?;
        // Snapshot readers share the mutation barrier for a consistent ancestor
        // chain. Their admission permit bounds waiters to eight; contention
        // between readers must not reject valid concurrent HTTP/WS starts.
        // Writers still use try_lock and never acquire a waiting write queue.
        let _mutation = tokio::time::timeout(Duration::from_secs(1), self.mutations.lock())
            .await
            .map_err(|_| error("busy", "配置正在更新，请稍后重试").retryable())?;
        let path = self.path(&request.node_id).await?;
        if required_kind.is_some_and(|kind| kind != path.node.kind) {
            return Err(error(
                "invalid_operation",
                "只有 HTTP 接口可以发送 HTTP 请求",
            ));
        }
        if path.node.revision != request.expected_revision {
            return Err(error(
                "revision_conflict",
                "接口配置已经更新，请重新加载后预览或发送",
            ));
        }
        let mut effective = ResolvedCollectionConfiguration::default();
        for ancestor in path.ancestors {
            let (node, payload) = self.payload(&ancestor.id).await?;
            effective.push(
                &node,
                payload
                    .configuration
                    .unwrap_or_else(|| StoredConfiguration::defaults(node.kind)),
            )?;
        }
        let (node, payload) = self.payload(&path.node.id).await?;
        let configuration = self
            .materialize_configuration(&node, request.configuration, payload.configuration)
            .await?;
        let http = self.materialize_http(&node, http, payload.http).await?;
        effective.push(&node, configuration)?;
        Ok((effective, http, node))
    }

    pub async fn preview_configuration(
        &self,
        request: PreviewCollectionConfigurationRequest,
    ) -> AppResult<EffectiveCollectionConfiguration> {
        Ok(self.resolve_snapshot(request).await?.view())
    }
}
