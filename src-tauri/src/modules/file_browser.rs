pub(crate) mod actions;
#[cfg(any(feature = "desktop", test))]
pub(crate) mod media;
mod office;
mod paging;
#[cfg(windows)]
mod wsl_search;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::contracts::{
    ChangeFileFavoriteRequest, DirectoryEntry, DirectoryListing, DirectoryLocation, DirectoryScope,
    DirectorySize, FileConflictStrategy, FileDrive, FileItemDetails, FileLocationKind,
    FileMutationResult, FilePreview, FilePreviewKind, FileProviderKind, FormattedTerminalPath,
    SaveTextFileRequest, SaveTextFileResponse, ShellKind, TextFileContent, TextFileEncoding,
    TransferEntriesRequest,
};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::modules::terminal::TerminalService;
use crate::modules::windows_path::{is_unc_path, normalize_wsl_unc_path};

const MAX_DIRECTORY_ENTRIES: usize = 50_000;
pub(crate) const MAX_ENTRY_HANDLES: usize = 65_536;
const MAX_DIRECTORY_SIZE_ENTRIES: usize = 100_000;
const DIRECTORY_SIZE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_TEXT_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
const MAX_BINARY_PREVIEW_BYTES: u64 = 24 * 1024 * 1024;
const MAX_FILE_MANAGER_PREVIEW_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone, Copy)]
struct PreviewLimits {
    text: u64,
    text_file: Option<u64>,
    binary: u64,
    spreadsheet: u64,
}

const FILE_MANAGER_PREVIEW_LIMITS: PreviewLimits = PreviewLimits {
    text: MAX_TEXT_PREVIEW_BYTES,
    text_file: Some(MAX_FILE_MANAGER_PREVIEW_BYTES),
    binary: MAX_FILE_MANAGER_PREVIEW_BYTES,
    spreadsheet: MAX_FILE_MANAGER_PREVIEW_BYTES,
};

const SCOPED_PREVIEW_LIMITS: PreviewLimits = PreviewLimits {
    text: MAX_TEXT_FILE_BYTES,
    text_file: None,
    binary: MAX_BINARY_PREVIEW_BYTES,
    spreadsheet: 10 * 1024 * 1024,
};

#[derive(Debug, Clone)]
pub(crate) struct ComputerDrive {
    pub id: String,
    pub label: String,
    pub root: PathBuf,
}

#[derive(Clone)]
pub struct FileBrowserService {
    terminal: TerminalService,
    scope_lifecycle: Arc<Mutex<()>>,
    folder_search: Arc<Mutex<CancellationToken>>,
    scopes: Arc<RwLock<HashMap<String, DirectoryScopeState>>>,
    entries: Arc<RwLock<EntryRegistry>>,
    pages: Arc<Mutex<paging::PageCache>>,
    pub(crate) bin_page: Arc<Mutex<Option<(String, Vec<crate::contracts::RecycleBinItem>)>>>,
    recoveries: Arc<RwLock<HashMap<String, RecoveryHandle>>>,
}

#[derive(Clone)]
struct DirectoryScopeState {
    session_id: String,
    root: PathBuf,
    recovery_base: PathBuf,
    provider: FileProviderKind,
    cancellation: CancellationToken,
}

#[derive(Default)]
struct EntryRegistry {
    by_ref: HashMap<String, EntryHandle>,
    by_path: HashMap<(String, PathBuf), String>,
}

#[derive(Clone)]
struct EntryHandle {
    scope_id: String,
    path: PathBuf,
}

#[derive(Clone)]
struct RecoveryHandle {
    scope_id: String,
    record: FileRecoveryRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FileRecoveryRecord {
    pub id: String,
    pub provider: FileProviderKind,
    pub root: PathBuf,
    pub original: PathBuf,
    pub stored: PathBuf,
    pub size_bytes: Option<i64>,
    pub is_directory: bool,
    pub created_at: String,
}

impl FileBrowserService {
    pub fn new(terminal: TerminalService) -> Self {
        Self {
            terminal,
            scope_lifecycle: Arc::default(),
            folder_search: Arc::default(),
            scopes: Arc::default(),
            entries: Arc::default(),
            pages: Arc::default(),
            bin_page: Arc::default(),
            recoveries: Arc::default(),
        }
    }

    pub fn open_scope(&self, session_id: &str) -> AppResult<DirectoryScope> {
        let started = Instant::now();
        let directory = self.terminal.session_directory(session_id)?;
        let initial_started = Instant::now();
        let initial = validate_existing_directory(&directory.path)?;
        let initial_ms = elapsed_millis(initial_started);
        let provider = provider_for(&initial);
        let root_started = Instant::now();
        let reusable_root = self.reusable_scope_root(session_id, &initial, provider);
        let root_reused = reusable_root.is_some();
        let root = match reusable_root {
            Some(root) => root,
            None => browser_scope_root(&initial, provider)?,
        };
        let root_ms = elapsed_millis(root_started);
        let register_started = Instant::now();
        let result = self.open_rooted_scope(
            session_id,
            initial.clone(),
            root,
            initial,
            provider,
            directory.synchronized,
        );
        tracing::info!(
            target: "file_browser::performance",
            operation = "open_local_scope",
            provider = ?provider,
            initial_ms,
            root_ms,
            register_ms = elapsed_millis(register_started),
            total_ms = elapsed_millis(started),
            root_reused,
            success = result.is_ok(),
            "local directory scope completed"
        );
        result
    }

    pub(crate) fn list_computer_drives(&self) -> Vec<ComputerDrive> {
        available_computer_drives()
    }

    pub fn list_file_drives(&self) -> Vec<FileDrive> {
        let drives = self
            .list_computer_drives()
            .into_iter()
            .map(|drive| FileDrive {
                id: drive.id,
                label: drive.label,
                display_path: drive.root.to_string_lossy().into_owned(),
                kind: FileLocationKind::Disk,
                free_bytes: None,
                total_bytes: None,
            })
            .collect::<Vec<_>>();
        #[cfg(windows)]
        return crate::infrastructure::platform::windows::file_manager::locations(drives);
        #[cfg(not(windows))]
        drives
    }

    pub fn open_computer_scope(&self, drive_id: &str) -> AppResult<DirectoryScope> {
        // Resolve the identifier against the host again. A display path from the
        // WebView never creates a scope, including for WSL and redirected folders.
        let drive = computer_drive(drive_id)?;
        let initial = validate_existing_directory(&drive.root)?;
        let provider = provider_for(&initial);
        let root = browser_scope_root(&initial, provider)?;
        if provider == FileProviderKind::Windows
            && !self
                .list_computer_drives()
                .iter()
                .any(|disk| disk.root == root)
        {
            return Err(AppErrorDto::new(
                "file.drive_invalid",
                "仅支持本机磁盘上的文件夹",
            ));
        }
        self.open_rooted_scope(
            &format!("file-manager:{}", drive.id),
            initial.clone(),
            root,
            initial,
            provider,
            false,
        )
    }

    fn open_rooted_scope(
        &self,
        owner_id: &str,
        initial: PathBuf,
        root: PathBuf,
        recovery_base: PathBuf,
        provider: FileProviderKind,
        synchronized: bool,
    ) -> AppResult<DirectoryScope> {
        let _lifecycle = self.scope_lifecycle.lock();
        let (scope_id, root_changed) = {
            let mut scopes = self.scopes.write();
            let existing = scopes
                .iter()
                .find(|(_, scope)| scope.session_id == owner_id)
                .map(|(scope_id, scope)| (scope_id.clone(), scope.clone()));
            let scope_id = existing
                .as_ref()
                .map(|(scope_id, _)| scope_id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let root_changed = existing
                .as_ref()
                .is_some_and(|(_, scope)| scope.root != root || scope.provider != provider);
            let cancellation = existing
                .as_ref()
                .filter(|_| !root_changed)
                .map(|(_, scope)| scope.cancellation.clone())
                .unwrap_or_default();
            let recovery_base = existing
                .as_ref()
                .filter(|_| !root_changed)
                .map(|(_, scope)| scope.recovery_base.clone())
                .unwrap_or(recovery_base);
            if root_changed && let Some((_, scope)) = &existing {
                scope.cancellation.cancel();
            }
            scopes.insert(
                scope_id.clone(),
                DirectoryScopeState {
                    session_id: owner_id.to_string(),
                    root: root.clone(),
                    recovery_base,
                    provider,
                    cancellation,
                },
            );
            (scope_id, root_changed)
        };
        if root_changed {
            self.clear_scope_handles(&HashSet::from([scope_id.clone()]));
        }
        let root_ref = self.insert_entry(&scope_id, root.clone())?;
        let initial_ref = self.insert_entry(&scope_id, initial.clone())?;
        Ok(DirectoryScope {
            id: scope_id,
            root_ref,
            initial_ref,
            display_path: initial.to_string_lossy().into_owned(),
            provider_kind: provider,
            synchronized,
        })
    }

    pub fn close_session_scopes(&self, session_id: &str) {
        let _lifecycle = self.scope_lifecycle.lock();
        let scope_ids = {
            let scopes = self.scopes.read();
            scopes
                .iter()
                .filter(|(_, scope)| scope.session_id == session_id)
                .map(|(scope_id, scope)| {
                    scope.cancellation.cancel();
                    scope_id.clone()
                })
                .collect::<HashSet<_>>()
        };
        if scope_ids.is_empty() {
            return;
        }
        self.scopes
            .write()
            .retain(|scope_id, _| !scope_ids.contains(scope_id));
        self.clear_scope_handles(&scope_ids);
    }

    pub fn shutdown(&self) {
        let _lifecycle = self.scope_lifecycle.lock();
        let mut scopes = self.scopes.write();
        for scope in scopes.values() {
            scope.cancellation.cancel();
        }
        scopes.clear();
        drop(scopes);
        let mut entries = self.entries.write();
        entries.by_ref.clear();
        entries.by_path.clear();
        self.recoveries.write().clear();
    }

    fn clear_scope_handles(&self, scope_ids: &HashSet<String>) {
        self.pages.lock().clear_scopes(scope_ids);
        let mut entries = self.entries.write();
        entries
            .by_ref
            .retain(|_, handle| !scope_ids.contains(&handle.scope_id));
        entries
            .by_path
            .retain(|(scope_id, _), _| !scope_ids.contains(scope_id));
        drop(entries);
        self.recoveries
            .write()
            .retain(|_, handle| !scope_ids.contains(&handle.scope_id));
    }

    pub fn list_entries(&self, directory_ref: &str) -> AppResult<DirectoryListing> {
        let started = Instant::now();
        let setup_started = Instant::now();
        let (handle, scope) = self.resolve(directory_ref)?;
        let (directory, metadata) = validate_in_scope_with_metadata(&scope, &handle.path, true)?;
        if !metadata.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "所选项目不是目录"));
        }
        let mut reader =
            fs::read_dir(&directory).app_error("file.read_failed", "无法读取目录内容")?;
        let setup_ms = elapsed_millis(setup_started);

