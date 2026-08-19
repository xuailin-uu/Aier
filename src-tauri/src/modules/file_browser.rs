use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::contracts::{
    DirectoryEntry, DirectoryScope, FileConflictStrategy, FileMutationResult, FileProviderKind,
    FormattedTerminalPath, ShellKind, TransferEntriesRequest,
};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::modules::terminal::TerminalService;

#[derive(Clone)]
pub struct FileBrowserService {
    terminal: TerminalService,
    scopes: Arc<RwLock<HashMap<String, DirectoryScopeState>>>,
    entries: Arc<RwLock<HashMap<String, EntryHandle>>>,
    recoveries: Arc<RwLock<HashMap<String, RecoveryHandle>>>,
}

#[derive(Clone)]
struct DirectoryScopeState {
    root: PathBuf,
    provider: FileProviderKind,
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
    pub created_at: String,
}

impl FileBrowserService {
    pub fn new(terminal: TerminalService) -> Self {
        Self {
            terminal,
            scopes: Arc::default(),
            entries: Arc::default(),
            recoveries: Arc::default(),
        }
    }

    pub fn open_scope(&self, session_id: &str) -> AppResult<DirectoryScope> {
        let directory = self.terminal.session_directory(session_id)?;
        let root = validate_existing_directory(&directory.path)?;
        let provider = provider_for(&root);
        let scope_id = uuid::Uuid::new_v4().to_string();
        let root_ref = self.insert_entry(&scope_id, root.clone());
        self.scopes.write().insert(
            scope_id.clone(),
            DirectoryScopeState {
                root: root.clone(),
                provider,
            },
        );
        Ok(DirectoryScope {
            id: scope_id,
            root_ref,
            display_path: root.to_string_lossy().into_owned(),
            provider_kind: provider,
            synchronized: directory.synchronized,
        })
    }

