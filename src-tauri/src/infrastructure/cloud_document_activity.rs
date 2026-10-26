//! Local, versioned activity; bounded to the library's entity budget and atomically replaced.
use super::cloud_document_files::{atomic_json, ensure_safe_path};
use crate::{error::AppResult, modules::cloud_documents::domain::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActivityFile {
    schema_version: u32,
    entries: BTreeMap<String, CloudDocumentActivity>,
}
fn path(root: &Path, library: &str) -> AppResult<PathBuf> {
    validate_id(library)?;
    let path = root.join(format!("cloud-activity-{library}.json"));
    ensure_safe_path(&path)?;
    Ok(path)
}
pub fn load(root: &Path, library: &str) -> AppResult<BTreeMap<String, CloudDocumentActivity>> {
    let path = path(root, library)?;
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let invalid = || {
        cloud_error(
            "activity_invalid",
            "本机文档访问记录不可用，文档内容未受影响",
        )
    };
    if std::fs::metadata(&path).map_err(|_| invalid())?.len() > 4 * 1024 * 1024 {
        return Err(invalid());
    }
    let value: ActivityFile = serde_json::from_slice(&std::fs::read(path).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    if value.schema_version != 1 || value.entries.len() > MAX_ENTITIES {
        return Err(invalid());
    }
    for (id, item) in &value.entries {
        validate_id(id)?;
        if let Some(revision) = &item.synced_revision {
            validate_id(revision)?;
        }
        if let Some(date) = &item.last_accessed_at {
            chrono::DateTime::parse_from_rfc3339(date).map_err(|_| invalid())?;
        }
    }
    Ok(value.entries)
}
pub fn update(
    root: &Path,
    library: &str,
    catalog: &[CloudDocumentMeta],
    visited: Option<&str>,
    synced: bool,
) -> AppResult<()> {
    let mut entries = load(root, library)?;
    entries.retain(|id, _| catalog.iter().any(|meta| &meta.id == id));
    for meta in catalog {
        if synced || visited == Some(meta.id.as_str()) {
            let item = entries.entry(meta.id.clone()).or_default();
            if synced {
                item.synced_revision = Some(meta.revision.clone());
            }
            if visited == Some(meta.id.as_str()) {
                item.last_accessed_at = Some(chrono::Utc::now().to_rfc3339());
            }
        }
    }
    if entries.len() > MAX_ENTITIES {
        return Err(cloud_error("library_limit", "访问记录超过上限"));
    }
    atomic_json(
        &path(root, library)?,
        &ActivityFile {
            schema_version: 1,
            entries,
        },
    )
}
