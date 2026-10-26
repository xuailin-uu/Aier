use super::{
    cloud_document_files::{atomic_json, ensure_safe_path},
    protection::DataProtector,
};
use crate::error::AppResult;
use crate::modules::cloud_documents::{domain::*, sync_domain::*};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    schema_version: u32,
    settings: CloudSyncSettings,
    credential_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncCache {
    version: u32,
    namespace: String,
    verified: HashSet<String>,
}
pub(crate) fn load_cache(root: &Path, namespace: &str) -> AppResult<HashSet<String>> {
    let path = root.join("cloud-sync-cache.json");
    ensure_safe_path(&path)?;
    if !path.exists() {
        return Ok(HashSet::new());
    }
    let value = read(&path, 64 * 1024)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<SyncCache>(&bytes).ok());
    Ok(value
        .filter(|cache| {
            cache.version == 1
                && cache.namespace == namespace
                && cache.verified.len() <= 200
                && cache
                    .verified
                    .iter()
                    .all(|name| RemoteRevision::parse(name).is_ok())
        })
        .map(|cache| cache.verified)
        .unwrap_or_default())
}
pub(crate) fn save_cache(
    root: &Path,
    namespace: String,
    verified: HashSet<String>,
) -> AppResult<()> {
    if verified.len() > 200 {
        return Err(cloud_error("sync_budget", "同步缓存超过预算"));
    }
    atomic_json(
        &root.join("cloud-sync-cache.json"),
        &SyncCache {
            version: 1,
            namespace,
            verified,
        },
    )
}
fn read(path: &Path, limit: usize) -> AppResult<Vec<u8>> {
    ensure_safe_path(path)?;
    if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(cloud_error("sync_config_io", "同步配置或凭据不是普通文件"));
    }
    let file =
        std::fs::File::open(path).map_err(|_| cloud_error("sync_config_io", "无法读取同步配置"))?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err(cloud_error("sync_config_io", "同步配置大小或文件类型无效"));
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| cloud_error("sync_config_io", "无法读取同步配置"))?;
    if data.len() > limit {
        return Err(cloud_error("sync_config_io", "同步配置超过限制"));
    }
    Ok(data)
}
fn stored(root: &Path) -> AppResult<Option<Stored>> {
    let path = root.join("cloud-sync.json");
    ensure_safe_path(&path)?;
    if !path.exists() {
        return Ok(None);
    }
    let value: Stored = serde_json::from_slice(&read(&path, 16384)?)
        .map_err(|_| cloud_error("invalid_sync_config", "同步配置损坏，请重新保存"))?;
    if value.schema_version != 1 {
        return Err(cloud_error("invalid_sync_config", "同步配置版本不受支持"));
    }
    validate_id(&value.credential_id)?;
    SaveCloudSyncSettingsRequest {
        server_url: value.settings.server_url.clone(),
        account: value.settings.account.clone(),
        remote_folder: value.settings.remote_folder.clone(),
        password: None,
        auto_sync_enabled: value.settings.auto_sync_enabled,
        auto_sync_interval_minutes: value.settings.auto_sync_interval_minutes,
    }
    .validate()?;
    Ok(Some(value))
}
pub(crate) fn settings(root: &Path) -> AppResult<CloudSyncSettings> {
    Ok(stored(root)?
        .map(|mut value| {
            let path = root.join(format!("cloud-sync-{}.secret", value.credential_id));
            value.settings.has_password = ensure_safe_path(&path).is_ok() && path.is_file();
            value.settings
        })
        .unwrap_or_default())
}
pub(crate) fn credentials(
    root: &Path,
    request: Option<SaveCloudSyncSettingsRequest>,
    protector: &dyn DataProtector,
) -> AppResult<(CloudSyncSettings, Zeroizing<String>)> {
    let old = stored(root)?;
    let (settings, password) = if let Some(mut request) = request {
        let settings = request.validate()?;
        if let Some(password) = request.password.take().filter(|value| !value.is_empty()) {
            return Ok((settings, Zeroizing::new(password)));
        }
        (settings, old)
    } else {
        let old = old.ok_or_else(|| {
            cloud_error("sync_not_configured", "请先在设置 → 同步中保存坚果云配置")
        })?;
        (old.settings.clone(), Some(old))
    };
    let old = password
        .filter(|value| value.settings.account == settings.account)
        .ok_or_else(|| cloud_error("sync_password_required", "请填写坚果云应用密码"))?;
    let encrypted = read(
        &root.join(format!("cloud-sync-{}.secret", old.credential_id)),
        8192,
    )?;
    let bytes = Zeroizing::new(protector.unprotect(&encrypted)?);
    let password = String::from_utf8(bytes.to_vec())
        .map_err(|_| cloud_error("sync_password_invalid", "保存的应用密码无效，请重新填写"))?;
    Ok((settings, Zeroizing::new(password)))
}
pub(crate) fn save(
    root: &Path,
    request: SaveCloudSyncSettingsRequest,
    protector: &dyn DataProtector,
) -> AppResult<CloudSyncSettings> {
    // Failed cleanup must not create an unbounded orphan-credential cache.
    let mut entries = 0;
    let mut credential_count = 0;
    for entry in
        std::fs::read_dir(root).map_err(|_| cloud_error("sync_config_io", "无法检查凭据目录"))?
    {
        entries += 1;
        let entry = entry.map_err(|_| cloud_error("sync_config_io", "无法检查凭据目录"))?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("cloud-sync-")
            && entry.file_name().to_string_lossy().ends_with(".secret")
        {
            credential_count += 1;
        }
        if entries > 4096 || credential_count >= 16 {
            return Err(cloud_error(
                "sync_config_io",
                "凭据清理未完成或配置目录超过预算，已保留现有配置",
            ));
        }
    }
    let (mut settings, password) = credentials(root, Some(request), protector)?;
    let protected = protector.protect(password.as_bytes())?;
    let old = stored(root)?;
    let id = uuid::Uuid::new_v4().to_string();
    let path = root.join(format!("cloud-sync-{id}.secret"));
    ensure_safe_path(&path)?;
    let mut temporary = tempfile::NamedTempFile::new_in(root)
        .map_err(|_| cloud_error("sync_config_io", "无法保存加密凭据"))?;
    temporary
        .write_all(&protected)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|_| cloud_error("sync_config_io", "无法写入加密凭据"))?;
    temporary
        .persist(&path)
        .map_err(|_| cloud_error("sync_config_io", "无法保存加密凭据"))?;
    settings.has_password = true;
    if let Err(error) = atomic_json(
        &root.join("cloud-sync.json"),
        &Stored {
            schema_version: 1,
            settings: settings.clone(),
            credential_id: id,
        },
    ) {
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    if let Some(old) = old {
        let path = root.join(format!("cloud-sync-{}.secret", old.credential_id));
        if ensure_safe_path(&path).is_ok() {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(settings)
}
