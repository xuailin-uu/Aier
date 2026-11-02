#[cfg(any(all(windows, feature = "desktop"), test))]
use super::domain::validate_id;
use super::{
    body::{CollectionBodyFile, StoredBodyFile},
    domain::error,
};
use crate::error::AppResult;

#[cfg(windows)]
pub(crate) use crate::infrastructure::platform::windows::collection_io::FileIoCancellation;
#[cfg(not(windows))]
#[derive(Clone, Default)]
pub(crate) struct FileIoCancellation {
    requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
#[cfg(not(windows))]
pub(crate) struct FileIoScope;
#[cfg(not(windows))]
impl FileIoCancellation {
    pub(crate) fn cancel(&self) {
        self.requested
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.requested.load(std::sync::atomic::Ordering::Acquire)
    }
    pub(crate) fn bind_current_thread(&self) -> AppResult<FileIoScope> {
        Ok(FileIoScope)
    }
}

#[derive(Default)]
struct DialogState {
    io: FileIoCancellation,
    #[cfg(all(windows, feature = "desktop"))]
    hwnd: std::sync::atomic::AtomicIsize,
    #[cfg(all(windows, feature = "desktop"))]
    thread: std::sync::atomic::AtomicU32,
}
#[derive(Clone, Default)]
pub(crate) struct CollectionFileDialog {
    inner: std::sync::Arc<DialogState>,
}
impl CollectionFileDialog {
    pub(crate) fn cancel(&self) {
        self.inner.io.cancel();
        #[cfg(all(windows, feature = "desktop"))]
        crate::infrastructure::platform::windows::collection_file_dialog::request_close(
            self.inner.hwnd.load(std::sync::atomic::Ordering::Acquire),
            self.inner.thread.load(std::sync::atomic::Ordering::Acquire),
        );
    }
    #[cfg(all(windows, any(test, feature = "desktop")))]
    pub(crate) fn is_cancelled(&self) -> bool {
        self.inner.io.is_cancelled()
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn bind_window(&self, hwnd: isize, thread: u32) {
        self.inner
            .thread
            .store(thread, std::sync::atomic::Ordering::Release);
        self.inner
            .hwnd
            .store(hwnd, std::sync::atomic::Ordering::Release);
        if self.is_cancelled() {
            self.cancel();
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn clear_window(&self) {
        self.inner
            .hwnd
            .store(0, std::sync::atomic::Ordering::Release);
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn io(&self) -> &FileIoCancellation {
        &self.inner.io
    }
}
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

#[cfg(any(test, all(windows, feature = "desktop")))]
const MAX_FILE_GRANTS: usize = 32;
#[cfg(any(test, all(windows, feature = "desktop")))]
const GRANT_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
struct Grant {
    owner: String,
    node: String,
    expires: Instant,
    file: StoredBodyFile,
}

/// Only the native chooser may introduce a path. WebView input can reference a
/// matching saved selection or a short-lived grant bound to this exact node.
#[derive(Default)]
pub(crate) struct CollectionFileGrants {
    slots: Mutex<HashMap<String, Grant>>,
}
impl CollectionFileGrants {
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn stage(
        &self,
        owner: &str,
        node: &str,
        file: StoredBodyFile,
    ) -> AppResult<CollectionBodyFile> {
        validate_id(owner)?;
        validate_id(node)?;
        validate_id(&file.selection.id)?;
        if file.path.as_os_str().len() > 32768
            || file.identity.len() > 256
            || u64::from(file.selection.size) > super::body::MAX_UPLOAD_BYTES
            || file.selection.name.len() > 1024
        {
            return Err(error("invalid_file", "文件选择超出范围"));
        }
        let mut slots = self.slots.lock();
        let now = Instant::now();
        slots.retain(|_, grant| {
            grant.expires > now && !(grant.node == node && grant.owner == owner)
        });
        if slots.len() >= MAX_FILE_GRANTS {
            return Err(error(
                "file_grant_limit",
                "最多保留 32 项待保存文件选择，请先保存或关闭其他标签",
            ));
        }
        let selection = file.selection.clone();
        slots.insert(
            selection.id.clone(),
            Grant {
                owner: owner.into(),
                node: node.into(),
                expires: now + GRANT_TTL,
                file,
            },
        );
        Ok(selection)
    }
    pub(crate) fn resolve(
        &self,
        node: &str,
        selection: &CollectionBodyFile,
        previous: Option<&StoredBodyFile>,
    ) -> AppResult<StoredBodyFile> {
        if let Some(previous) = previous.filter(|file| file.selection == *selection) {
            return Ok(previous.clone());
        }
        let mut slots = self.slots.lock();
        let now = Instant::now();
        slots.retain(|_, grant| grant.expires > now);
        slots
            .get(&selection.id)
            .filter(|grant| grant.node == node && grant.file.selection == *selection)
            .map(|grant| grant.file.clone())
            .ok_or_else(|| {
                error(
                    "file_selection_expired",
                    "文件选择已过期或不属于此接口，请重新选择文件",
                )
            })
    }
    pub(crate) fn consume(&self, node: &str, id: &str) {
        let mut slots = self.slots.lock();
        if slots.get(id).is_some_and(|grant| grant.node == node) {
            slots.remove(id);
        }
    }
    pub(crate) fn release_nodes(&self, nodes: &HashSet<String>) {
        self.slots
            .lock()
            .retain(|_, grant| !nodes.contains(&grant.node));
    }
    pub(crate) fn release_owner(&self, owner: &str) {
        self.slots.lock().retain(|_, grant| grant.owner != owner);
    }
    pub(crate) fn clear(&self) {
        self.slots.lock().clear();
    }
}

#[cfg(windows)]
pub(crate) fn inspect_selected(path: &std::path::Path) -> AppResult<StoredBodyFile> {
    crate::infrastructure::platform::windows::collection_files::inspect_selected(path)
}
#[cfg(windows)]
pub(crate) fn open_selected(file: &StoredBodyFile) -> AppResult<std::fs::File> {
    crate::infrastructure::platform::windows::collection_files::open_selected(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_grants_expire_are_scoped_and_release_by_owner() {
        let grants = CollectionFileGrants::default();
        let owner = uuid::Uuid::new_v4().to_string();
        let node = uuid::Uuid::new_v4().to_string();
        let file = StoredBodyFile {
            selection: CollectionBodyFile {
                id: uuid::Uuid::new_v4().to_string(),
                name: "fixture.bin".into(),
                size: 1,
            },
            path: "fixture.bin".into(),
            identity: "identity".into(),
        };
        let selection = grants.stage(&owner, &node, file.clone()).unwrap();
        assert!(grants.resolve(&node, &selection, None).is_ok());
        assert!(
            grants
                .resolve(&uuid::Uuid::new_v4().to_string(), &selection, None)
                .is_err()
        );
        grants.slots.lock().get_mut(&selection.id).unwrap().expires = Instant::now();
        assert_eq!(
            grants.resolve(&node, &selection, None).unwrap_err().code,
            "collection.file_selection_expired"
        );
        grants.stage(&owner, &node, file).unwrap();
        grants.release_owner(&owner);
        assert!(grants.slots.lock().is_empty());
    }
}

#[cfg(all(not(windows), not(test)))]
pub(crate) fn open_selected(_file: &StoredBodyFile) -> AppResult<std::fs::File> {
    Err(error(
        "file_unavailable",
        "当前平台不支持 Windows 文件请求体",
    ))
}

// Portable disk fixtures are only compiled into unit tests, not another platform implementation.
#[cfg(all(test, not(windows)))]
pub(crate) fn inspect_selected(path: &std::path::Path) -> AppResult<StoredBodyFile> {
    use std::os::unix::fs::MetadataExt;
    let path =
        std::fs::canonicalize(path).map_err(|_| error("file_not_found", "测试文件不可读取"))?;
    let metadata =
        std::fs::metadata(&path).map_err(|_| error("file_not_found", "测试文件不可读取"))?;
    if !metadata.is_file() || metadata.len() > super::body::MAX_UPLOAD_BYTES {
        return Err(error("file_limit", "文件请求体不能超过 64 MiB"));
    }
    let identity = format!(
        "{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.len()
    );
    Ok(StoredBodyFile {
        selection: CollectionBodyFile {
            id: uuid::Uuid::new_v4().to_string(),
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("fixture.bin")
                .into(),
            size: metadata.len() as u32,
        },
        path,
        identity,
    })
}
#[cfg(all(test, not(windows)))]
pub(crate) fn open_selected(file: &StoredBodyFile) -> AppResult<std::fs::File> {
    let actual = inspect_selected(&file.path)?;
    if actual.identity != file.identity {
        return Err(error(
            "file_changed",
            "文件在选择后已发生变化，请重新选择文件",
        ));
    }
    std::fs::File::open(&file.path).map_err(|_| error("file_read_failed", "测试文件不可读取"))
}