        let mut result = Vec::new();
        let mut enumeration_duration = Duration::ZERO;
        let mut metadata_duration = Duration::ZERO;
        loop {
            let enumeration_started = Instant::now();
            let item = reader.next();
            enumeration_duration =
                enumeration_duration.saturating_add(enumeration_started.elapsed());
            let Some(item) = item else { break };
            if result.len() >= MAX_DIRECTORY_ENTRIES {
                return Err(AppErrorDto::new(
                    "file.directory_entry_limit",
                    "目录项目过多，请进入更具体的子目录",
                ));
            }
            let item = item.app_error("file.read_failed", "无法读取目录内容")?;
            let path = item.path();
            if is_recovery_area(&scope, &path) {
                continue;
            }
            ensure_lexically_within(&scope.root, &path)?;
            let metadata_started = Instant::now();
            // DirEntry preserves no-follow symlink semantics and reuses directory
            // enumeration metadata on Windows instead of issuing another path lookup.
            let metadata = item
                .metadata()
                .app_error("file.metadata_failed", "无法读取项目属性")?;
            metadata_duration = metadata_duration.saturating_add(metadata_started.elapsed());
            result.push(self.describe_with_metadata(&handle.scope_id, path, metadata)?);
        }
        let finalize_started = Instant::now();
        result.sort_by(|left, right| {
            right
                .is_directory
                .cmp(&left.is_directory)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        let parent = navigable_parent(&scope.root, &directory)
            .as_deref()
            .map(|parent| {
                Ok(DirectoryLocation {
                    directory_ref: self.insert_entry(&handle.scope_id, parent.to_path_buf())?,
                    display_path: parent.to_string_lossy().into_owned(),
                })
            })
            .transpose()?;
        tracing::info!(
            target: "file_browser::performance",
            operation = "list_local_directory",
            provider = ?scope.provider,
            entries = result.len(),
            setup_ms,
            enumerate_ms = duration_millis(enumeration_duration),
            metadata_ms = duration_millis(metadata_duration),
            finalize_ms = elapsed_millis(finalize_started),
            total_ms = elapsed_millis(started),
            "local directory listing completed"
        );
        Ok(DirectoryListing {
            entries: result,
            parent,
        })
    }

    pub fn resolve_directory_path(
        &self,
        directory_ref: &str,
        requested_path: &str,
    ) -> AppResult<DirectoryLocation> {
        let requested_path = requested_path.trim();
        if requested_path.is_empty() || requested_path.len() > 4096 || requested_path.contains('\0')
        {
            return Err(AppErrorDto::new("file.path_invalid", "目录路径无效").with_field("path"));
        }
        let (handle, scope) = self.resolve(directory_ref)?;
        let candidate = resolve_user_directory_path(&scope, &handle.path, requested_path)?;
        let directory = validate_in_scope(&scope, &candidate, true)?;
        if !directory.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "所选路径不是目录"));
        }
        Ok(DirectoryLocation {
            directory_ref: self.insert_entry(&handle.scope_id, directory.clone())?,
            display_path: directory.to_string_lossy().into_owned(),
        })
    }

    pub fn file_item_details(&self, entry_ref: &str) -> AppResult<FileItemDetails> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let (path, metadata) = validate_in_scope_with_metadata(&scope, &handle.path, false)?;
        if !metadata.is_file() {
            return Err(AppErrorDto::new("file.not_file", "所选项目不是文件"));
        }
        #[cfg(windows)]
        return crate::infrastructure::platform::windows::file_shell::details(
            &path,
            metadata.len(),
        );
        #[cfg(not(windows))]
        {
            let _ = path;
            Ok(FileItemDetails {
                type_name: None,
                thumbnail_url: None,
            })
        }
    }

    pub fn file_favorites(
        &self,
        request: Option<ChangeFileFavoriteRequest>,
    ) -> AppResult<Vec<String>> {
        let change = match request {
            None => None,
            Some(ChangeFileFavoriteRequest::Pin { entry_ref }) => {
                let (handle, scope) = self.resolve(&entry_ref)?;
                if !scope.session_id.starts_with("file-manager:") {
                    return Err(AppErrorDto::new(
                        "file.scope_invalid",
                        "仅支持文件管理中的文件夹",
                    ));
                }
                let (path, metadata) =
                    validate_in_scope_with_metadata(&scope, &handle.path, false)?;
                if !metadata.is_dir() {
                    return Err(AppErrorDto::new("file.not_directory", "所选项目不是目录"));
                }
                Some((path, true))
            }
            Some(ChangeFileFavoriteRequest::Unpin { path }) => {
                // A requested path is only a lookup key into the live Shell collection.
                if path.is_empty()
                    || path.len() > 32768
                    || path.contains('\0')
                    || !Path::new(&path).is_absolute()
                {
                    return Err(AppErrorDto::new("file.favorite_invalid", "收藏夹位置无效"));
                }
                Some((PathBuf::from(path), false))
            }
        };
        #[cfg(windows)]
        return crate::infrastructure::platform::windows::file_shell::favorites(change);
        #[cfg(not(windows))]
        {
            let _ = change;
            Err(AppErrorDto::new(
                "file.shell_unavailable",
                "需要 Windows 文件资源管理器",
            ))
        }
    }

    pub fn calculate_directory_size(&self, entry_ref: &str) -> AppResult<DirectorySize> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let directory = validate_in_scope(&scope, &handle.path, true)?;
        if !directory.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "所选项目不是目录"));
        }
        calculate_directory_size_bounded(&scope, &directory)
    }

    pub fn read_text_file(&self, entry_ref: &str) -> AppResult<TextFileContent> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, true)?;
        let mut file = fs::File::open(&path).app_error("file.read_failed", "无法读取文本文件")?;
        let before = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取文件属性")?;
        validate_text_file_metadata(&before)?;
        let before_revision = text_file_metadata_revision(&before);
        let mut bytes = Vec::with_capacity(
            usize::try_from(before.len().min(MAX_TEXT_FILE_BYTES)).unwrap_or_default(),
        );
        (&mut file)
            .take(MAX_TEXT_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .app_error("file.read_failed", "无法读取文本文件")?;
        if bytes.len() as u64 > MAX_TEXT_FILE_BYTES {
            return Err(AppErrorDto::new(
                "file.text_too_large",
                "文本编辑器仅支持不超过 4MB 的文件",
            ));
        }
        let after = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取文件属性")?;
        if text_file_metadata_revision(&after) != before_revision {
            return Err(AppErrorDto::new(
                "file.changed_during_read",
                "文件在读取过程中已被其他程序修改，请重新打开",
            ));
        }
        let (encoding, content_bytes) = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            (TextFileEncoding::Utf8Bom, &bytes[3..])
        } else {
            (TextFileEncoding::Utf8, bytes.as_slice())
        };
        if content_bytes.contains(&0) {
            return Err(AppErrorDto::new(
                "file.binary_not_supported",
                "该文件包含二进制内容，无法使用文本编辑器打开",
            ));
        }
        let content = String::from_utf8(content_bytes.to_vec()).map_err(|_| {
            AppErrorDto::new("file.encoding_not_supported", "当前仅支持 UTF-8 文本文件")
        })?;
        Ok(TextFileContent {
            content,
            encoding,
            revision: text_file_revision(&after, &bytes),
        })
    }

    pub fn read_preview(&self, entry_ref: &str) -> AppResult<FilePreview> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, true)?;
        let metadata = fs::metadata(&path).app_error("file.metadata_failed", "无法读取文件属性")?;
        if metadata.is_dir() {
            return Ok(FilePreview {
                kind: FilePreviewKind::Directory,
                mime_type: None,
                text: None,
                data_url: None,
                truncated: false,
            });
        }

        let extension = path
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (kind, mime_type) = preview_format(&extension);
        if matches!(kind, FilePreviewKind::Audio | FilePreviewKind::Video) {
            // The player requests bounded byte ranges using the existing opaque entry handle.
            return Ok(FilePreview {
                kind,
                mime_type: mime_type.map(str::to_owned),
                text: None,
                data_url: None,
                truncated: false,
            });
        }
        let file = fs::File::open(&path).app_error("file.preview_failed", "无法打开文件预览")?;
        Self::decode_preview(file, extension, FILE_MANAGER_PREVIEW_LIMITS)
    }

    // A chat scope authorizes this handle only, never a path lookup or a writable entry reference.
    pub(crate) fn preview_scoped_file(name: &Path, file: fs::File) -> AppResult<FilePreview> {
        let extension = name
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        Self::decode_preview(file, extension, SCOPED_PREVIEW_LIMITS)
    }

    fn decode_preview(
        file: fs::File,
        extension: String,
        limits: PreviewLimits,
    ) -> AppResult<FilePreview> {
        let size = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取文件属性")?
            .len();
        Self::decode_reader(file, extension, limits, size)
    }

    pub(crate) fn preview_snapshot(name: &str, bytes: Vec<u8>) -> AppResult<FilePreview> {
        let extension = Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let size = bytes.len() as u64;
        // Unknown binary formats still have a useful byte view. Keep the rendered
        // hex within the existing text preview budget, including offsets and spaces.
        if preview_format(&extension).0 == FilePreviewKind::Unsupported {
            use std::fmt::Write as _;
            let mut text = String::new();
            let mut shown = 0;
            for chunk in bytes.chunks(16) {
                if text.len() + 10 + 3 * chunk.len() > MAX_TEXT_PREVIEW_BYTES as usize {
                    break;
                }
                if shown != 0 {
                    text.push('\n');
                }
                let _ = write!(text, "{shown:08X} ");
                for byte in chunk {
                    let _ = write!(text, " {byte:02X}");
                }
                shown += chunk.len();
            }
            return Ok(FilePreview {
                kind: FilePreviewKind::Text,
                mime_type: Some("text/x-hex".into()),
                text: Some(text),
                data_url: None,
                truncated: shown < bytes.len(),
            });
        }
        Self::decode_reader(
            std::io::Cursor::new(bytes),
            extension,
            SCOPED_PREVIEW_LIMITS,
            size,
        )
    }

    fn decode_reader(
        mut file: impl Read + Seek,
        extension: String,
        limits: PreviewLimits,
        size: u64,
    ) -> AppResult<FilePreview> {
        let (kind, mime_type) = preview_format(&extension);
        if kind == FilePreviewKind::OfficeText {
            return office::preview(file, &extension, size, limits.binary);
        }
        if kind == FilePreviewKind::Text
            && let Some(file_limit) = limits.text_file
            && size > file_limit
        {
            return Err(preview_too_large(file_limit));
        }
        let text_limit = limits.text;
        if kind == FilePreviewKind::Text
            || (kind == FilePreviewKind::Unsupported && size <= text_limit)
        {
            let mut bytes =
                Vec::with_capacity(usize::try_from(size.min(text_limit)).unwrap_or_default());
            (&mut file)
                .take(text_limit.saturating_add(1))
                .read_to_end(&mut bytes)
                .app_error("file.preview_failed", "无法读取文件预览")?;
            let truncated = bytes.len() as u64 > text_limit;
            bytes.truncate(usize::try_from(text_limit).unwrap_or(usize::MAX));
            if truncated
                && let Err(error) = std::str::from_utf8(&bytes)
                && error.error_len().is_none()
            {
                bytes.truncate(error.valid_up_to());
            }
            let content = bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(bytes.as_slice());
            if !content.contains(&0)
                && let Ok(text) = String::from_utf8(content.to_vec())
            {
                return Ok(FilePreview {
                    kind: if kind == FilePreviewKind::Unsupported {
                        FilePreviewKind::Text
                    } else {
                        kind
                    },
                    mime_type: Some(mime_type.unwrap_or("text/plain; charset=utf-8").to_string()),
                    text: Some(text),
                    data_url: None,
                    truncated,
                });
            }
            if kind == FilePreviewKind::Text {
                return Err(AppErrorDto::new(
                    "file.preview_encoding_unsupported",
                    "该文本预览不是有效的 UTF-8 编码",
                ));
            }
        }

        if kind == FilePreviewKind::Unsupported {
            return Ok(FilePreview {
                kind,
                mime_type: None,
                text: None,
                data_url: None,
                truncated: false,
            });
        }
        let limit = if kind == FilePreviewKind::Spreadsheet {
            limits.spreadsheet
        } else {
            limits.binary
        };
        if size > limit {
            return Err(preview_too_large(limit));
        }
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .app_error("file.preview_failed", "无法读取文件预览")?;
        if bytes.len() as u64 > limit {
            return Err(preview_too_large(limit));
        }
        if kind == FilePreviewKind::Spreadsheet {
            office::validate_workbook(&bytes, &extension)?;
        }
        let mime_type = mime_type.unwrap_or("application/octet-stream");
        let mut data_url = format!("data:{mime_type};base64,");
        data_url.reserve_exact(bytes.len().div_ceil(3) * 4);
        base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut data_url);
        Ok(FilePreview {
            kind,
            mime_type: Some(mime_type.to_string()),
            text: None,
            data_url: Some(data_url),
            truncated: false,
        })
    }

    pub fn save_text_file(&self, request: SaveTextFileRequest) -> AppResult<SaveTextFileResponse> {
        let (handle, scope) = self.resolve(&request.entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, true)?;
        let mut bytes = Vec::with_capacity(request.content.len().saturating_add(3));
        if request.encoding == TextFileEncoding::Utf8Bom {
            bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
        }
        if request.content.contains('\0') {
            return Err(AppErrorDto::new(
                "file.binary_not_supported",
                "文本内容不能包含二进制空字符",
            ));
        }
        bytes.extend_from_slice(request.content.as_bytes());
        if bytes.len() as u64 > MAX_TEXT_FILE_BYTES {
            return Err(AppErrorDto::new(
                "file.text_too_large",
                "文本编辑器仅支持不超过 4MB 的文件",
            ));
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .app_error("file.write_failed", "无法打开文本文件进行保存")?;
        let current = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取文件属性")?;
        validate_text_file_metadata(&current)?;
        let current_metadata_revision = text_file_metadata_revision(&current);
        let mut current_bytes = Vec::with_capacity(
            usize::try_from(current.len().min(MAX_TEXT_FILE_BYTES)).unwrap_or_default(),
        );
        (&mut file)
            .take(MAX_TEXT_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut current_bytes)
            .app_error("file.read_failed", "无法验证保存前的文件内容")?;
        if current_bytes.len() as u64 > MAX_TEXT_FILE_BYTES {
            return Err(AppErrorDto::new(
                "file.text_too_large",
                "文本编辑器仅支持不超过 4MB 的文件",
            ));
        }
        let current_after_read = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取文件属性")?;
        if text_file_metadata_revision(&current_after_read) != current_metadata_revision {
            return Err(AppErrorDto::new(
                "file.save_conflict",
                "文件在保存前已被其他程序修改，请重新打开",
            ));
        }
        if text_file_revision(&current_after_read, &current_bytes) != request.expected_revision {
            return Err(AppErrorDto::new(
                "file.save_conflict",
                "文件已被其他程序修改，请重新打开后再保存",
            ));
        }
        file.seek(SeekFrom::Start(0))
            .app_error("file.write_failed", "无法定位文本文件写入位置")?;
        file.set_len(0)
            .app_error("file.write_failed", "无法清空原文件内容")?;
        file.write_all(&bytes)
            .app_error("file.write_failed", "无法写入文本文件")?;
        file.sync_data()
            .app_error("file.write_failed", "无法完成文本文件保存")?;
        let saved = file
            .metadata()
            .app_error("file.metadata_failed", "无法读取保存后的文件属性")?;
        Ok(SaveTextFileResponse {
            revision: text_file_revision(&saved, &bytes),
            modified_at: saved.modified().ok().map(system_time_to_string),
            size_bytes: i64::try_from(saved.len()).unwrap_or(i64::MAX),
        })
    }

    pub fn create_file(&self, parent_ref: &str, name: &str) -> AppResult<DirectoryEntry> {
        let path = self.new_child_path(parent_ref, name)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .app_error("file.create_failed", "无法新建文件")?;
        let scope_id = self.resolve(parent_ref)?.0.scope_id;
        self.describe(&scope_id, path)
    }

    pub fn create_directory(&self, parent_ref: &str, name: &str) -> AppResult<DirectoryEntry> {
        let path = self.new_child_path(parent_ref, name)?;
        fs::create_dir(&path).app_error("file.create_failed", "无法新建目录")?;
        let scope_id = self.resolve(parent_ref)?.0.scope_id;
        self.describe(&scope_id, path)
    }

    pub fn rename(&self, entry_ref: &str, new_name: &str) -> AppResult<DirectoryEntry> {
        validate_name(new_name)?;
        let (handle, scope) = self.resolve(entry_ref)?;
        let source = validate_in_scope(&scope, &handle.path, false)?;
        ensure_not_scope_root(&scope, &source)?;
        let parent = source
            .parent()
            .ok_or_else(|| AppErrorDto::new("file.path_invalid", "项目没有父目录"))?;
        let target = parent.join(new_name);
        ensure_lexically_within(&scope.root, &target)?;
        if target.exists() {
            return Err(AppErrorDto::new("file.conflict", "目标名称已存在"));
        }
        fs::rename(&source, &target).app_error("file.rename_failed", "无法重命名项目")?;
        self.remove_entry(entry_ref);
        self.describe(&handle.scope_id, target)
    }

    pub fn copy(&self, request: TransferEntriesRequest) -> AppResult<FileMutationResult> {
        self.transfer(request, false, &CancellationToken::new(), &mut |_, _| {})
    }

    pub fn move_entries(&self, request: TransferEntriesRequest) -> AppResult<FileMutationResult> {
        self.transfer(request, true, &CancellationToken::new(), &mut |_, _| {})
    }

    pub fn copy_with_progress(
        &self,
        request: TransferEntriesRequest,
        cancellation: &CancellationToken,
        progress: &mut dyn FnMut(u32, u32),
    ) -> AppResult<FileMutationResult> {
        self.transfer(request, false, cancellation, progress)
    }

    pub fn move_with_progress(
        &self,
        request: TransferEntriesRequest,
        cancellation: &CancellationToken,
        progress: &mut dyn FnMut(u32, u32),
    ) -> AppResult<FileMutationResult> {
        self.transfer(request, true, cancellation, progress)
    }

    pub fn trash(&self, entry_refs: &[String]) -> AppResult<FileMutationResult> {
        let mut recovery_ids = Vec::new();
        let mut seen = HashSet::new();
        for entry_ref in entry_refs {
            let (handle, scope) = self.resolve(entry_ref)?;
            let path = validate_in_scope(&scope, &handle.path, false)?;
            ensure_not_scope_root(&scope, &path)?;
            if !seen.insert(path.clone()) {
                continue;
            }
            match scope.provider {
                FileProviderKind::Windows => {
                    trash::delete(&path).app_error("file.trash_failed", "无法将项目移入回收站")?;
                }
                FileProviderKind::Wsl => {
                    let recovery_id = uuid::Uuid::new_v4().to_string();
                    // A distribution root is often not writable by its default user.
                    let base = if scope.session_id.starts_with("file-manager:") {
                        path.parent().ok_or_else(|| {
                            AppErrorDto::new("file.path_invalid", "无法确定原目录")
                        })?
                    } else {
                        &scope.recovery_base
                    };
                    let metadata =
                        fs::symlink_metadata(&path).app_error("file.not_found", "项目不存在")?;
                    let recovery_root = base.join(".tools-desktop-recovery");
                    fs::create_dir_all(&recovery_root)
                        .app_error("file.recovery_failed", "无法创建 WSL 恢复区")?;
                    if validate_existing_directory(&recovery_root)? != recovery_root
                        || fs::symlink_metadata(&recovery_root)
                            .map_or(true, |m| is_reparse_point(&m))
                    {
                        return Err(AppErrorDto::new(
                            "file.recovery_scope_invalid",
                            "WSL 恢复区路径无效",
                        ));
                    }
                    let file_name = path.file_name().and_then(OsStr::to_str).unwrap_or("entry");
                    let stored = recovery_root.join(format!("{recovery_id}-{file_name}"));
                    move_verified(&path, &stored)?;
                    self.recoveries.write().insert(
                        recovery_id.clone(),
                        RecoveryHandle {
                            scope_id: handle.scope_id.clone(),
                            record: FileRecoveryRecord {
                                id: recovery_id.clone(),
                                provider: FileProviderKind::Wsl,
                                root: scope.root.clone(),
                                original: path,
                                size_bytes: (!metadata.is_dir()).then_some(metadata.len() as i64),
                                is_directory: metadata.is_dir(),
                                stored,
                                created_at: Utc::now().to_rfc3339(),
                            },
                        },
                    );
                    recovery_ids.push(recovery_id);
                }
                FileProviderKind::Ssh => {
                    return Err(AppErrorDto::new(
                        "file.provider_invalid",
                        "SSH 文件不能通过本地文件服务删除",
                    ));
                }
            }
            self.remove_entry(entry_ref);
        }
        Ok(FileMutationResult {
            changed_entries: Vec::new(),
            skipped: 0,
            recovery_ids,
        })
    }

    pub fn restore(&self, recovery_id: &str) -> AppResult<FileMutationResult> {
        let recovery = self
            .recoveries
            .read()
            .get(recovery_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("file.recovery_not_found", "恢复记录不存在"))?;
        let scope = self.scope(&recovery.scope_id)?;
        ensure_lexically_within(&scope.root, &recovery.record.original)?;
        if recovery.record.original.exists() {
            return Err(AppErrorDto::new("file.conflict", "原位置已有同名项目"));
        }
        move_verified(&recovery.record.stored, &recovery.record.original)?;
        self.recoveries.write().remove(recovery_id);
        let entry = self.describe(&recovery.scope_id, recovery.record.original)?;
        Ok(FileMutationResult {
            changed_entries: vec![entry],
            skipped: 0,
            recovery_ids: Vec::new(),
        })
    }

    pub(crate) fn include_session_recoveries(&self, records: &mut Vec<FileRecoveryRecord>) {
        // Keep items recoverable even when protected persistence was unavailable
        // when they were moved. Never expose the internal storage path to the UI.
        let persisted = records
            .iter()
            .map(|record| record.id.clone())
            .collect::<HashSet<_>>();
        records.extend(
            self.recoveries
                .read()
                .values()
                .filter(|handle| !persisted.contains(&handle.record.id))
                .map(|handle| handle.record.clone()),
        );
    }

    pub(crate) fn recovery_record(&self, recovery_id: &str) -> Option<FileRecoveryRecord> {
        self.recoveries
            .read()
            .get(recovery_id)
            .map(|handle| handle.record.clone())
    }

    pub(crate) fn has_recovery(&self, recovery_id: &str) -> bool {
        self.recoveries.read().contains_key(recovery_id)
    }

    pub(crate) fn restore_record(
        &self,
        recovery: FileRecoveryRecord,
    ) -> AppResult<FileMutationResult> {
        let stored = checked_recovery_path(&recovery)?;
        let parent = recovery
            .original
            .parent()
            .ok_or_else(|| AppErrorDto::new("file.path_invalid", "无法确定原目录"))?;
        if validate_existing_directory(parent)? != parent {
            return Err(AppErrorDto::new(
                "file.recovery_scope_invalid",
                "原目录已变化",
            ));
        }
        if recovery.original.try_exists().unwrap_or(true) {
            return Err(AppErrorDto::new("file.conflict", "原位置已有同名项目"));
        }
        move_verified(&stored, &recovery.original)?;
        Ok(FileMutationResult {
            changed_entries: Vec::new(),
            skipped: 0,
            recovery_ids: Vec::new(),
        })
    }

    pub(crate) fn change_wsl_recovery(
        &self,
        record: FileRecoveryRecord,
        restore: bool,
    ) -> AppResult<()> {
        let id = record.id.clone();
        if restore {
            self.restore_record(record)?;
        } else {
            remove_path(&checked_recovery_path(&record)?)?;
        }
        self.recoveries.write().remove(&id);
        Ok(())
    }

    pub fn reveal(&self, entry_ref: &str, open_directory: bool) -> AppResult<()> {
        let path = if open_directory {
            self.terminal_transfer_path(entry_ref, false, false)?
        } else {
            let (handle, scope) = self.resolve(entry_ref)?;
            validate_in_scope(&scope, &handle.path, false)?
        };
        #[cfg(windows)]
        {
            let executable = PathBuf::from(
                std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
            )
            .join("explorer.exe");
            let mut explorer = Command::new(executable);
            if open_directory {
                explorer.arg(path);
            } else {
                explorer.arg(format!("/select,{}", path.to_string_lossy()));
            }
            explorer
                .spawn()
                .app_error("file.reveal_failed", "无法在资源管理器中定位项目")?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err(AppErrorDto::new(
                "platform.windows_required",
                "此操作仅支持 Windows",
            ))
        }
    }

    pub fn format_for_terminal(
        &self,
        entry_ref: &str,
        session_id: &str,
    ) -> AppResult<FormattedTerminalPath> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, false)?;
        let value = path.to_string_lossy();
        let shell = self.terminal.session_shell_kind(session_id)?;
        let value = match shell {
            ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => {
                format!("'{}'", value.replace('\'', "''"))
            }
            ShellKind::Cmd => format!("\"{}\"", value.replace('"', "")),
            ShellKind::Bash => format!(
                "'{}'",
                path.to_string_lossy()
                    .replace('\\', "/")
                    .replace('\'', "'\\''")
            ),
            ShellKind::WslDefault => {
                let converted = to_wsl_path(&value)?;
                format!("'{}'", converted.replace('\'', "'\\''"))
            }
        };
        Ok(FormattedTerminalPath { value })
    }

    pub fn change_terminal_directory(&self, entry_ref: &str, session_id: &str) -> AppResult<()> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, true)?;
        if !path.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "所选项目不是目录"));
        }
        self.terminal.change_directory(session_id, &path)?;
        Ok(())
    }

    fn transfer(
        &self,
        request: TransferEntriesRequest,
        moving: bool,
        cancellation: &CancellationToken,
        progress: &mut dyn FnMut(u32, u32),
    ) -> AppResult<FileMutationResult> {
        let (target_handle, target_scope) = self.resolve(&request.target_directory_ref)?;
        let target_directory = validate_in_scope(&target_scope, &target_handle.path, true)?;
        if !target_directory.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "目标不是目录"));
        }

        let mut changed_entries = Vec::new();
        let mut skipped = 0_u32;
        let mut seen = HashSet::new();
        let total = u32::try_from(request.source_refs.len()).unwrap_or(u32::MAX);
        for (index, source_ref) in request.source_refs.iter().enumerate() {
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new(
                    "file.operation_cancelled",
                    "文件操作已取消",
                ));
            }
            let (source_handle, source_scope) = self.resolve(source_ref)?;
            if source_scope.provider != target_scope.provider {
                return Err(AppErrorDto::new(
                    "file.cross_provider_denied",
                    "首版不支持跨 Windows/WSL 复制或移动",
                ));
            }
            let source = validate_in_scope(&source_scope, &source_handle.path, false)?;
            ensure_not_scope_root(&source_scope, &source)?;
            if !seen.insert(source.clone()) {
                continue;
            }
            if source.is_dir() && target_directory.starts_with(&source) {
                return Err(AppErrorDto::new(
                    "file.target_inside_source",
                    "不能将目录复制或移动到自身内部",
                ));
            }
            let name = source
                .file_name()
                .ok_or_else(|| AppErrorDto::new("file.path_invalid", "源项目名称无效"))?;
            let proposed = target_directory.join(name);
            let Some(target) = resolve_conflict(&proposed, request.conflict_strategy)? else {
                skipped = skipped.saturating_add(1);
                progress(u32::try_from(index + 1).unwrap_or(u32::MAX), total);
                continue;
            };
            ensure_lexically_within(&target_scope.root, &target)?;
            ensure_not_recovery_area(&target_scope, &target)?;
            if target.exists() {
                remove_path(&target)?;
            }
            if moving {
                move_verified(&source, &target)?;
                self.remove_entry(source_ref);
            } else {
                copy_path(&source, &target)?;
                verify_copy(&source, &target)?;
            }
            changed_entries.push(self.describe(&target_handle.scope_id, target)?);
            progress(u32::try_from(index + 1).unwrap_or(u32::MAX), total);
        }

        Ok(FileMutationResult {
            changed_entries,
            skipped,
            recovery_ids: Vec::new(),
        })
    }

    fn new_child_path(&self, parent_ref: &str, name: &str) -> AppResult<PathBuf> {
        validate_name(name)?;
        let (parent, scope) = self.resolve(parent_ref)?;
        let parent = validate_in_scope(&scope, &parent.path, true)?;
        if !parent.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "父项目不是目录"));
        }
        let target = parent.join(name);
        ensure_lexically_within(&scope.root, &target)?;
        ensure_not_recovery_area(&scope, &target)?;
        if target.exists() {
            return Err(AppErrorDto::new("file.conflict", "目标名称已存在"));
        }
        Ok(target)
    }

    // View state never grants a scope. Resolve only handles already owned by the
    // file manager, never a terminal or an untrusted display path.
    pub(crate) fn check_manager_location(&self, location: &DirectoryLocation) -> AppResult<()> {
        let (handle, scope) = self.resolve(&location.directory_ref)?;
        if !scope.session_id.starts_with("file-manager:")
            || scope.cancellation.is_cancelled()
            || handle.path.to_string_lossy() != location.display_path
        {
            return Err(AppErrorDto::new("file.entry_ref_invalid", "目录引用已失效，请重新选择"));
        }
        Ok(())
    }

    pub(crate) fn terminal_transfer_path(
        &self,
        entry_ref: &str,
        upload: bool,
        is_directory: bool,
    ) -> AppResult<PathBuf> {
        let (handle, scope) = self.resolve(entry_ref)?;
        if !scope.session_id.starts_with("file-manager:") || scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "file.entry_ref_invalid",
                "本机引用已失效，请重新选择",
            ));
        }
        let (path, metadata) = validate_in_scope_with_metadata(&scope, &handle.path, !upload)?;
        let matches_type = if upload && !is_directory {
            metadata.is_file()
        } else {
            metadata.is_dir()
        };
        if !matches_type {
            return Err(AppErrorDto::new(
                "file.entry_type_changed",
                "本机项目类型已变更，请刷新目录",
            ));
        }
        Ok(path)
    }

    pub(crate) fn recheck_manager_entry(&self, id: &str) -> AppResult<DirectoryEntry> {
        let (handle, scope) = self.resolve(id)?;
        if !scope.session_id.starts_with("file-manager:") || scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("file.entry_ref_invalid", "文件引用已失效，请重新选择"));
        }
        let (path, meta) = validate_in_scope_with_metadata(&scope, &handle.path, false)?;
        let entry = self.describe_with_metadata(&handle.scope_id, path, meta)?;
        if entry.entry_ref != id {
            return Err(AppErrorDto::new("file.entry_ref_invalid", "文件引用已变更，请重新选择"));
        }
        Ok(entry)
    }

    fn resolve(&self, entry_ref: &str) -> AppResult<(EntryHandle, DirectoryScopeState)> {
        let handle = self
            .entries
            .read()
            .by_ref
            .get(entry_ref)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("file.entry_ref_invalid", "文件引用无效或已过期"))?;
        let scope = self.scope(&handle.scope_id)?;
        Ok((handle, scope))
    }

    fn scope(&self, scope_id: &str) -> AppResult<DirectoryScopeState> {
        self.scopes
            .read()
            .get(scope_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("file.scope_invalid", "目录访问范围无效或已过期"))
    }

    fn reusable_scope_root(
        &self,
        owner_id: &str,
        initial: &Path,
        provider: FileProviderKind,
    ) -> Option<PathBuf> {
        self.scopes
            .read()
            .values()
            .find(|scope| {
                scope.session_id == owner_id
                    && scope.provider == provider
                    && initial.starts_with(&scope.root)
            })
            .map(|scope| scope.root.clone())
    }

    fn insert_entry(&self, scope_id: &str, path: PathBuf) -> AppResult<String> {
        let key = (scope_id.to_string(), path.clone());
        let mut entries = self.entries.write();
        if let Some(entry_ref) = entries.by_path.get(&key) {
            return Ok(entry_ref.clone());
        }
        if entries.by_ref.len() >= MAX_ENTRY_HANDLES {
            return Err(AppErrorDto::new(
                "file.entry_handle_limit",
                "当前文件浏览会话已达到路径句柄上限，请刷新终端会话后重试",
            ));
        }
        let entry_ref = uuid::Uuid::new_v4().to_string();
        entries.by_ref.insert(
            entry_ref.clone(),
            EntryHandle {
                scope_id: scope_id.to_string(),
                path,
            },
        );
        entries.by_path.insert(key, entry_ref.clone());
        Ok(entry_ref)
    }

    fn remove_entry(&self, entry_ref: &str) {
        let mut entries = self.entries.write();
        if let Some(handle) = entries.by_ref.remove(entry_ref) {
            entries.by_path.remove(&(handle.scope_id, handle.path));
        }
    }

    fn describe(&self, scope_id: &str, path: PathBuf) -> AppResult<DirectoryEntry> {
        let metadata =
            fs::symlink_metadata(&path).app_error("file.metadata_failed", "无法读取项目属性")?;
        self.describe_with_metadata(scope_id, path, metadata)
    }

    fn describe_with_metadata(
        &self,
        scope_id: &str,
        path: PathBuf,
        metadata: fs::Metadata,
    ) -> AppResult<DirectoryEntry> {
        let is_symlink = is_reparse_point(&metadata);
        let modified_at = metadata.modified().ok().map(system_time_to_string);
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let is_hidden = is_hidden_entry(&metadata, &name);
        Ok(DirectoryEntry {
            created_at: metadata.created().ok().map(system_time_to_string),
            entry_ref: self.insert_entry(scope_id, path.clone())?,
            name,
            display_path: path.to_string_lossy().into_owned(),
            is_directory: metadata.is_dir(),
            is_symlink,
            is_hidden,
            size_bytes: (!metadata.is_dir())
                .then(|| i64::try_from(metadata.len()).unwrap_or(i64::MAX)),
            modified_at,
            permissions: None,
            user_id: None,
            group_id: None,
        })
    }
}