    pub fn list_entries(&self, directory_ref: &str) -> AppResult<Vec<DirectoryEntry>> {
        let (handle, scope) = self.resolve(directory_ref)?;
        let directory = validate_in_scope(&scope, &handle.path, true)?;
        let metadata =
            fs::metadata(&directory).app_error("file.metadata_failed", "无法读取目录信息")?;
        if !metadata.is_dir() {
            return Err(AppErrorDto::new("file.not_directory", "所选项目不是目录"));
        }

        let mut result = Vec::new();
        for item in fs::read_dir(&directory).app_error("file.read_failed", "无法读取目录内容")?
        {
            let item = item.app_error("file.read_failed", "无法读取目录内容")?;
            let path = item.path();
            if is_recovery_area(&scope, &path) {
                continue;
            }
            ensure_lexically_within(&scope.root, &path)?;
            result.push(self.describe(&handle.scope_id, path)?);
        }
        result.sort_by(|left, right| {
            right
                .is_directory
                .cmp(&left.is_directory)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        Ok(result)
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
        self.entries.write().remove(entry_ref);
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
                    let recovery_root = scope.root.join(".tools-desktop-recovery");
                    fs::create_dir_all(&recovery_root)
                        .app_error("file.recovery_failed", "无法创建 WSL 恢复区")?;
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
                                stored,
                                created_at: Utc::now().to_rfc3339(),
                            },
                        },
                    );
                    recovery_ids.push(recovery_id);
                }
            }
            self.entries.write().remove(entry_ref);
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
        if recovery.provider != FileProviderKind::Wsl {
            return Err(AppErrorDto::new(
                "file.recovery_provider_invalid",
                "恢复记录的文件系统类型无效",
            ));
        }
        let root = validate_existing_directory(&recovery.root)?;
        ensure_lexically_within(&root, &recovery.original)?;
        ensure_lexically_within(&root, &recovery.stored)?;
        let metadata = fs::symlink_metadata(&recovery.stored)
            .app_error("file.recovery_not_found", "恢复区项目不存在")?;
        if is_reparse_point(&metadata) {
            return Err(AppErrorDto::new(
                "file.reparse_point_denied",
                "恢复区项目包含不受支持的重解析点",
            ));
        }
        let stored = dunce::canonicalize(&recovery.stored)
            .app_error("file.recovery_not_found", "恢复区项目不存在")?;
        let recovery_root = root.join(".tools-desktop-recovery");
        if !stored.starts_with(&recovery_root) {
            return Err(AppErrorDto::new(
                "file.recovery_scope_invalid",
                "恢复记录已超出应用恢复区",
            ));
        }
        if recovery.original.exists() {
            return Err(AppErrorDto::new("file.conflict", "原位置已有同名项目"));
        }
        move_verified(&stored, &recovery.original)?;
        Ok(FileMutationResult {
            changed_entries: Vec::new(),
            skipped: 0,
            recovery_ids: Vec::new(),
        })
    }

    pub fn reveal(&self, entry_ref: &str) -> AppResult<()> {
        let (handle, scope) = self.resolve(entry_ref)?;
        let path = validate_in_scope(&scope, &handle.path, false)?;
        #[cfg(windows)]
        {
            let executable = PathBuf::from(
                std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
            )
            .join("explorer.exe");
            Command::new(executable)
                .arg(format!("/select,{}", path.to_string_lossy()))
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
                self.entries.write().remove(source_ref);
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

    fn resolve(&self, entry_ref: &str) -> AppResult<(EntryHandle, DirectoryScopeState)> {
        let handle =
            self.entries.read().get(entry_ref).cloned().ok_or_else(|| {
                AppErrorDto::new("file.entry_ref_invalid", "文件引用无效或已过期")
            })?;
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

    fn insert_entry(&self, scope_id: &str, path: PathBuf) -> String {
        let entry_ref = uuid::Uuid::new_v4().to_string();
        self.entries.write().insert(
            entry_ref.clone(),
            EntryHandle {
                scope_id: scope_id.to_string(),
                path,
            },
        );
        entry_ref
    }

    fn describe(&self, scope_id: &str, path: PathBuf) -> AppResult<DirectoryEntry> {
        let metadata =
            fs::symlink_metadata(&path).app_error("file.metadata_failed", "无法读取项目属性")?;
        let is_symlink = is_reparse_point(&metadata);
        let modified_at = metadata.modified().ok().map(system_time_to_string);
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Ok(DirectoryEntry {
            entry_ref: self.insert_entry(scope_id, path.clone()),
            name,
            display_path: path.to_string_lossy().into_owned(),
            is_directory: metadata.is_dir(),
            is_symlink,
            size_bytes: (!metadata.is_dir())
                .then(|| i64::try_from(metadata.len()).unwrap_or(i64::MAX)),
            modified_at,
        })
    }
}

fn provider_for(path: &Path) -> FileProviderKind {
    let raw = path.to_string_lossy().to_ascii_lowercase();
    if raw.starts_with(r"\\wsl.localhost\") || raw.starts_with(r"\\wsl$\") {
        FileProviderKind::Wsl
    } else {
        FileProviderKind::Windows
    }
}

fn validate_existing_directory(path: &Path) -> AppResult<PathBuf> {
    reject_device_or_remote_path(path)?;
    let canonical = dunce::canonicalize(path)
        .map_err(|_| AppErrorDto::new("file.directory_not_found", "目录不存在或无法访问"))?;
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
    reject_device_or_remote_path(path)?;
    let metadata =
        fs::symlink_metadata(path).app_error("file.not_found", "项目不存在或无法访问")?;
    if is_reparse_point(&metadata) {
        return Err(AppErrorDto::new(
            "file.reparse_point_denied",
            "为避免越界访问，首版不跟随符号链接或重解析点",
        ));
    }
    let canonical =
        dunce::canonicalize(path).app_error("file.not_found", "项目不存在或无法访问")?;
    ensure_lexically_within(&scope.root, &canonical)?;
    ensure_not_recovery_area(scope, &canonical)?;
    if !allow_scope_root && canonical == scope.root {
        return Err(AppErrorDto::new(
            "file.scope_root_denied",
            "不能修改目录范围根节点",
        ));
    }
    Ok(canonical)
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
    if lower.starts_with(r"\\")
        && !lower.starts_with(r"\\wsl.localhost\")
        && !lower.starts_with(r"\\wsl$\")
    {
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

fn is_recovery_area(scope: &DirectoryScopeState, path: &Path) -> bool {
    scope.provider == FileProviderKind::Wsl
        && path.starts_with(scope.root.join(".tools-desktop-recovery"))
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

fn to_wsl_path(path: &str) -> AppResult<String> {
    let normalized = path.replace('\\', "/");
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

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::{copy_path, move_verified, resolve_conflict, to_wsl_path, validate_name};
    use crate::contracts::FileConflictStrategy;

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
