//! A single process-local handoff for the single main window. Nothing here
//! grants file access, invokes a command on restore, or writes user data.
mod metadata;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::cloud_documents::domain::MAX_ENTITIES;
use crate::modules::file_browser::{FileBrowserService, MAX_ENTRY_HANDLES};
pub use metadata::{ExplorerEntryHandoff, ViewHandoff};
use parking_lot::Mutex;
use std::sync::Arc;
use zeroize::Zeroizing;

// Budget one selection and one clipboard of UUIDs per existing file handle,
// plus one expanded UUID per existing cloud entity (36 bytes + JSON framing).
// Rich metadata or drafts that do not fit keep the current WebView instead.
const HANDOFF_BYTES: usize = (MAX_ENTRY_HANDLES * 2 + MAX_ENTITIES) * 40;

#[derive(Default)]
pub struct ViewHandoffs(Mutex<Option<Stored>>);

struct Stored {
    generation: String,
    revision: u32,
    unsaved: bool,
    token: String,
    bytes: Arc<Zeroizing<Vec<u8>>>,
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "workspace.invalid_handoff",
        "工作区状态无效，原窗口将继续保留",
    )
}

fn stale() -> AppErrorDto {
    AppErrorDto::new("workspace.stale_handoff", "工作区状态已更新，请重新读取")
}

pub(crate) fn require_main(label: &str) -> AppResult<()> {
    if label != "main" {
        return Err(AppErrorDto::new(
            "workspace.forbidden",
            "当前窗口无权接管工作区",
        ));
    }
    Ok(())
}

impl ViewHandoffs {
    pub(crate) fn has_unsaved(&self) -> bool {
        self.0.lock().as_ref().is_some_and(|entry| entry.unsaved)
    }

    pub fn store(
        &self,
        generation: String,
        revision: u32,
        value: &ViewHandoff,
        files: &FileBrowserService,
        authorized: impl FnOnce() -> bool,
    ) -> AppResult<String> {
        if let Some(location) = value
            .explorer
            .as_ref()
            .and_then(|item| item.location.as_ref())
        {
            files.check_manager_location(location)?;
        }
        self.commit(generation, revision, value, authorized)
    }

    fn commit(
        &self,
        generation: String,
        revision: u32,
        value: &ViewHandoff,
        authorized: impl FnOnce() -> bool,
    ) -> AppResult<String> {
        if !metadata::uuid(&generation) || revision == 0 || !value.valid() {
            return Err(invalid());
        }
        let bytes = Zeroizing::new(serde_json::to_vec(value).map_err(|_| invalid())?);
        if bytes.len() > HANDOFF_BYTES {
            return Err(AppErrorDto::new(
                "workspace.handoff_full",
                "当前工作区状态较大，保留原窗口",
            ));
        }
        let mut slot = self.0.lock();
        if !authorized() {
            return Err(stale());
        }
        if let Some(old) = slot.as_ref().filter(|old| old.generation == generation) {
            if old.revision == revision && old.bytes.as_slice() == bytes.as_slice() {
                return Ok(old.token.clone());
            }
            if revision <= old.revision {
                return Err(stale());
            }
        }
        let token = uuid::Uuid::new_v4().to_string();
        *slot = Some(Stored {
            generation,
            revision,
            unsaved: value
                .schedule
                .as_ref()
                .and_then(|page| page.edit.as_ref())
                .is_some_and(|edit| {
                    edit.unsaved || !edit.child.is_empty() || !edit.children.is_empty()
                })
                || value
                    .api
                    .as_ref()
                    .and_then(|page| page.collections.as_ref())
                    .is_some_and(|view| view.active)
                || value
                    .database
                    .as_ref()
                    .and_then(|page| page.file.as_ref())
                    .is_some_and(|file| !file.notified),
            token: token.clone(),
            bytes: Arc::new(bytes),
        });
        Ok(token)
    }

    pub fn read(&self, generation: &str, token: &str) -> AppResult<ViewHandoff> {
        let bytes = self
            .0
            .lock()
            .as_ref()
            .filter(|item| item.generation == generation && item.token == token)
            .map(|item| item.bytes.clone())
            .ok_or_else(stale)?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }

    pub fn release(&self, generation: &str, token: &str) -> bool {
        let mut slot = self.0.lock();
        if slot
            .as_ref()
            .is_some_and(|item| item.generation == generation && item.token == token)
        {
            *slot = None;
            return true;
        }
        false
    }
}