#[cfg(windows)]
fn is_hidden_entry(metadata: &fs::Metadata, name: &str) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
    name.starts_with('.') || metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden_entry(_metadata: &fs::Metadata, name: &str) -> bool {
    name.starts_with('.')
}

fn provider_for(path: &Path) -> FileProviderKind {
    if normalize_wsl_unc_path(path).is_some() {
        FileProviderKind::Wsl
    } else {
        FileProviderKind::Windows
    }
}

pub(crate) fn available_computer_drives() -> Vec<ComputerDrive> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        use windows::core::PCWSTR;

        // SAFETY: GetLogicalDrives has no pointer parameters and only reads the process drive map.
        let drive_mask = unsafe { GetLogicalDrives() };
        (0u8..26)
            .filter(|index| drive_mask & (1u32 << index) != 0)
            .filter_map(|index| {
                let letter = char::from(b'A' + index);
                let root_value = format!(r"{letter}:\");
                let root_wide = root_value.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
                // SAFETY: root_wide is a NUL-terminated drive root that lives for the call.
                let drive_type = unsafe { GetDriveTypeW(PCWSTR(root_wide.as_ptr())) };
                if !is_supported_computer_drive_type(drive_type) {
                    return None;
                }
                Some(ComputerDrive {
                    id: letter.to_string(),
                    label: format!("磁盘 ({letter}:)"),
                    root: PathBuf::from(root_value),
                })
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        vec![ComputerDrive {
            id: "root".to_string(),
            label: "文件系统".to_string(),
            root: PathBuf::from("/"),
        }]
    }
}

#[cfg(any(windows, test))]
fn is_supported_computer_drive_type(drive_type: u32) -> bool {
    // Win32 DRIVE_REMOVABLE (2) and DRIVE_FIXED (3). Remote, optical and virtual network
    // mappings must not enter the local file browser or automatic full-disk index.
    matches!(drive_type, 2 | 3)
}

fn computer_drive(drive_id: &str) -> AppResult<ComputerDrive> {
    #[cfg(windows)]
    if let Some(location) =
        crate::infrastructure::platform::windows::file_manager::special_locations()
            .into_iter()
            .find(|location| location.id == drive_id)
    {
        return Ok(ComputerDrive {
            id: location.id,
            label: location.label,
            root: location.display_path.into(),
        });
    }
    available_computer_drives()
        .into_iter()
        .find(|drive| drive.id.eq_ignore_ascii_case(drive_id))
        .ok_or_else(|| AppErrorDto::new("file.drive_invalid", "所选盘符不存在或当前不可用"))
}

fn preview_too_large(limit: u64) -> AppErrorDto {
    AppErrorDto::new(
        "file.preview_too_large",
        format!("预览支持不超过 {} MB 的文件", limit / (1024 * 1024)),
    )
}

fn preview_format(extension: &str) -> (FilePreviewKind, Option<&'static str>) {
    match extension {
        "csv" => (FilePreviewKind::Text, Some("text/csv; charset=utf-8")),
        "txt" | "md" | "markdown" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "xml" | "log"
        | "ini" | "conf" | "config" | "rs" | "ts" | "tsx" | "js" | "jsx" | "css" | "scss"
        | "sql" | "py" | "go" | "java" | "c" | "h" | "cpp" | "hpp" | "cs" | "ps1" | "bat"
        | "cmd" | "sh" | "env" | "gitignore" => {
            (FilePreviewKind::Text, Some("text/plain; charset=utf-8"))
        }
        "html" | "htm" | "xhtml" => (FilePreviewKind::Text, Some("text/plain; charset=utf-8")),
        "docx" | "docm" | "dotx" | "pptx" | "pptm" | "ppsx" | "odt" | "odp" => {
            (FilePreviewKind::OfficeText, None)
        }
        "xls" | "xlsx" | "xlsb" | "xlsm" | "ods" => (
            FilePreviewKind::Spreadsheet,
            Some("application/octet-stream"),
        ),
        "avif" => (FilePreviewKind::Image, Some("image/avif")),
        "ico" => (FilePreviewKind::Image, Some("image/x-icon")),
        "aac" => (FilePreviewKind::Audio, Some("audio/aac")),
        "opus" => (FilePreviewKind::Audio, Some("audio/ogg")),
        "ogv" => (FilePreviewKind::Video, Some("video/ogg")),
        "png" => (FilePreviewKind::Image, Some("image/png")),
        "jpg" | "jpeg" => (FilePreviewKind::Image, Some("image/jpeg")),
        "gif" => (FilePreviewKind::Image, Some("image/gif")),
        "webp" => (FilePreviewKind::Image, Some("image/webp")),
        "bmp" => (FilePreviewKind::Image, Some("image/bmp")),
        "svg" => (FilePreviewKind::Image, Some("image/svg+xml")),
        "pdf" => (FilePreviewKind::Pdf, Some("application/pdf")),
        "mp3" => (FilePreviewKind::Audio, Some("audio/mpeg")),
        "wav" => (FilePreviewKind::Audio, Some("audio/wav")),
        "ogg" | "oga" => (FilePreviewKind::Audio, Some("audio/ogg")),
        "m4a" => (FilePreviewKind::Audio, Some("audio/mp4")),
        "flac" => (FilePreviewKind::Audio, Some("audio/flac")),
        "mp4" | "m4v" => (FilePreviewKind::Video, Some("video/mp4")),
        "webm" => (FilePreviewKind::Video, Some("video/webm")),
        "mov" => (FilePreviewKind::Video, Some("video/quicktime")),
        _ => (FilePreviewKind::Unsupported, None),
    }
}

fn browser_scope_root(directory: &Path, provider: FileProviderKind) -> AppResult<PathBuf> {
    let candidate = match provider {
        FileProviderKind::Wsl => {
            let normalized_path = normalize_wsl_unc_path(directory).ok_or_else(|| {
                AppErrorDto::new("file.path_conversion_failed", "无法解析 WSL 根目录")
            })?;
            let normalized = normalized_path.to_string_lossy().replace('\\', "/");
            let mut parts = normalized.split('/').filter(|part| !part.is_empty());
            let host = parts.next().unwrap_or_default();
            let distribution = parts.next().unwrap_or_default();
            if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$"))
                || distribution.is_empty()
            {
                return Err(AppErrorDto::new(
                    "file.path_conversion_failed",
                    "无法解析 WSL 根目录",
                ));
            }
            PathBuf::from(format!(r"\\{host}\{distribution}"))
        }
        FileProviderKind::Windows => directory
            .ancestors()
            .last()
            .filter(|root| !root.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .ok_or_else(|| AppErrorDto::new("file.path_invalid", "无法解析磁盘根目录"))?,
        FileProviderKind::Ssh => {
            return Err(AppErrorDto::new(
                "file.provider_invalid",
                "SSH 路径不能作为本地文件范围",
            ));
        }
    };
    validate_existing_directory(&candidate)
}

fn navigable_parent(scope_root: &Path, directory: &Path) -> Option<PathBuf> {
    directory
        .parent()
        .filter(|parent| *parent != directory && parent.starts_with(scope_root))
        .map(Path::to_path_buf)
}

fn resolve_user_directory_path(
    scope: &DirectoryScopeState,
    current: &Path,
    requested: &str,
) -> AppResult<PathBuf> {
    if scope.provider == FileProviderKind::Wsl && requested.starts_with('/') {
        return wsl_absolute_path(&scope.root, requested);
    }
    let requested = Path::new(requested);
    Ok(if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        current.join(requested)
    })
}

fn wsl_absolute_path(scope_root: &Path, requested: &str) -> AppResult<PathBuf> {
    let normalized_root = normalize_wsl_unc_path(scope_root)
        .ok_or_else(|| AppErrorDto::new("file.path_conversion_failed", "无法解析 WSL 目录路径"))?
        .to_string_lossy()
        .replace('\\', "/");
    let mut parts = normalized_root.split('/').filter(|part| !part.is_empty());
    let host = parts.next().unwrap_or_default();
    let distribution = parts.next().unwrap_or_default();
    if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$"))
        || distribution.is_empty()
    {
        return Err(AppErrorDto::new(
            "file.path_conversion_failed",
            "无法解析 WSL 目录路径",
        ));
    }
    let relative = requested.trim_start_matches('/');
    if Path::new(relative)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(AppErrorDto::new(
            "file.scope_escape",
            "目标路径超出授权目录范围",
        ));
    }
    Ok(PathBuf::from(format!(r"\\{host}\{distribution}")).join(relative))
}

