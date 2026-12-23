use std::{fs, io::Read, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::Url;
use uuid::Uuid;

use crate::infrastructure::cloud_document_files::{atomic_json, ensure_safe_path};

const FILE: &str = "update-receipt.v1.json";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    schema_version: u8,
    operation_id: Uuid,
    release_page: String,
    target_version: String,
    downloaded_at: DateTime<Utc>,
    target_ready_at: Option<DateTime<Utc>>,
}

#[cfg(any(windows, test))]
pub(super) fn record_download(profile: &Path, page: &Url, version: &str, id: Uuid) -> bool {
    let receipt = Receipt {
        schema_version: 1,
        operation_id: id,
        release_page: page.to_string(),
        target_version: version.to_owned(),
        downloaded_at: Utc::now(),
        target_ready_at: None,
    };
    atomic_json(&profile.join(FILE), &receipt).is_ok()
}

pub(super) fn confirm_target_ready(profile: &Path, page: &Url, version: &str) -> Option<Uuid> {
    let path = profile.join(FILE);
    ensure_safe_path(&path).ok()?;
    let metadata = fs::symlink_metadata(&path).ok()?;
    // Only locally generated metadata belongs here. No release notes or binary content.
    const MAX_RECEIPT_BYTES: u64 = 4 * 1024;
    if !metadata.is_file() || metadata.len() > MAX_RECEIPT_BYTES {
        return None;
    }
    let file = fs::File::open(&path).ok()?.take(MAX_RECEIPT_BYTES + 1);
    let mut receipt: Receipt = serde_json::from_reader(file).ok()?;
    if receipt.schema_version != 1
        || receipt.target_ready_at.is_some()
        || receipt.release_page != page.as_str()
        || receipt.target_version != version
    {
        return None;
    }
    receipt.target_ready_at = Some(Utc::now());
    if atomic_json(&path, &receipt).is_err() {
        tracing::warn!(target: "app::update", operation_id = %receipt.operation_id, "could not save target readiness receipt");
        return None;
    }
    Some(receipt.operation_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_only_records_the_matching_channel_and_target_once() {
        let profile = tempfile::tempdir().unwrap();
        let page = Url::parse("https://github.com/example/Aier/releases/latest").unwrap();
        let other = Url::parse("https://github.com/example/other/releases/latest").unwrap();
        let id = Uuid::new_v4();
        assert!(record_download(profile.path(), &page, "0.2.0", id));
        assert!(confirm_target_ready(profile.path(), &other, "0.2.0").is_none());
        assert!(confirm_target_ready(profile.path(), &page, "0.1.0").is_none());
        assert_eq!(
            confirm_target_ready(profile.path(), &page, "0.2.0"),
            Some(id)
        );
        assert!(confirm_target_ready(profile.path(), &page, "0.2.0").is_none());
    }
}