pub fn resolve_entries(
    files: &FileBrowserService,
    requested: &[ExplorerEntryHandoff],
) -> AppResult<Vec<crate::contracts::DirectoryEntry>> {
    if requested.len() > MAX_ENTRY_HANDLES || !requested.iter().all(ExplorerEntryHandoff::valid) {
        return Err(invalid());
    }
    requested
        .iter()
        .map(|value| {
            let entry = files.recheck_manager_entry(&value.entry_ref)?;
            if !value.matches(&entry) {
                return Err(AppErrorDto::new(
                    "file.view_changed",
                    "所选文件已变化，请重新选择",
                ));
            }
            Ok(entry)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(page: u32) -> ViewHandoff {
        serde_json::from_value(json!({
            "prompt": { "view": "home", "categoryId": "", "tagId": "", "page": page, "offset": 0.5, "preview": null },
            "environment": { "scope": "windowsUser", "pathScope": "all", "showPath": false }
        })).unwrap()
    }

    #[test]
    fn authorized_idempotent_commit_and_compare_release() {
        let generations = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        let [old, new] = generations;
        let store = ViewHandoffs::default();
        assert!(require_main("tray").is_err());
        assert!(store.commit(old.clone(), 1, &input(1), || false).is_err());
        let first = store.commit(old.clone(), 1, &input(1), || true).unwrap();
        assert_eq!(
            store.commit(old.clone(), 1, &input(1), || true).unwrap(),
            first
        );
        assert!(store.commit(old.clone(), 1, &input(2), || true).is_err());
        let latest = store.commit(old.clone(), 2, &input(2), || true).unwrap();
        assert!(store.commit(old.clone(), 1, &input(3), || true).is_err());
        assert!(store.read(&new, &latest).is_err());
        assert!(!store.release(&old, &first));
        assert_eq!(store.read(&old, &latest).unwrap().prompt.unwrap().page, 2);
        let next = store.commit(new.clone(), 1, &input(3), || true).unwrap();
        assert!(!store.release(&old, &latest));
        assert!(store.read(&old, &latest).is_err());
        assert!(store.release(&new, &next));
        assert!(!store.release(&new, &next));
        assert!(store.read(&new, &next).is_err());
    }

    #[test]
    fn only_live_uncommitted_editor_data_requires_reopening_before_exit() {
        let generation = uuid::Uuid::new_v4().to_string();
        let store = ViewHandoffs::default();
        assert!(!store.has_unsaved());
        let editor = |unsaved: bool, child: &str| -> ViewHandoff {
            serde_json::from_value(json!({
                "schedule": { "source": "personal", "view": "周", "anchor": "2026-12-26",
                    "filter": "", "fold": {}, "status": 0, "sidebar": true, "rail": false,
                    "query": "view only", "edit": {
                        "sourceId": "event", "occurrence": "once", "baseVersion": "b".repeat(64),
                        "title": "test", "body": "test", "child": child, "children": [], "unsaved": unsaved
                    } }
            })).unwrap()
        };
        let clean = store
            .commit(generation.clone(), 1, &editor(false, ""), || true)
            .unwrap();
        assert!(!store.has_unsaved());
        let dirty = store
            .commit(generation.clone(), 2, &editor(true, ""), || true)
            .unwrap();
        assert!(!store.release(&generation, &clean));
        assert!(store.has_unsaved());
        let child = store
            .commit(generation.clone(), 3, &editor(false, "uncommitted"), || {
                true
            })
            .unwrap();
        assert!(store.has_unsaved());
        assert!(!store.release(&generation, &dirty));
        assert!(store.release(&generation, &child));
        assert!(!store.has_unsaved());
    }

    #[test]
    fn unfinished_database_file_transfer_requires_close_consent_after_restore() {
        let generation = uuid::Uuid::new_v4().to_string();
        let task = uuid::Uuid::new_v4().to_string();
        let connection = uuid::Uuid::new_v4().to_string();
        let store = ViewHandoffs::default();
        for (revision, notified) in [(1, false), (2, true)] {
            let value: ViewHandoff = serde_json::from_value(json!({
                "database": { "connectionId": connection, "database": "main", "file": {
                    "taskId": task, "connectionId": connection, "database": "main",
                    "export": true, "structure": true, "data": true, "notified": notified
                } }
            })).unwrap();
            let token = store
                .commit(generation.clone(), revision, &value, || true)
                .unwrap();
            assert_eq!(store.has_unsaved(), !notified);
            assert!(store.release(&generation, &token));
        }
    }

    #[test]
    fn corrupt_input_or_backpressure_keeps_the_previous_receipt() {
        let store = ViewHandoffs::default();
        let generation = uuid::Uuid::new_v4().to_string();
        let token = store
            .commit(generation.clone(), 1, &input(0), || true)
            .unwrap();
        assert!(serde_json::from_value::<ViewHandoff>(json!({ "password": "x" })).is_err());
        let mut bad = input(1);
        bad.environment.as_mut().unwrap().scope = "private".into();
        assert!(store.commit(generation.clone(), 2, &bad, || true).is_err());
        let too_big: ViewHandoff = serde_json::from_value(json!({
            "schedule": { "source": "personal", "view": "周", "anchor": "2026-12-26",
                "filter": "", "fold": {}, "status": 0, "sidebar": true, "rail": false,
                "query": "x".repeat(HANDOFF_BYTES) }
        }))
        .unwrap();
        assert_eq!(
            store
                .commit(generation.clone(), 2, &too_big, || true)
                .unwrap_err()
                .code,
            "workspace.handoff_full"
        );
        assert_eq!(
            store
                .read(&generation, &token)
                .unwrap()
                .prompt
                .unwrap()
                .page,
            0
        );
    }
}