fn calculate_directory_size_bounded(
    scope: &DirectoryScopeState,
    directory: &Path,
) -> AppResult<DirectorySize> {
    let deadline = Instant::now() + DIRECTORY_SIZE_TIMEOUT;
    let mut pending = vec![directory.to_path_buf()];
    let mut visited = 0usize;
    let mut skipped = 0u32;
    let mut total = 0u64;
    while let Some(current) = pending.pop() {
        if scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "file.operation_cancelled",
                "文件夹大小统计已取消",
            ));
        }
        if Instant::now() >= deadline {
            return Err(AppErrorDto::new(
                "file.directory_size_timeout",
                "文件夹大小统计超过 5 秒，请缩小目录范围后重试",
            ));
        }
        let items = match fs::read_dir(&current) {
            Ok(items) => items,
            Err(_) => {
                skipped = skipped.saturating_add(1);
                continue;
            }
        };
        for item in items {
            visited = visited.saturating_add(1);
            if visited > MAX_DIRECTORY_SIZE_ENTRIES {
                return Err(AppErrorDto::new(
                    "file.directory_size_limit",
                    "文件夹大小统计超过 100,000 个项目，请缩小目录范围后重试",
                ));
            }
            if scope.cancellation.is_cancelled() {
                return Err(AppErrorDto::new(
                    "file.operation_cancelled",
                    "文件夹大小统计已取消",
                ));
            }
            if Instant::now() >= deadline {
                return Err(AppErrorDto::new(
                    "file.directory_size_timeout",
                    "文件夹大小统计超过 5 秒，请缩小目录范围后重试",
                ));
            }
            let item = match item {
                Ok(item) => item,
                Err(_) => {
                    skipped = skipped.saturating_add(1);
                    continue;
                }
            };
            let path = item.path();
            ensure_lexically_within(&scope.root, &path)?;
            if is_recovery_area(scope, &path) {
                continue;
            }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    skipped = skipped.saturating_add(1);
                    continue;
                }
            };
            if is_reparse_point(&metadata) {
                skipped = skipped.saturating_add(1);
            } else if metadata.is_dir() {
                pending.push(path);
            } else {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(DirectorySize {
        size_bytes: i64::try_from(total).unwrap_or(i64::MAX),
        skipped_entries: skipped,
    })
}

