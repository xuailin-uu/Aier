use super::domain::*;
use crate::error::AppResult;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudSyncSettings {
    pub server_url: String,
    pub account: String,
    pub remote_folder: String,
    pub has_password: bool,
    #[serde(default)]
    pub auto_sync_enabled: bool,
    #[serde(default = "default_auto_sync_interval_minutes")]
    pub auto_sync_interval_minutes: u32,
}
pub const AUTO_SYNC_INTERVAL_MINUTES: [u32; 6] = [5, 15, 30, 60, 120, 240];
fn default_auto_sync_interval_minutes() -> u32 {
    30
}
impl Default for CloudSyncSettings {
    fn default() -> Self {
        Self {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            account: String::new(),
            remote_folder: "DeveloperToolbox".into(),
            has_password: false,
            auto_sync_enabled: false,
            auto_sync_interval_minutes: default_auto_sync_interval_minutes(),
        }
    }
}

// Deliberately no Debug: the request temporarily contains a user-entered secret.
#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveCloudSyncSettingsRequest {
    pub server_url: String,
    pub account: String,
    pub remote_folder: String,
    pub password: Option<String>,
    #[serde(default)]
    pub auto_sync_enabled: bool,
    #[serde(default = "default_auto_sync_interval_minutes")]
    pub auto_sync_interval_minutes: u32,
}
impl Drop for SaveCloudSyncSettingsRequest {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        if let Some(password) = &mut self.password {
            password.zeroize();
        }
    }
}
impl SaveCloudSyncSettingsRequest {
    pub fn validate(&self) -> AppResult<CloudSyncSettings> {
        if self.server_url.len() > 2048 {
            return Err(cloud_error("invalid_sync_config", "服务器地址过长"));
        }
        let url = reqwest::Url::parse(&self.server_url)
            .map_err(|_| cloud_error("invalid_sync_config", "坚果云服务器地址无效"))?;
        if url.scheme() != "https"
            || url.host_str() != Some("dav.jianguoyun.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port_or_known_default() != Some(443)
            || !matches!(url.path(), "/dav/" | "/dav")
        {
            return Err(cloud_error(
                "invalid_sync_config",
                "请使用坚果云官方 HTTPS WebDAV 地址",
            ));
        }
        if self.account.trim().is_empty()
            || self.account.len() > 254
            || self.account.chars().any(char::is_control)
        {
            return Err(cloud_error("invalid_sync_config", "请填写有效的坚果云账号"));
        }
        if self.remote_folder.is_empty() || self.remote_folder.chars().count() > 48 {
            return Err(cloud_error(
                "invalid_sync_config",
                "同步目录名称需为 1 至 48 个字符",
            ));
        }
        validate_name(&self.remote_folder)?;
        if !AUTO_SYNC_INTERVAL_MINUTES.contains(&self.auto_sync_interval_minutes) {
            return Err(cloud_error(
                "invalid_sync_config",
                "请选择有效的后台同步间隔",
            ));
        }
        if self
            .password
            .as_ref()
            .is_some_and(|value| value.len() > 1024 || value.chars().any(char::is_control))
        {
            return Err(cloud_error("invalid_sync_config", "应用密码格式无效"));
        }
        Ok(CloudSyncSettings {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            account: self.account.trim().into(),
            remote_folder: self.remote_folder.clone(),
            has_password: false,
            auto_sync_enabled: self.auto_sync_enabled,
            auto_sync_interval_minutes: self.auto_sync_interval_minutes,
        })
    }
}

#[derive(Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudSyncReport {
    pub uploaded: u32,
    pub downloaded: u32,
    pub conflicts: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncEnvelope {
    pub schema_version: u32,
    pub document: CloudDocument,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RemoteRevision {
    pub name: String,
    pub folder: bool,
    pub id: String,
    pub revision: String,
    pub base: Option<String>,
    pub parent: Option<String>,
}
impl RemoteRevision {
    pub fn from_meta(meta: &CloudDocumentMeta) -> Self {
        let name = format!(
            "{}_{}_{}_{}_{}.dtb.json",
            if meta.kind == CloudDocumentKind::Folder {
                "f"
            } else {
                "d"
            },
            meta.id,
            meta.revision,
            meta.base_revision.as_deref().unwrap_or("root"),
            meta.parent_id.as_deref().unwrap_or("root")
        );
        Self {
            name,
            folder: meta.kind == CloudDocumentKind::Folder,
            id: meta.id.clone(),
            revision: meta.revision.clone(),
            base: meta.base_revision.clone(),
            parent: meta.parent_id.clone(),
        }
    }
    pub fn parse(name: &str) -> AppResult<Self> {
        let invalid = || cloud_error("invalid_sync_data", "远端同步修订文件名无效");
        let parts = name
            .strip_suffix(".dtb.json")
            .ok_or_else(invalid)?
            .split('_')
            .collect::<Vec<_>>();
        if parts.len() != 5 || !matches!(parts[0], "f" | "d") {
            return Err(invalid());
        }
        validate_id(parts[1])?;
        validate_id(parts[2])?;
        let optional = |value: &str| -> AppResult<Option<String>> {
            if value == "root" {
                Ok(None)
            } else {
                validate_id(value)?;
                Ok(Some(value.into()))
            }
        };
        Ok(Self {
            name: name.into(),
            folder: parts[0] == "f",
            id: parts[1].into(),
            revision: parts[2].into(),
            base: optional(parts[3])?,
            parent: optional(parts[4])?,
        })
    }
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudSyncProgress {
    pub percent: u32,
    pub phase: String,
}
