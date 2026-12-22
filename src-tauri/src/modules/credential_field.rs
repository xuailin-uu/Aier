//! One editor field per request. Never return a credential bundle or accept a storage key.
use serde::{Deserialize, Serialize};
use specta::Type;
use zeroize::Zeroizing;

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    modules::{
        api_collections::configuration::{CollectionAuthType, CollectionSecretPurpose},
        translation::domain::{TranslationCredentialField, TranslationProviderKind},
        vector_databases::domain::VectorDatabaseEngine,
        web_search::domain::WebSearchProviderKind,
    },
};

#[derive(Deserialize, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CredentialField {
    Provider {
        provider_id: String,
        #[serde(default)]
        api_key_id: Option<String>,
    },
    Vector {
        engine: VectorDatabaseEngine,
    },
    Search {
        provider: WebSearchProviderKind,
    },
    Firecrawl,
    Mineru,
    Translation {
        provider: TranslationProviderKind,
        field: TranslationCredentialField,
    },
    Mcp {
        plugin_id: String,
        field_id: String,
    },
    CloudPassword,
    TerminalPassword {
        asset_id: String,
    },
    DatabasePassword {
        id: String,
    },
    CollectionRow {
        node_id: String,
        purpose: CollectionSecretPurpose,
        draft: Option<String>,
    },
    DatabaseSsh {
        id: String,
        passphrase: bool,
    },
    CollectionAuth {
        node_id: String,
        kind: CollectionAuthType,
        draft: Option<String>,
    },
}

fn authorize(owner: &str) -> AppResult<()> {
    if owner != "main" {
        return Err(AppErrorDto::new(
            "credential.owner_mismatch",
            "仅主窗口可查看凭据",
        ));
    }
    Ok(())
}

pub(crate) fn mask_key(value: &str) -> String {
    let len = value.chars().count();
    if len <= 10 {
        return "••••••".into();
    }
    let first: String = value.chars().take(6).collect();
    let last: String = value.chars().skip(len - 4).collect();
    format!("{first}••••••{last}")
}

impl CredentialField {
    fn allows_preview(&self) -> bool {
        matches!(
            self,
            Self::Provider { .. }
                | Self::Search { .. }
                | Self::Mineru
                | Self::Firecrawl
                | Self::Translation { .. }
                | Self::CollectionRow { .. }
                | Self::Vector {
                    engine: VectorDatabaseEngine::Qdrant | VectorDatabaseEngine::Weaviate
                }
                | Self::CollectionAuth {
                    kind: CollectionAuthType::ApiKey | CollectionAuthType::Bearer,
                    ..
                }
        )
    }

    pub async fn read(self, state: &AppState, owner: &str, preview: bool) -> AppResult<String> {
        authorize(owner)?;
        if preview && !self.allows_preview() {
            return Ok("••••••".into());
        }
        let value = match self {
            Self::Provider {
                provider_id,
                api_key_id,
            } => state
                .ai
                .reveal_provider_api_key_for(&provider_id, api_key_id.as_deref())
                .await?
                .api_key
                .clone(),
            Self::Vector { engine } => state.vector_databases.reveal_secret(engine).await?.secret,
            Self::Search { provider } => state.web_search.editor_key(Some(provider)).await?,
            Self::Firecrawl => state.web_search.editor_key(None).await?,
            Self::Mineru => state.parser_engines.editor_key().await?,
            Self::Translation { provider, field } => {
                state.translation.editor_credential(provider, field).await?
            }
            Self::Mcp {
                plugin_id,
                field_id,
            } => {
                state
                    .mcp_plugins
                    .editor_secret(&plugin_id, &field_id)
                    .await?
            }
            Self::CloudPassword => state.cloud_documents.editor_password().await?,
            Self::TerminalPassword { asset_id } => {
                let repository = state.terminal_assets.clone();
                let permit = state
                    .blocking_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| {
                        AppErrorDto::new("terminal.assets_busy", "后台操作繁忙，请稍后重试")
                            .retryable()
                    })?;
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    repository.editor_password(&asset_id)
                })
                .await
                .map_err(|_| AppErrorDto::new("terminal.assets_worker", "读取资产失败"))??
            }
            Self::DatabasePassword { id } => {
                state.managed_databases.reveal_password(owner, &id).await?
            }
            Self::CollectionRow {
                node_id,
                purpose,
                draft,
            } => {
                let (value, is_key) = state
                    .api_collections
                    .editor_row(&node_id, purpose, draft)
                    .await?;
                if preview && !is_key {
                    return Ok("••••••".into());
                }
                value
            }
            Self::DatabaseSsh { id, passphrase } => {
                state
                    .managed_databases
                    .editor_ssh_password(&id, passphrase)
                    .await?
            }
            Self::CollectionAuth {
                node_id,
                kind,
                draft,
            } => {
                state
                    .api_collections
                    .editor_authorization(&node_id, kind, draft)
                    .await?
            }
        };
        if preview {
            Ok(mask_key(&Zeroizing::new(value)))
        } else {
            Ok(value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_keeps_short_keys_and_passwords_fully_hidden() {
        assert_eq!(mask_key("abcdef0123456789"), "abcdef••••••6789");
        assert_eq!(mask_key("🔑12345秘密6789"), "🔑12345••••••6789");
        assert_eq!(mask_key("0123456789"), "••••••");
        assert!(!CredentialField::CloudPassword.allows_preview());
        assert!(
            !CredentialField::Vector {
                engine: VectorDatabaseEngine::PostgreSql
            }
            .allows_preview()
        );
        assert!(
            !CredentialField::CollectionAuth {
                node_id: "id".into(),
                kind: CollectionAuthType::Basic,
                draft: None
            }
            .allows_preview()
        );
    }

    #[test]
    fn main_window_has_general_settings_and_editor_permissions() {
        let acl: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/acl-manifests.json"
        )))
        .unwrap();
        let app = &acl["__app-acl__"];
        let granted = app["default_permission"]["permissions"].as_array().unwrap();
        for command in [
            "get_ai_general_settings",
            "update_ai_general_settings",
            "read_credential_field",
        ] {
            let permission = format!("allow-{}", command.replace('_', "-"));
            assert!(
                granted.iter().any(|entry| entry == &permission),
                "missing {permission}"
            );
            assert_eq!(
                app["permissions"][&permission]["commands"]["allow"],
                serde_json::json!([command])
            );
        }
    }

    #[test]
    fn only_main_window_and_declared_fields_are_allowed() {
        assert!(authorize("main").is_ok());
        assert!(authorize("preview").is_err());
        assert!(
            serde_json::from_str::<CredentialField>(r#"{"type":"search","provider":"unknown"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<CredentialField>(
                r#"{"type":"provider","providerId":"id","path":"file"}"#
            )
            .is_err()
        );
    }
}