fn validate_existing_directory(path: &Path) -> AppResult<PathBuf> {
    let candidate = normalize_wsl_unc_path(path).unwrap_or_else(|| path.to_path_buf());
    reject_device_or_remote_path(&candidate)?;
    let canonical = dunce::canonicalize(&candidate)
        .map_err(|_| AppErrorDto::new("file.directory_not_found", "目录不存在或无法访问"))?;
    let canonical = normalize_wsl_unc_path(&canonical).unwrap_or(canonical);
    if !canonical.is_dir() {
        return Err(AppErrorDto::new("file.not_directory", "所选路径不是目录"));
    }
    Ok(canonical)
}

fn validate_in_scope(
    scope: &DirectoryScopeState,
    path: &Path,
    allow_scope_root: bool,
) -> AppResult<PathBuf> {
    validate_in_scope_with_metadata(scope, path, allow_scope_root).map(|(path, _)| path)
}

fn validate_in_scope_with_metadata(
    scope: &DirectoryScopeState,
    path: &Path,
    allow_scope_root: bool,
) -> AppResult<(PathBuf, fs::Metadata)> {
    let candidate = normalize_wsl_unc_path(path).unwrap_or_else(|| path.to_path_buf());
    reject_device_or_remote_path(&candidate)?;
    let metadata =
        fs::symlink_metadata(&candidate).app_error("file.not_found", "项目不存在或无法访问")?;
    if is_reparse_point(&metadata) {
        return Err(AppErrorDto::new(
            "file.reparse_point_denied",
            "为避免越界访问，首版不跟随符号链接或重解析点",
        ));
    }
    let canonical =
        dunce::canonicalize(&candidate).app_error("file.not_found", "项目不存在或无法访问")?;
    let canonical = normalize_wsl_unc_path(&canonical).unwrap_or(canonical);
    ensure_lexically_within(&scope.root, &canonical)?;
    ensure_not_recovery_area(scope, &canonical)?;
    if !allow_scope_root && canonical == scope.root {
        return Err(AppErrorDto::new(
            "file.scope_root_denied",
            "不能修改目录范围根节点",
        ));
    }
    Ok((canonical, metadata))
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn ensure_lexically_within(root: &Path, candidate: &Path) -> AppResult<()> {
    if candidate
        .components()
        .any(|part| matches!(part, Component::ParentDir))
        || !candidate.starts_with(root)
    {
        return Err(AppErrorDto::new(
            "file.scope_escape",
            "目标路径超出授权目录范围",
        ));
    }
    Ok(())
}

fn reject_device_or_remote_path(path: &Path) -> AppResult<()> {
    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase();
    if raw.contains('\0') || lower.starts_with(r"\\.\") || lower.starts_with(r"\\?\globalroot") {
        return Err(AppErrorDto::new("file.path_invalid", "设备路径不受支持"));
    }
    if is_unc_path(path) && normalize_wsl_unc_path(path).is_none() {
        return Err(AppErrorDto::new(
            "file.remote_unc_denied",
            "首版不支持远程 UNC 路径",
        ));
    }
    Ok(())
}

fn ensure_not_scope_root(scope: &DirectoryScopeState, path: &Path) -> AppResult<()> {
    if path == scope.root {
        return Err(AppErrorDto::new(
            "file.scope_root_denied",
            "不能修改目录范围根节点",
        ));
    }
    Ok(())
}

fn checked_recovery_path(record: &FileRecoveryRecord) -> AppResult<PathBuf> {
    let invalid = || AppErrorDto::new("file.recovery_scope_invalid", "恢复记录已超出应用恢复区");
    if record.provider != FileProviderKind::Wsl
        || normalize_wsl_unc_path(&record.root).is_none()
        || uuid::Uuid::try_parse(&record.id).is_err()
    {
        return Err(invalid());
    }
    let root = validate_existing_directory(&record.root)?;
    ensure_lexically_within(&root, &record.original)?;
    ensure_lexically_within(&root, &record.stored)?;
    let base = record.stored.parent().ok_or_else(invalid)?;
    if base.file_name() != Some(OsStr::new(".tools-desktop-recovery"))
        || !record.stored.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .starts_with(&format!("{}-", record.id))
        })
        || validate_existing_directory(base)? != base
    {
        return Err(invalid());
    }
    let metadata = fs::symlink_metadata(&record.stored)
        .app_error("file.recovery_not_found", "恢复区项目不存在")?;
    if is_reparse_point(&metadata) {
        return Err(invalid());
    }
    Ok(record.stored.clone())
}

fn is_recovery_area(scope: &DirectoryScopeState, path: &Path) -> bool {
    scope.provider == FileProviderKind::Wsl
        && path
            .components()
            .any(|part| part.as_os_str() == ".tools-desktop-recovery")
}

fn ensure_not_recovery_area(scope: &DirectoryScopeState, path: &Path) -> AppResult<()> {
    if is_recovery_area(scope, path) {
        return Err(AppErrorDto::new(
            "file.recovery_area_denied",
            "应用恢复区只能通过恢复入口访问",
        ));
    }
    Ok(())
}

fn validate_name(name: &str) -> AppResult<()> {
    if name.is_empty()
        || name.len() > 255
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
    {
        return Err(AppErrorDto::new("file.name_invalid", "文件或目录名称无效").with_field("name"));
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        return Err(
            AppErrorDto::new("file.name_reserved", "该名称是 Windows 保留名称").with_field("name"),
        );
    }
    Ok(())
}

fn resolve_conflict(path: &Path, strategy: FileConflictStrategy) -> AppResult<Option<PathBuf>> {
    if !path.exists() {
        return Ok(Some(path.to_path_buf()));
    }
    match strategy {
        FileConflictStrategy::Skip => Ok(None),
        FileConflictStrategy::Replace => Ok(Some(path.to_path_buf())),
        FileConflictStrategy::KeepBoth => {
            let parent = path
                .parent()
                .ok_or_else(|| AppErrorDto::new("file.path_invalid", "目标路径无效"))?;
            let stem = path.file_stem().and_then(OsStr::to_str).unwrap_or("entry");
            let extension = path.extension().and_then(OsStr::to_str);
            for index in 2..=10_000 {
                let name = match extension {
                    Some(extension) => format!("{stem} ({index}).{extension}"),
                    None => format!("{stem} ({index})"),
                };
                let candidate = parent.join(name);
                if !candidate.exists() {
                    return Ok(Some(candidate));
                }
            }
            Err(AppErrorDto::new(
                "file.conflict",
                "无法生成不冲突的副本名称",
            ))
        }
    }
}

fn copy_path(source: &Path, target: &Path) -> AppResult<()> {
    let metadata =
        fs::symlink_metadata(source).app_error("file.metadata_failed", "无法读取源项目属性")?;
    if is_reparse_point(&metadata) {
        return Err(AppErrorDto::new(
            "file.reparse_point_denied",
            "首版不复制符号链接或重解析点",
        ));
    }
    if metadata.is_dir() {
        fs::create_dir(target).app_error("file.copy_failed", "无法创建目标目录")?;
        for child in fs::read_dir(source).app_error("file.copy_failed", "无法读取源目录")? {
            let child = child.app_error("file.copy_failed", "无法读取源目录")?;
            copy_path(&child.path(), &target.join(child.file_name()))?;
        }
    } else {
        fs::copy(source, target).app_error("file.copy_failed", "无法复制文件")?;
    }
    Ok(())
}

fn move_verified(source: &Path, target: &Path) -> AppResult<()> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_path(source, target)?;
            if let Err(error) = verify_copy(source, target) {
                let _ = remove_path(target);
                return Err(error);
            }
            remove_path(source).map_err(|_| {
                AppErrorDto::new(
                    "file.move_source_delete_failed",
                    "目标已复制并验证，但源项目删除失败",
                )
            })
        }
    }
}

fn verify_copy(source: &Path, target: &Path) -> AppResult<()> {
    if path_shape(source)? != path_shape(target)? {
        return Err(AppErrorDto::new(
            "file.copy_verify_failed",
            "复制结果验证失败",
        ));
    }
    Ok(())
}

fn path_shape(path: &Path) -> AppResult<(u64, u64)> {
    let metadata =
        fs::symlink_metadata(path).app_error("file.copy_verify_failed", "无法验证复制结果")?;
    if metadata.is_dir() {
        let mut files = 0_u64;
        let mut bytes = 0_u64;
        for item in fs::read_dir(path).app_error("file.copy_verify_failed", "无法验证复制结果")?
        {
            let item = item.app_error("file.copy_verify_failed", "无法验证复制结果")?;
            let (child_files, child_bytes) = path_shape(&item.path())?;
            files = files.saturating_add(child_files);
            bytes = bytes.saturating_add(child_bytes);
        }
        Ok((files, bytes))
    } else {
        Ok((1, metadata.len()))
    }
}

fn remove_path(path: &Path) -> AppResult<()> {
    let metadata =
        fs::symlink_metadata(path).app_error("file.not_found", "项目不存在或无法访问")?;
    if metadata.is_dir() {
        fs::remove_dir_all(path).app_error("file.delete_failed", "无法删除目录")
    } else {
        fs::remove_file(path).app_error("file.delete_failed", "无法删除文件")
    }
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

pub(crate) fn to_wsl_path(path: &str) -> AppResult<String> {
    let normalized = normalize_wsl_unc_path(Path::new(path))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| path.replace('\\', "/"));
    let lower = normalized.to_ascii_lowercase();
    if lower.starts_with("//wsl.localhost/") || lower.starts_with("//wsl$/") {
        let mut parts = normalized.split('/').filter(|part| !part.is_empty());
        let _host = parts.next();
        let _distribution = parts.next();
        return Ok(format!("/{}", parts.collect::<Vec<_>>().join("/")));
    }
    let bytes = normalized.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/' && bytes[0].is_ascii_alphabetic() {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return Ok(format!("/mnt/{drive}/{}", &normalized[3..]));
    }
    Err(AppErrorDto::new(
        "file.path_conversion_failed",
        "无法将该 Windows 路径转换为 WSL 路径",
    ))
}

fn system_time_to_string(value: SystemTime) -> String {
    DateTime::<Utc>::from(value).to_rfc3339()
}

fn validate_text_file_metadata(metadata: &fs::Metadata) -> AppResult<()> {
    if !metadata.is_file() {
        return Err(AppErrorDto::new("file.not_file", "所选项目不是文件"));
    }
    if metadata.len() > MAX_TEXT_FILE_BYTES {
        return Err(AppErrorDto::new(
            "file.text_too_large",
            "文本编辑器仅支持不超过 4MB 的文件",
        ));
    }
    Ok(())
}

fn text_file_metadata_revision(metadata: &fs::Metadata) -> String {
    let modified_nanos = metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{}:{modified_nanos}", metadata.len())
}

fn text_file_revision(metadata: &fs::Metadata, bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{}:{hash:016x}", text_file_metadata_revision(metadata))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tempfile::tempdir;
    use tokio_util::sync::CancellationToken;

    use super::{
        DIRECTORY_SIZE_TIMEOUT, DirectoryScopeState, FileBrowserService, MAX_DIRECTORY_ENTRIES,
        MAX_DIRECTORY_SIZE_ENTRIES, MAX_ENTRY_HANDLES, MAX_TEXT_FILE_BYTES,
        calculate_directory_size_bounded, copy_path, is_supported_computer_drive_type,
        move_verified, navigable_parent, preview_format, reject_device_or_remote_path,
        resolve_conflict, to_wsl_path, validate_name, wsl_absolute_path,
    };
    use crate::contracts::{
        FileConflictStrategy, FilePreviewKind, FileProviderKind, SaveTextFileRequest,
        TextFileEncoding,
    };
    use crate::modules::terminal::TerminalService;
    use crate::tasks::TaskRegistry;

    #[test]
    fn entry_transfer_reveal_requires_an_explicit_directory_action() {
        use crate::contracts::RevealEntryRequest;
        use serde_json::{from_value, json};

        let old = from_value::<RevealEntryRequest>(json!({"entryRef":"ref"})).unwrap();
        assert!(!old.open_directory);
        let open = from_value::<RevealEntryRequest>(json!({
            "entryRef":"ref", "openDirectory":true
        }))
        .unwrap();
        assert!(open.open_directory);
        assert!(
            from_value::<RevealEntryRequest>(json!({
                "entryRef":"ref", "path":"untrusted", "openDirectory":true
            }))
            .is_err()
        );
    }

    #[test]
    fn entry_transfer_requires_fresh_manager_refs_and_local_target_directory() {
        let dir = tempdir().expect("temporary directory");
        let root = dunce::canonicalize(dir.path()).expect("root");
        let file = root.join("upload.txt");
        std::fs::write(&file, "text").unwrap();
        let terminal = TerminalService::new(TaskRegistry::default()).unwrap();
        let files = FileBrowserService::new(terminal);
        let open = |owner| {
            files
                .open_rooted_scope(
                    owner,
                    root.clone(),
                    root.clone(),
                    root.clone(),
                    FileProviderKind::Windows,
                    false,
                )
                .unwrap()
        };
        let scope = open("file-manager:drive");
        let local = files.insert_entry(&scope.id, file.clone()).unwrap();
        assert_eq!(
            files.terminal_transfer_path(&local, true, false).unwrap(),
            file
        );
        assert_eq!(
            files
                .terminal_transfer_path(&scope.root_ref, false, false)
                .unwrap(),
            root
        );
        assert!(
            files
                .terminal_transfer_path(&scope.root_ref, true, true)
                .is_err()
        );
        assert!(files.terminal_transfer_path(&local, false, false).is_err());
        assert!(files.terminal_transfer_path(&local, true, true).is_err());
        assert!(
            files
                .terminal_transfer_path(file.to_str().unwrap(), true, false)
                .is_err()
        );
        assert!(
            files
                .terminal_transfer_path(&open("pty").root_ref, false, false)
                .is_err()
        );
        assert_eq!(
            files.reveal(&local, true).unwrap_err().code,
            "file.entry_type_changed"
        );
        assert_eq!(
            files.reveal(&scope.root_ref, false).unwrap_err().code,
            "file.scope_root_denied"
        );
        let outside = tempdir().unwrap();
        let escaped = files
            .insert_entry(&scope.id, outside.path().to_owned())
            .unwrap();
        assert_eq!(
            files
                .terminal_transfer_path(&escaped, false, false)
                .unwrap_err()
                .code,
            "file.scope_escape"
        );
        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let linked = files.insert_entry(&scope.id, link).unwrap();
            assert_eq!(
                files
                    .terminal_transfer_path(&linked, true, false)
                    .unwrap_err()
                    .code,
                "file.reparse_point_denied"
            );
        }
        files.close_session_scopes("file-manager:drive");
        assert!(files.terminal_transfer_path(&local, true, false).is_err());
        assert!(files.reveal(&scope.root_ref, true).is_err());
    }

    #[test]
    fn file_browser_handles_are_stable_bounded_and_session_owned() {
        assert_eq!(MAX_DIRECTORY_ENTRIES, 50_000);
        assert_eq!(MAX_ENTRY_HANDLES, 65_536);
        let terminal = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let service = FileBrowserService::new(terminal.clone());
        service.scopes.write().insert(
            "scope".to_string(),
            DirectoryScopeState {
                session_id: "session".to_string(),
                root: Path::new("root").to_path_buf(),
                recovery_base: Path::new("root").to_path_buf(),
                provider: FileProviderKind::Windows,
                cancellation: CancellationToken::new(),
            },
        );
        let first = service
            .insert_entry("scope", Path::new("root/item.txt").to_path_buf())
            .expect("first handle");
        let repeated = service
            .insert_entry("scope", Path::new("root/item.txt").to_path_buf())
            .expect("stable handle");

        assert_eq!(first, repeated);
        assert_eq!(service.entries.read().by_ref.len(), 1);
        service.close_session_scopes("session");
        assert!(service.entries.read().by_ref.is_empty());
        assert!(service.scopes.read().is_empty());
        terminal.shutdown();
    }

    #[test]
    fn directory_size_scan_is_recursive_and_bounded() {
        assert_eq!(MAX_DIRECTORY_SIZE_ENTRIES, 100_000);
        assert_eq!(DIRECTORY_SIZE_TIMEOUT.as_secs(), 5);
        let directory = tempdir().unwrap();
        let nested = directory.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(directory.path().join("one.txt"), "123").unwrap();
        std::fs::write(nested.join("two.txt"), "4567").unwrap();
        let scope = DirectoryScopeState {
            session_id: "session".to_string(),
            root: directory.path().to_path_buf(),
            recovery_base: directory.path().to_path_buf(),
            provider: FileProviderKind::Windows,
            cancellation: CancellationToken::new(),
        };

        let result = calculate_directory_size_bounded(&scope, directory.path()).unwrap();

        assert_eq!(result.size_bytes, 7);
        assert_eq!(result.skipped_entries, 0);
        scope.cancellation.cancel();
        let error = calculate_directory_size_bounded(&scope, directory.path()).unwrap_err();
        assert_eq!(error.code, "file.operation_cancelled");
    }

    #[test]
    fn text_file_read_save_preserves_bom_and_rejects_stale_revision() {
        assert_eq!(MAX_TEXT_FILE_BYTES, 4 * 1024 * 1024);
        let directory = tempdir().unwrap();
        let root = dunce::canonicalize(directory.path()).unwrap();
        let path = root.join("notes.txt");
        std::fs::write(&path, b"\xef\xbb\xbfhello").unwrap();
        let terminal = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let service = FileBrowserService::new(terminal.clone());
        service.scopes.write().insert(
            "scope".to_string(),
            DirectoryScopeState {
                session_id: "session".to_string(),
                root: root.clone(),
                recovery_base: root,
                provider: FileProviderKind::Windows,
                cancellation: CancellationToken::new(),
            },
        );
        let entry_ref = service.insert_entry("scope", path.clone()).unwrap();

        let opened = service.read_text_file(&entry_ref).unwrap();
        assert_eq!(opened.content, "hello");
        assert_eq!(opened.encoding, TextFileEncoding::Utf8Bom);
        let saved = service
            .save_text_file(SaveTextFileRequest {
                entry_ref: entry_ref.clone(),
                content: "updated".to_string(),
                encoding: opened.encoding,
                expected_revision: opened.revision.clone(),
            })
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\xef\xbb\xbfupdated");
        assert_ne!(saved.revision, opened.revision);

        std::fs::write(&path, "external change").unwrap();
        let error = service
            .save_text_file(SaveTextFileRequest {
                entry_ref,
                content: "stale update".to_string(),
                encoding: TextFileEncoding::Utf8,
                expected_revision: saved.revision,
            })
            .unwrap_err();
        assert_eq!(error.code, "file.save_conflict");
        terminal.shutdown();
    }

    #[test]
    fn parent_is_reported_only_when_it_is_inside_the_browser_scope() {
        let directory = tempdir().unwrap();
        let child = directory.path().join("child");
        std::fs::create_dir(&child).unwrap();

        assert_eq!(
            navigable_parent(directory.path(), &child).as_deref(),
            Some(directory.path()),
        );
        assert_eq!(navigable_parent(directory.path(), directory.path()), None);
    }

    #[test]
    fn computer_drive_list_rejects_remote_and_optical_mappings() {
        assert!(is_supported_computer_drive_type(2));
        assert!(is_supported_computer_drive_type(3));
        assert!(!is_supported_computer_drive_type(4));
        assert!(!is_supported_computer_drive_type(5));
        assert!(!is_supported_computer_drive_type(6));
    }

    #[test]
    fn html_previews_use_the_code_editor_contract() {
        assert_eq!(
            preview_format("html"),
            (FilePreviewKind::Text, Some("text/plain; charset=utf-8")),
        );
        assert_eq!(
            preview_format("tsx"),
            (FilePreviewKind::Text, Some("text/plain; charset=utf-8")),
        );
    }

    #[test]
    fn file_manager_preview_reads_50_mb_and_rejects_larger_inline_files() {
        use super::{
            FILE_MANAGER_PREVIEW_LIMITS, MAX_FILE_MANAGER_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES,
        };
        use std::io::{Seek, Write};

        let file = tempfile::tempfile().unwrap();
        file.set_len(MAX_FILE_MANAGER_PREVIEW_BYTES).unwrap();
        let preview =
            FileBrowserService::decode_preview(file, "png".into(), FILE_MANAGER_PREVIEW_LIMITS)
                .unwrap();
        assert_eq!(preview.kind, FilePreviewKind::Image);
        let data_url = preview.data_url.unwrap();
        let encoded = data_url.strip_prefix("data:image/png;base64,").unwrap();
        assert_eq!(
            encoded.len(),
            (MAX_FILE_MANAGER_PREVIEW_BYTES as usize).div_ceil(3) * 4
        );

        let larger = tempfile::tempfile().unwrap();
        larger.set_len(MAX_FILE_MANAGER_PREVIEW_BYTES + 1).unwrap();
        let error =
            FileBrowserService::decode_preview(larger, "pdf".into(), FILE_MANAGER_PREVIEW_LIMITS)
                .unwrap_err();
        assert_eq!(error.code, "file.preview_too_large");

        let mut csv = tempfile::tempfile().unwrap();
        csv.write_all(&b"label,value\nreport,001\n".repeat(60_000))
            .unwrap();
        csv.set_len(MAX_FILE_MANAGER_PREVIEW_BYTES).unwrap();
        csv.rewind().unwrap();
        let preview =
            FileBrowserService::decode_preview(csv, "csv".into(), FILE_MANAGER_PREVIEW_LIMITS)
                .unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.text.unwrap().len() as u64, MAX_TEXT_PREVIEW_BYTES);
        assert_eq!(
            preview.mime_type.as_deref(),
            Some("text/csv; charset=utf-8")
        );
    }

    #[test]
    fn rejects_reserved_windows_names() {
        assert!(validate_name("CON.txt").is_err());
        assert!(validate_name("valid name.txt").is_ok());
    }

    #[test]
    fn converts_windows_and_wsl_unc_paths() {
        assert_eq!(to_wsl_path(r"C:\Users\测试").unwrap(), "/mnt/c/Users/测试");
        assert_eq!(
            to_wsl_path(r"\\wsl.localhost\Ubuntu\home\user").unwrap(),
            "/home/user"
        );
        assert_eq!(
            to_wsl_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\user").unwrap(),
            "/home/user"
        );
        assert!(
            reject_device_or_remote_path(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu\home\user"))
                .is_ok()
        );
        assert!(reject_device_or_remote_path(Path::new(r"\\server\share\folder")).is_err());
        let resolved =
            wsl_absolute_path(Path::new(r"\\wsl.localhost\Ubuntu\root"), "/root/project").unwrap();
        assert_eq!(
            resolved.to_string_lossy().replace('\\', "/"),
            "//wsl.localhost/Ubuntu/root/project"
        );
    }

    #[test]
    fn skip_conflict_returns_none() {
        let existing = std::env::current_dir().unwrap();
        assert!(
            resolve_conflict(&existing, FileConflictStrategy::Skip)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn copies_unicode_paths_and_preserves_source() {
        let directory = tempdir().unwrap();
        let source = directory.path().join("源 文件.txt");
        let target = directory.path().join("副本 文件.txt");
        std::fs::write(&source, "终端内容").unwrap();

        copy_path(&source, &target).unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "终端内容");
        assert!(source.exists());
    }

    #[test]
    fn failed_cross_device_fallback_never_deletes_source() {
        let directory = tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let target = directory.path().join("missing-parent").join("target.txt");
        std::fs::write(&source, "keep me").unwrap();

        assert!(move_verified(&source, &target).is_err());
        assert_eq!(std::fs::read_to_string(source).unwrap(), "keep me");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_copy_symbolic_links() {
        use std::os::unix::fs::symlink;

        let directory = tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let link = directory.path().join("source-link");
        let target = directory.path().join("target.txt");
        std::fs::write(&source, "content").unwrap();
        symlink(&source, &link).unwrap();

        let error = copy_path(&link, &target).unwrap_err();
        assert_eq!(error.code, "file.reparse_point_denied");
        assert!(!target.exists());
    }
}
