//! Scoped access to user-selected local projects. The creation tool only creates
//! new files. Verified edits use the separate writeback transaction.
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::project_startup::ProjectAssembly;
#[cfg(windows)]
use super::task_writeback::WritebackBudget;
use tokio::sync::Semaphore;

use crate::error::{AppErrorDto, AppResult};

pub(in crate::modules::ai) mod browser;
#[cfg(windows)]
mod publication;
#[cfg(windows)]
mod wsl;

const SNAPSHOT_ENTRY_BUDGET: usize = 2048;

#[derive(Default)]
pub(super) struct PublishedDirectories {
    #[cfg(windows)]
    created: std::collections::BTreeMap<String, publication::CreatedDirectory>,
}
pub use browser::{
    AiFileSource, AiProjectFileContent, AiProjectFileEntry, AiProjectPathRequest, AiReplyPreview,
    SaveAiFileSourceRequest,
};

fn check_review_cancel(cancel: &tokio_util::sync::CancellationToken) -> AppResult<()> {
    if cancel.is_cancelled() {
        return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
    }
    Ok(())
}

fn project_config_invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.project_config_invalid",
        "项目配置或规则文件不可读取、格式无效或超出大小限制",
    )
}

pub(super) fn browse_only(path: &Path) -> bool {
    path.parent().is_none()
}

const MARKER: &str = ".toolbox-project";

fn invalid_directory() -> AppErrorDto {
    AppErrorDto::new(
        "ai.project_directory_invalid",
        "请检查本地或 WSL 项目目录是否可访问、身份是否变化，以及目录或上级是否包含链接",
    )
}

pub(super) async fn pick_parent<R: tauri::Runtime>(
    window: &tauri::Window<R>,
    picker: Arc<Semaphore>,
    title: &'static str,
) -> AppResult<Option<PathBuf>> {
    use tauri_plugin_dialog::DialogExt;
    let permit = picker
        .try_acquire_owned()
        .map_err(|_| AppErrorDto::new("ai.project_picker_busy", "已有目录选择窗口打开"))?;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title(title)
        .pick_folder(move |selected| {
            let _permit = permit;
            let _ = sender.send(selected);
        });
    receiver
        .await
        .map_err(|_| AppErrorDto::new("ai.project_picker_failed", "目录选择窗口已关闭"))?
        .map(|file| file.into_path().map_err(|_| invalid_directory()))
        .transpose()
}

pub(super) async fn blocking<T: Send + 'static>(
    slots: Arc<Semaphore>,
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("ai.cancelled", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| AppErrorDto::new("ai.project_io_failed", "项目文件操作中断"))?
}

pub(super) fn memory_file(root: &Path, name: &str, limit: u64) -> AppResult<Option<String>> {
    let Some(directory) = Directory::open_existing(root)? else {
        return Ok(None);
    };
    directory.read_input(name, limit)
}

pub(super) struct MemoryDirectory {
    _lock: File,
    directory: Directory,
}

impl MemoryDirectory {
    pub(super) fn replace(
        &self,
        name: &str,
        source: Option<String>,
        bytes: Vec<u8>,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> AppResult<()> {
        #[cfg(windows)]
        {
            // MoveFileEx cannot replace a file while we pin its parent without
            // delete sharing. Use the same verified transaction as project rules.
            write_memory_file(&self.directory, name, source, bytes, cancellation)
        }
        #[cfg(not(windows))]
        {
            let _ = source;
            let error = || AppErrorDto::new("ai.agent_memory_unavailable", "无法安全保存个人记忆");
            let mut temp =
                tempfile::NamedTempFile::new_in(self.directory.base()).map_err(|_| error())?;
            temp.write_all(&bytes)
                .and_then(|_| temp.as_file().sync_all())
                .map_err(|_| error())?;
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
            }
            temp.persist(self.directory.base().join(name))
                .map_err(|_| error())?;
            Ok(())
        }
    }
}

#[cfg(windows)]
fn write_memory_file(
    directory: &Directory,
    name: &str,
    source: Option<String>,
    bytes: Vec<u8>,
    cancellation: &tokio_util::sync::CancellationToken,
) -> AppResult<()> {
    use super::task_writeback::{Change, Entry};
    use sha2::{Digest, Sha256};

    let digest = |bytes: &[u8]| Entry::File(format!("{:x}", Sha256::digest(bytes)));
    let change = Change {
        path: format!("/project/{name}"),
        before: source.map(|text| digest(text.as_bytes())),
        after: Some(digest(&bytes)),
        moved_from: None,
        copied_from: None,
        bytes,
    };
    let budget = WritebackBudget::new(cancellation.clone());
    crate::infrastructure::platform::windows::ai_project_files::commit_scoped_candidates(
        std::slice::from_ref(&change),
        |_| Ok(&directory.path),
        &budget,
    )
    .map_err(|error| {
        if error.code == "ai.task_writeback_conflict" {
            AppErrorDto::new(
                "ai.agent_memory_conflict",
                "记忆文件已变化或被占用，请核对后重新提交",
            )
        } else {
            error
        }
    })
}

pub(super) fn lock_memory_directory(path: &Path) -> AppResult<MemoryDirectory> {
    match fs::create_dir(path) {
        Ok(()) => (),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(invalid_directory()),
    }
    let directory = Directory::open(path)?;
    let file = match File::create_new(directory.base().join("preferences.lock")) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => directory
            .open_input("preferences.lock")
            .map_err(|_| invalid_directory())?,
        Err(_) => return Err(invalid_directory()),
    };
    file.try_lock().map_err(|_| {
        AppErrorDto::new("ai.agent_memory_conflict", "个人记忆正在更新，请稍后重试")
    })?;
    Ok(MemoryDirectory {
        _lock: file,
        directory,
    })
}

fn reserved_windows_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
        })
    })
}

pub(super) fn validate_leaf(name: &str) -> AppResult<()> {
    if name.is_empty()
        || name.encode_utf16().count() > 160
        || name.ends_with(['.', ' '])
        || name == "."
        || name == ".."
        || name.eq_ignore_ascii_case(MARKER)
        || reserved_windows_name(name)
        || name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return Err(AppErrorDto::new(
            "ai.project_invalid_name",
            "请使用有效的本地文件夹或文件名称",
        ));
    }
    Ok(())
}

// Keep every Windows ancestor open without write/delete sharing. An ancestor
// cannot be replaced with a junction between validation and file creation.
#[derive(Debug)]
struct Directory {
    path: PathBuf,
    #[cfg(windows)]
    _ancestors: Vec<File>,
    #[cfg(target_os = "linux")]
    handle: File,
}

impl Directory {
    fn open(path: &Path) -> AppResult<Self> {
        Self::open_existing(path)?.ok_or_else(invalid_directory)
    }

    fn open_existing(path: &Path) -> AppResult<Option<Self>> {
        if !path.is_absolute()
            || path.components().count() > 128
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(invalid_directory());
        }
        #[cfg(windows)]
        {
            let (path, handles) =
                match crate::infrastructure::platform::windows::ai_project_files::lock_project_directory(
                    path,
                ) {
                    Ok(value) => value,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(_) => return Err(invalid_directory()),
                };
            Ok(Some(Self {
                path,
                _ancestors: handles,
            }))
        }
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{Mode, OFlags, openat};
            let mut handle = File::open("/").map_err(|_| invalid_directory())?;
            for c in path.components() {
                if let std::path::Component::Normal(name) = c {
                    handle = match openat(
                        &handle,
                        name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    ) {
                        Ok(fd) => File::from(fd),
                        Err(rustix::io::Errno::NOENT) => return Ok(None),
                        Err(_) => return Err(invalid_directory()),
                    };
                }
            }
            Ok(Some(Self {
                path: path.to_owned(),
                handle,
            }))
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        Err(invalid_directory())
    }

    fn open_input(&self, name: &str) -> std::io::Result<File> {
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{Mode, OFlags, openat};
            Ok(File::from(openat(
                &self.handle,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?))
        }
        #[cfg(windows)]
        {
            crate::infrastructure::platform::windows::ai_project_files::open_marker(
                &self.base().join(name),
            )
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            File::open(self.base().join(name))
        }
    }

    fn read_input(&self, name: &str, limit: u64) -> AppResult<Option<String>> {
        self.read_bytes(name, limit)?
            .map(|bytes| String::from_utf8(bytes).map_err(|_| invalid_directory()))
            .transpose()
    }

    fn read_bytes(&self, name: &str, limit: u64) -> AppResult<Option<Vec<u8>>> {
        self.read_bytes_with_spelling(name, limit, false)
    }

    fn read_bytes_with_spelling(
        &self,
        name: &str,
        limit: u64,
        exact_spelling: bool,
    ) -> AppResult<Option<Vec<u8>>> {
        let invalid = project_config_invalid;
        let Some(file) = self.open_verified_input(name, limit, exact_spelling)? else {
            return Ok(None);
        };
        let mut text = Vec::new();
        if limit == u64::MAX {
            std::io::Read::read_to_end(&mut &file, &mut text).map_err(|_| invalid())?;
        } else {
            file.take(limit.saturating_add(1))
                .read_to_end(&mut text)
                .map_err(|_| invalid())?;
        }
        if text.len() as u64 > limit {
            return Err(invalid());
        }
        Ok(Some(text))
    }

    fn open_verified_input(
        &self,
        name: &str,
        limit: u64,
        exact_spelling: bool,
    ) -> AppResult<Option<File>> {
        let invalid = project_config_invalid;
        let file = match self.open_input(name) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(invalid()),
        };
        let meta = file.metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.len() > limit {
            return Err(invalid());
        }
        #[cfg(target_os = "linux")]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            return Err(invalid());
        }
        #[cfg(windows)]
        if !crate::infrastructure::platform::windows::ai_project_files::single_link(&file)
            .map_err(|_| invalid())?
        {
            return Err(invalid());
        }
        #[cfg(windows)]
        if exact_spelling
            && !crate::infrastructure::platform::windows::ai_project_files::matches_spelling(
                &self.path.join(name),
                name,
            )
            .map_err(|_| invalid())?
        {
            return Err(invalid());
        }
        #[cfg(not(windows))]
        let _ = exact_spelling;
        Ok(Some(file))
    }

    fn assembly(&self, prior: Option<&Arc<ProjectAssembly>>) -> AppResult<Arc<ProjectAssembly>> {
        ProjectAssembly::prepare(
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(invalid_directory)?,
            self.read_input("config.toml", 8192)?,
            self.read_input("AGENTS.md", super::agent_memory::RULE_FILE_BYTES)?
                .map(super::agent_memory::without_managed_rules)
                .transpose()?,
            prior,
        )
    }

    fn identity(&self) -> AppResult<String> {
        #[cfg(windows)]
        {
            use crate::infrastructure::platform::windows::ai_project_files;
            let file = self._ancestors.last().ok_or_else(invalid_directory)?;
            if let Some(distribution) =
                crate::modules::windows_path::wsl_distribution_for_path(&self.path)
            {
                return ai_project_files::wsl_directory_identity(file, &distribution)
                    .map_err(|_| invalid_directory());
            }
            ai_project_files::directory_identity(file).map_err(|_| invalid_directory())
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = self.handle.metadata().map_err(|_| invalid_directory())?;
            let created = metadata
                .created()
                .map_err(|_| invalid_directory())?
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| invalid_directory())?;
            Ok(format!(
                "unix:{}:{}:{}",
                metadata.dev(),
                metadata.ino(),
                created.as_nanos()
            ))
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        Err(invalid_directory())
    }

    fn selected_assembly(&self, expected: &str) -> AppResult<Arc<ProjectAssembly>> {
        if self.identity()? != expected {
            return Err(invalid_directory());
        }
        if self.read_input(MARKER, 64)?.is_some() {
            return self.assembly(None);
        }
        let name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid_directory)?;
        let git =
            fs::symlink_metadata(self.base().join(".git")).is_ok_and(|m| m.is_file() || m.is_dir());
        let rules = self
            .read_input("AGENTS.md", super::agent_memory::RULE_FILE_BYTES)?
            .map(super::agent_memory::without_managed_rules)
            .transpose()?;
        ProjectAssembly::selected(name, git, rules)
    }

    fn verify_owner(&self, id: &str) -> AppResult<()> {
        let marker = self.open_input(MARKER).map_err(|_| invalid_directory())?;
        let meta = marker.metadata().map_err(|_| invalid_directory())?;
        if !meta.is_file() || meta.len() != id.len() as u64 {
            return Err(invalid_directory());
        }
        let mut owner = String::new();
        marker
            .take(64)
            .read_to_string(&mut owner)
            .map_err(|_| invalid_directory())?;
        if owner == id {
            Ok(())
        } else {
            Err(invalid_directory())
        }
    }

    fn base(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", self.handle.as_raw_fd()))
        }
        #[cfg(not(target_os = "linux"))]
        self.path.clone()
    }
}

pub(super) struct Selection {
    pub path: String,
    pub identity: String,
    pub name: String,
    pub marker: Option<String>,
    // Keep the original identity pinned until the binding transaction commits.
    _directory: Directory,
}
impl Selection {
    pub fn open(path: &Path) -> AppResult<Self> {
        Self::from_directory(Directory::open(path)?)
    }

    pub fn open_project(path: &Path) -> AppResult<Self> {
        Self::open(path)
    }

    fn from_directory(directory: Directory) -> AppResult<Self> {
        let identity = directory.identity()?;
        let marker = if browse_only(&directory.path) {
            None
        } else {
            directory.read_input(MARKER, 64)?
        };
        let path = directory
            .path
            .to_str()
            .ok_or_else(invalid_directory)?
            .to_owned();
        let root_name = directory.path.to_string_lossy();
        let name = directory
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .or_else(|| {
                root_name
                    .trim_end_matches(std::path::is_separator)
                    .rsplit(std::path::is_separator)
                    .next()
            })
            .filter(|name| !name.is_empty())
            .unwrap_or("根目录")
            .chars()
            .take(64)
            .collect();
        Ok(Self {
            path,
            identity,
            name,
            marker,
            _directory: directory,
        })
    }
}
pub(super) struct NewProject {
    created: bool,
    root: Directory,
    parent: Directory,
}

impl NewProject {
    pub fn create(parent: &Path, name: String, id: &str) -> AppResult<Self> {
        validate_leaf(&name)?;
        let parent = Directory::open(parent)?;
        for ancestor in parent.path.ancestors() {
            match fs::symlink_metadata(ancestor.join(MARKER)) {
                Ok(_) => {
                    return Err(AppErrorDto::new(
                        "ai.project_nested",
                        "请选择现有项目以外的父目录",
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err(invalid_directory()),
            }
        }
        let root = parent.base().join(&name);
        if let Err(error) = fs::create_dir(&root) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(AppErrorDto::new(
                    "ai.project_create_failed",
                    "无法创建项目目录，请检查写入权限",
                ));
            }
            // Reattaching this collection after detach must preserve its original files.
            let directory = Directory::open(&parent.path.join(&name))?;
            directory.verify_owner(id).map_err(|_| {
                AppErrorDto::new(
                    "ai.project_directory_exists",
                    "目标目录已存在，请更改名称或父目录",
                )
            })?;
            return Ok(Self {
                root: directory,
                parent,
                created: false,
            });
        }
        let dir = match Directory::open(&parent.path.join(&name)) {
            Ok(directory) => directory,
            Err(error) => {
                let _ = fs::remove_dir(root);
                return Err(error);
            }
        };
        let marker_path = dir.base().join(MARKER);
        let mut marker = match File::create_new(&marker_path) {
            Ok(marker) => marker,
            Err(_) => {
                drop(dir);
                let _ = fs::remove_dir(root);
                return Err(invalid_directory());
            }
        };
        let project = Self {
            parent,
            root: dir,
            created: true,
        };
        if marker.write_all(id.as_bytes()).is_err() {
            drop(marker);
            project.rollback();
            return Err(invalid_directory());
        }
        for name in ["upfiles", "outputs"] {
            if fs::create_dir(project.root.base().join(name)).is_err() {
                drop(marker);
                project.rollback();
                return Err(invalid_directory());
            }
        }
        Ok(project)
    }

    pub fn path(&self) -> &Path {
        &self.root.path
    }
    pub fn rollback(self) {
        if !self.created {
            return;
        }
        let file_name = self.root.path.file_name();
        let directory = file_name.map(|name| self.parent.base().join(name));
        // Never recurse into files added concurrently while the binding was pending.
        for name in ["upfiles", "outputs"] {
            let _ = fs::remove_dir(self.root.base().join(name));
        }
        let _ = fs::remove_file(self.root.base().join(MARKER));
        drop(self.root);
        if let Some(directory) = directory {
            let _ = fs::remove_dir(directory);
        }
    }
}

pub(crate) struct ProjectRun {
    pub(super) assembly: Arc<ProjectAssembly>,
    pub(super) git_layout: serde_json::Value,
    // Drop the scratch handle before TempDir cleans up, while root is still held.
    additional: Option<(Directory, bool)>,
    scratch: Directory,
    temp: tempfile::TempDir,
    write_slot: Arc<Semaphore>,
    #[cfg(windows)]
    pub(super) team_publication: Option<Arc<tokio::sync::Mutex<PublishedDirectories>>>,
    #[cfg(windows)]
    team_source: Option<(String, String)>,
    root: Directory,
}

impl ProjectRun {
    pub(super) fn prepare(path: &Path, id: &str) -> AppResult<Arc<ProjectAssembly>> {
        let directory = Directory::open(path)?;
        directory.verify_owner(id)?;
        directory.assembly(None)
    }

    pub(super) fn prepare_selected(path: &Path, identity: &str) -> AppResult<Arc<ProjectAssembly>> {
        Directory::open(path)?.selected_assembly(identity)
    }

    pub(super) fn open_selected(
        path: &Path,
        identity: &str,
        scratch_parent: &Path,
    ) -> AppResult<Self> {
        let root = Directory::open(path)?;
        let assembly = root.selected_assembly(identity)?;
        Self::with_scratch(root, assembly, scratch_parent)
    }

    fn with_scratch(
        root: Directory,
        assembly: Arc<ProjectAssembly>,
        scratch_parent: &Path,
    ) -> AppResult<Self> {
        fs::create_dir_all(scratch_parent).map_err(|_| invalid_directory())?;
        let temp = tempfile::Builder::new()
            .prefix("task-")
            .tempdir_in(scratch_parent)
            .map_err(|_| invalid_directory())?;
        let scratch = Directory::open(temp.path())?;
        let git_marker = fs::symlink_metadata(root.base().join(".git")).ok();
        let kind = match git_marker {
            Some(marker) if marker.is_dir() => "worktree",
            Some(_) => "linkedOrUnsupported",
            None => "directory",
        };
        let git_files = [".gitignore", ".gitattributes", ".gitmodules"]
            .into_iter()
            .filter(|name| {
                fs::symlink_metadata(root.base().join(name)).is_ok_and(|meta| meta.is_file())
            })
            .collect::<Vec<_>>();
        Ok(Self {
            git_layout: serde_json::json!({"kind": kind, "files": git_files}),
            root,
            additional: None,
            scratch,
            temp,
            assembly,
            write_slot: Arc::new(Semaphore::new(1)),
            #[cfg(windows)]
            team_publication: None,
            #[cfg(windows)]
            team_source: None,
        })
    }

    #[cfg(test)]
    pub fn open(path: &Path, id: &str) -> AppResult<Self> {
        Self::open_prepared(path, id, None, &std::env::temp_dir())
    }

    pub(super) fn open_prepared(
        path: &Path,
        id: &str,
        prior: Option<&Arc<ProjectAssembly>>,
        scratch_parent: &Path,
    ) -> AppResult<Self> {
        let root = Directory::open(path)?;
        root.verify_owner(id)?;
        let mut assembly = root.assembly(prior)?;
        if assembly.writable
            && !root.base().join(".git").exists()
            && ["upfiles", "outputs"]
                .iter()
                .all(|dir| fs::symlink_metadata(root.base().join(dir)).is_ok_and(|m| m.is_dir()))
        {
            Arc::make_mut(&mut assembly).prompt.push_str(
                "\nManaged document project. Save project deliverables in /project/outputs and link outputs/name relative to this project. /project/upfiles is for shared source files. Keep chat uploads private in /upfiles unless the user requests a project copy.",
            );
        }
        Self::with_scratch(root, assembly, scratch_parent)
    }

    pub(super) fn add_directory(&mut self, path: &Path, identity: &str) -> AppResult<()> {
        let extra = Directory::open(path)?;
        let rules = extra.selected_assembly(identity)?;
        if self.root.identity()? == identity {
            return Ok(());
        }
        let assembly = Arc::make_mut(&mut self.assembly);
        assembly.prompt.push_str(&format!(
            "\nAdditional user-selected directory at /external: {}\n{}",
            path.display(),
            rules.prompt
        ));
        self.additional = Some((extra, rules.writable));
        Ok(())
    }

    pub(super) fn has_additional(&self) -> bool {
        self.additional.is_some()
    }

    pub(super) fn writable_mount(&self, mount: &str) -> bool {
        match mount {
            "project" => self.assembly.writable,
            "external" => self
                .additional
                .as_ref()
                .is_some_and(|(_, writable)| *writable),
            _ => false,
        }
    }
    pub(super) fn writable(&self) -> bool {
        self.writable_mount("project") || self.writable_mount("external")
    }

    fn local_root(&self, mount: &str) -> AppResult<&Directory> {
        match mount {
            "project" => Ok(&self.root),
            "external" => self
                .additional
                .as_ref()
                .map(|(root, _)| root)
                .ok_or_else(invalid_directory),
            _ => Err(invalid_directory()),
        }
    }

    pub(super) fn memory_identity(&self) -> AppResult<String> {
        self.root.identity()
    }

    pub fn directory(&self) -> &Path {
        &self.root.path
    }
    pub fn temp_directory(&self) -> &Path {
        &self.scratch.path
    }

    #[cfg(windows)]
    pub(super) fn catalog_digest(
        &self,
        mount: &str,
        name: &str,
        expected: &super::sandbox::DeferredFile,
        budget: &WritebackBudget,
    ) -> AppResult<String> {
        super::task_shell::validate_path(name)?;
        let path = self.local_root(mount)?.path.join(name);
        let dir = Directory::open(path.parent().ok_or_else(invalid_directory)?)?;
        let leaf = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid_directory)?;
        let mut file = dir.open_input(leaf).map_err(|_| invalid_directory())?;
        let actual = catalog_file(&file)?;
        if actual.bytes != expected.bytes
            || (expected.version.starts_with("win:") && expected.version != actual.version)
        {
            return Err(AppErrorDto::new(
                "ai.task_writeback_conflict",
                format!(
                    "写回冲突 /{mount}/{name}：清单版本或长度变化，预期 {} 字节，实际 {} 字节",
                    expected.bytes, actual.bytes
                ),
            ));
        }
        let hash = budget.digest(&mut file)?;
        if !expected.version.starts_with("win:") && expected.version != hash {
            return Err(AppErrorDto::new(
                "ai.task_writeback_conflict",
                format!(
                    "写回冲突 /{mount}/{name}：预期摘要 {}，实际 {hash}",
                    expected.version
                ),
            ));
        }
        Ok(hash)
    }
    #[cfg(windows)]
    pub(super) fn readback_entry(
        &self,
        mount: &str,
        name: &str,
        exact_case: bool,
        budget: &WritebackBudget,
    ) -> AppResult<Option<super::task_writeback::Entry>> {
        use super::task_writeback::Entry;
        super::task_shell::validate_path(name)?;
        let root = self.local_root(mount)?;
        // Validate each existing parent while pinned. A removed ancestor makes all
        // its descendants absent; never traverse a replacement junction for readback.
        let mut pin = None;
        let mut parts = name.split('/').peekable();
        let path = loop {
            let part = parts.next().ok_or_else(invalid_directory)?;
            let parent = pin.as_ref().unwrap_or(root);
            let path = parent.path.join(part);
            if exact_case
                && !crate::infrastructure::platform::windows::ai_project_files::matches_spelling(
                    &path, part,
                )
                .map_err(|_| invalid_directory())?
            {
                return Ok(None);
            }
            if parts.peek().is_none() {
                break path;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => pin = Some(Directory::open(&path)?),
                Ok(meta) if meta.is_file() => return Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                _ => return Err(invalid_directory()),
            }
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(invalid_directory()),
        };
        if meta.is_dir() {
            Directory::open(&path)?;
            Ok(Some(Entry::Directory))
        } else {
            let leaf = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(invalid_directory)?;
            let mut file = pin
                .as_ref()
                .unwrap_or(root)
                .open_input(leaf)
                .map_err(|_| invalid_directory())?;
            catalog_file(&file)?;
            Ok(Some(Entry::File(budget.digest(&mut file)?)))
        }
    }
    pub(super) fn target_bytes(
        &self,
        mount: &str,
        name: &str,
        limit: u64,
    ) -> AppResult<Option<Vec<u8>>> {
        super::task_shell::validate_path(name)?;
        let root = self.local_root(mount)?;
        let (directory, leaf) = match name.rsplit_once('/') {
            Some((parent, leaf)) => {
                let Some(dir) = Directory::open_existing(&root.path.join(parent))? else {
                    return Ok(None);
                };
                (Some(dir), leaf)
            }
            None => (None, name),
        };
        directory.as_ref().unwrap_or(root).read_bytes(leaf, limit)
    }

    pub(super) fn review_directory(
        &self,
        directory: &str,
        offset: usize,
        after: Option<&str>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> AppResult<serde_json::Value> {
        const PAGE_SIZE: usize = 48;
        // Earlier recordings use an offset. New pages use the last displayed name.
        if offset >= 2048 || (after.is_some() && offset != 0) {
            return Err(review_path_error());
        }
        if let Some(name) = after {
            if name.contains('/') {
                return Err(review_path_error());
            }
            check_review_path(name)?;
        }
        let dir;
        let base = if directory.is_empty() {
            &self.root
        } else {
            dir = self.open_review_directory(directory)?;
            &dir
        };
        let listing = fs::read_dir(base.base()).map_err(|_| review_path_error())?;
        let mut entries = std::collections::BTreeSet::new();
        let pending = offset + PAGE_SIZE + 1;
        for entry in listing {
            check_review_cancel(cancel)?;
            let entry = entry.map_err(|_| review_path_error())?;
            let Some(name) = entry.file_name().into_string().ok() else {
                continue;
            };
            if after.is_some_and(|after| name.as_str() <= after) {
                continue;
            }
            let relative = if directory.is_empty() {
                name.clone()
            } else {
                format!("{directory}/{name}")
            };
            let kind = entry.file_type().map_err(|_| review_path_error())?;
            if (kind.is_dir() || kind.is_file()) && check_review_path(&relative).is_ok() {
                entries.insert((name, if kind.is_dir() { "directory" } else { "file" }));
                if entries.len() > pending {
                    entries.pop_last();
                }
            }
        }
        let has_more = entries.len() == pending;
        let entries = entries.into_iter().skip(offset).take(PAGE_SIZE).collect::<Vec<_>>();
        let next_after = has_more.then(|| &entries[PAGE_SIZE - 1].0);
        let next_offset = (has_more && after.is_none() && offset + PAGE_SIZE < 2048).then_some(offset + PAGE_SIZE);
        let entries = entries.iter().map(|(name, kind)| serde_json::json!({ "name": name, "kind": kind })).collect::<Vec<_>>();
        Ok(serde_json::json!({
            "directory": directory, "entries": entries, "nextAfter": next_after, "nextOffset": next_offset,
            "scanLimited": false,
        }))
    }

    pub(super) fn review_file(
        &self,
        path: &str,
        start_line: usize,
        byte_offset: Option<u64>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> AppResult<serde_json::Value> {
        const PAGE_BYTES: usize = 4096;
        const PAGE_LINES: usize = 120;
        check_review_path(path)?;
        if start_line == 0 {
            return Err(review_path_error());
        }
        let dir;
        let (base, name) = if let Some((parent, name)) = path.rsplit_once('/') {
            dir = self.open_review_directory(parent)?;
            (&dir, name)
        } else {
            (&self.root, path)
        };
        let file = base.open_verified_input(name, u64::MAX, true)
            .map_err(|_| review_path_error())?
            .ok_or_else(review_path_error)?;
        let length = file.metadata().map_err(|_| review_path_error())?.len();
        let mut reader = BufReader::new(file);
        let offset = if let Some(offset) = byte_offset {
            if offset > length {
                return Err(review_path_error());
            }
            reader.seek(SeekFrom::Start(offset)).map_err(|_| review_path_error())?
        } else {
            for _ in 1..start_line {
                check_review_cancel(cancel)?;
                if reader.skip_until(b'\n').map_err(|_| review_path_error())? == 0 {
                    break;
                }
            }
            reader.stream_position().map_err(|_| review_path_error())?
        };
        let mut bytes = Vec::with_capacity(PAGE_BYTES + 4);
        reader.take(PAGE_BYTES as u64 + 4).read_to_end(&mut bytes).map_err(|_| review_path_error())?;
        let source = match std::str::from_utf8(&bytes) {
            Ok(source) => source,
            Err(error) if error.error_len().is_none() && offset + (bytes.len() as u64) < length =>
                std::str::from_utf8(&bytes[..error.valid_up_to()]).map_err(|_| review_path_error())?,
            Err(_) => return Err(review_path_error()),
        };
        if source.contains('\0') {
            return Err(review_path_error());
        }
        let limited = &source[..source.floor_char_boundary(source.len().min(PAGE_BYTES))];
        let end = limited.split_inclusive('\n').take(PAGE_LINES).map(str::len).sum::<usize>();
        let text = &limited[..end];
        let next = offset + end as u64;
        let has_more = next < length;
        let next_line = start_line.saturating_add(text.bytes().filter(|&byte| byte == b'\n').count());
        Ok(serde_json::json!({
            "path": path, "firstLine": start_line, "text": text,
            "nextLine": has_more.then_some(next_line), "nextByteOffset": has_more.then_some(next),
            "truncatedLine": has_more && !text.ends_with('\n'),
        }))
    }

    fn open_review_directory(&self, directory: &str) -> AppResult<Directory> {
        check_review_path(directory)?;
        let dir =
            Directory::open(&self.root.path.join(directory)).map_err(|_| review_path_error())?;
        #[cfg(windows)]
        {
            // NTFS short names must not provide aliases for excluded directory names.
            let mut path = self.root.path.clone();
            for part in directory.split('/') {
                path.push(part);
                if !crate::infrastructure::platform::windows::ai_project_files::matches_spelling(
                    &path, part,
                )
                .map_err(|_| review_path_error())?
                {
                    return Err(review_path_error());
                }
            }
        }
        Ok(dir)
    }

    pub(super) fn memory_rules(&self, mount: &str, path: &str) -> AppResult<Option<String>> {
        self.target_bytes(mount, path, super::agent_memory::RULE_FILE_BYTES)?
            .map(|bytes| String::from_utf8(bytes).map_err(|_| invalid_directory()))
            .transpose()
    }

    pub(super) fn memory_path_is_directory(&self, mount: &str, path: &str) -> bool {
        self.local_root(mount).ok().is_some_and(|root| {
            Directory::open_existing(&root.path.join(path)).is_ok_and(|dir| dir.is_some())
        })
    }

    pub(super) fn commit_memory_rules(
        &self,
        source: Option<String>,
        updated: String,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> AppResult<()> {
        #[cfg(windows)]
        {
            write_memory_file(
                &self.root,
                "AGENTS.md",
                source,
                updated.into_bytes(),
                cancellation,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (source, updated, cancellation);
            Err(AppErrorDto::new(
                "ai.agent_memory_unavailable",
                "项目记忆的事务写入需要 Windows 本地目录",
            ))
        }
    }

    #[cfg(windows)]
    fn validate_managed_rules(&self, changes: &[super::task_writeback::Change]) -> AppResult<()> {
        use super::{
            agent_memory::{RULE_FILE_BYTES, managed_rules},
            task_writeback::Entry,
        };
        let rejected = || {
            AppErrorDto::new(
                "ai.agent_memory_read_only",
                "请用记住、更正或忘记更新项目的托管记忆",
            )
        };
        for change in changes {
            let Some((mount, path)) = change
                .path
                .strip_prefix('/')
                .and_then(|path| path.split_once('/'))
            else {
                continue;
            };
            if !path
                .rsplit('/')
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case("AGENTS.md"))
            {
                continue;
            }
            let previous = if matches!(change.before, Some(Entry::File(_))) {
                self.target_bytes(mount, path, RULE_FILE_BYTES)?
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let from = change.moved_from.as_ref().or(change.copied_from.as_ref());
            let incoming;
            let next = if let Some(source) = from {
                let (source_mount, source_path) = source
                    .strip_prefix('/')
                    .and_then(|path| path.split_once('/'))
                    .ok_or_else(rejected)?;
                incoming = self
                    .target_bytes(source_mount, source_path, RULE_FILE_BYTES)?
                    .ok_or_else(rejected)?;
                incoming.as_slice()
            } else {
                change.bytes.as_slice()
            };
            if managed_rules(&previous)? != managed_rules(next)? {
                return Err(rejected());
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn parent_identity(&self, path: &str) -> AppResult<Option<String>> {
        self.open_parent(path)?
            .map(|dir| dir.identity())
            .transpose()
    }

    #[cfg(windows)]
    fn open_parent(&self, path: &str) -> AppResult<Option<Directory>> {
        let (mount, name) = path
            .strip_prefix('/')
            .and_then(|p| p.split_once('/'))
            .ok_or_else(invalid_directory)?;
        super::task_shell::validate_path(name)?;
        let root = self.local_root(mount)?;
        Directory::open_existing(&root.path.join(name)).map_err(|_| {
            AppErrorDto::new(
                "ai.task_writeback_conflict",
                format!("写回冲突 {path}：无法核对父目录身份"),
            )
        })
    }

    pub(super) fn sandbox_snapshot(&self) -> AppResult<super::sandbox::Snapshot> {
        let mut snapshot = super::sandbox::Snapshot::default();
        let mut bytes = 0;
        let mut entries = 0;
        for (mount, root) in self
            .additional
            .iter()
            .map(|(d, _)| ("external", d))
            .chain(std::iter::once(("project", &self.root)))
        {
            Self::snapshot_directory(mount, root, &mut snapshot, &mut bytes, &mut entries)?;
        }
        Ok(snapshot)
    }

    fn snapshot_directory(
        mount: &str,
        root: &Directory,
        snapshot: &mut super::sandbox::Snapshot,
        bytes: &mut usize,
        entries: &mut usize,
    ) -> AppResult<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use std::collections::VecDeque;
        // Read importable packages and their test entry points before spending
        // the bounded initial view on documentation and generated examples.
        let mut packages = VecDeque::from([String::new()]);
        let mut tests = VecDeque::new();
        let mut other = VecDeque::new();
        while let Some(folder) = packages
            .pop_front()
            .or_else(|| tests.pop_front())
            .or_else(|| other.pop_front())
        {
            let dir = Directory::open(&root.path.join(&folder))?;
            let listing = fs::read_dir(dir.base()).map_err(|_| invalid_directory())?;
            for entry in listing {
                *entries += 1;
                if *entries > SNAPSHOT_ENTRY_BUDGET {
                    snapshot.listing_truncated = true;
                    snapshot.partial = true;
                    return Ok(());
                }
                let entry = entry.map_err(|_| invalid_directory())?;
                let Some(leaf) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let relative = if folder.is_empty() {
                    leaf.clone()
                } else {
                    format!("{folder}/{leaf}")
                };
                if super::task_shell::validate_path(&relative).is_err() {
                    continue;
                }
                let kind = entry.file_type().map_err(|_| invalid_directory())?;
                let virtual_path = format!("/{mount}/{relative}");
                let room = snapshot.files.len() + snapshot.layout.len() < 96;
                if kind.is_dir() {
                    if let Ok(_opened) = Directory::open(&root.path.join(&relative)) {
                        #[cfg(windows)]
                        snapshot
                            .directories
                            .insert(virtual_path.clone(), Some(_opened.identity()?));
                        if room {
                            snapshot.layout.insert(virtual_path, 0o755);
                        } else {
                            snapshot.partial = true;
                        }
                        let first = relative.split('/').next().unwrap_or_default();
                        if matches!(first, "tests" | "test") {
                            tests.push_back(relative);
                        } else if matches!(leaf.as_str(), "src" | "lib")
                            || leaf.ends_with(".dist-info")
                            || dir
                                .base()
                                .join(&leaf)
                                .join("__init__.py")
                                .symlink_metadata()
                                .is_ok_and(|m| m.file_type().is_file())
                        {
                            packages.push_back(relative);
                        } else {
                            other.push_back(relative);
                        }
                    }
                } else if kind.is_file() {
                    let meta = entry.metadata().map_err(|_| invalid_directory())?;
                    if room
                        && meta.len() <= 256 * 1024
                        && meta.len() <= (768 * 1024 - *bytes) as u64
                        && let Ok(Some(data)) = dir.read_bytes(&leaf, 256 * 1024)
                        && *bytes + data.len() <= 768 * 1024
                    {
                        *bytes += data.len();
                        snapshot.files.insert(virtual_path, STANDARD.encode(data));
                    } else {
                        snapshot.partial = true;
                        #[cfg(windows)]
                        if let Ok(file) = dir.open_input(&leaf)
                            && let Ok(info) = catalog_file(&file)
                        {
                            snapshot.catalog.insert(virtual_path, info);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn finish(self: Arc<Self>, slots: Arc<Semaphore>) -> AppResult<()> {
        // A cancelled worker may still own an already dispatched blocking write.
        // Wait for its file handle before closing and removing the scratch directory.
        let _finished = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            self.write_slot.clone().acquire_owned(),
        )
        .await
        .map_err(|_| cleanup_failed())?
        .map_err(|_| cleanup_failed())?;
        blocking(slots, move || {
            let run = Arc::try_unwrap(self).map_err(|_| cleanup_failed())?;
            drop(run.scratch);
            run.temp.close().map_err(|_| cleanup_failed())
        })
        .await
    }
}

fn review_path_error() -> AppErrorDto {
    AppErrorDto::new(
        "ai.security_review_path_invalid",
        "请使用当前项目内可读取的目录或不超过 1 MiB 的 UTF-8 文件",
    )
}

pub(super) fn check_review_path(path: &str) -> AppResult<()> {
    super::task_shell::validate_path(path).map_err(|_| review_path_error())?;
    for part in path.split('/') {
        let part = part.to_ascii_lowercase();
        if matches!(
            part.as_str(),
            ".git" | ".env" | ".ssh" | "node_modules" | ".venv" | "id_rsa" | "id_ed25519"
        ) || part.starts_with(".env.")
            && !matches!(part.as_str(), ".env.example" | ".env.sample")
            || [".pem", ".key", ".p12", ".pfx"]
                .iter()
                .any(|extension| part.ends_with(extension))
        {
            return Err(review_path_error());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn stale_file() -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_writeback_conflict",
        "清单中的文件已变化，请重新读取目录",
    )
}
#[cfg(windows)]
fn catalog_file(file: &File) -> AppResult<super::sandbox::DeferredFile> {
    use crate::infrastructure::platform::windows::ai_project_files::{
        directory_identity, single_link,
    };
    use std::os::windows::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| invalid_directory())?;
    if !meta.is_file() || !single_link(file).map_err(|_| invalid_directory())? {
        return Err(invalid_directory());
    }
    Ok(super::sandbox::DeferredFile {
        bytes: meta.len(),
        version: format!(
            "{}:{}",
            directory_identity(file).map_err(|_| invalid_directory())?,
            meta.last_write_time()
        ),
    })
}
fn cleanup_failed() -> AppErrorDto {
    AppErrorDto::new("ai.agent_cleanup_failed", "无法清理项目临时目录")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_pages_reach_the_end_of_a_large_directory_and_utf8_file() {
        let root = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let binding = Selection::open_project(root.path()).unwrap();
        let project = ProjectRun::open_selected(root.path(), &binding.identity, scratch.path()).unwrap();
        for index in 0..2057 {
            fs::write(root.path().join(format!("entry-{index:04}.txt")), b"").unwrap();
        }
        let body = "中文".repeat(180_000) + "完";
        fs::write(root.path().join("report.txt"), &body).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let mut after: Option<String> = None;
        let mut paths = Vec::new();
        loop {
            let page = project.review_directory("", 0, after.as_deref(), &cancel).unwrap();
            paths.extend(page["entries"].as_array().unwrap().iter().map(|item| {
                item["name"].as_str().unwrap().to_owned()
            }));
            after = page["nextAfter"].as_str().map(str::to_owned);
            if after.is_none() {
                break;
            }
        }
        assert_eq!(paths.len(), 2058);
        assert_eq!(paths[2056], "entry-2056.txt");
        assert_eq!(paths.last().unwrap(), "report.txt");

        let mut offset = None;
        let mut restored = String::new();
        loop {
            let page = project.review_file("report.txt", 1, offset, &cancel).unwrap();
            restored.push_str(page["text"].as_str().unwrap());
            offset = page["nextByteOffset"].as_u64();
            if offset.is_none() {
                break;
            }
        }
        assert_eq!(restored, body);
        assert!(restored.len() > 1024 * 1024);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a WSL test parent"]
    fn wsl_project_roundtrip() {
        let parent = std::env::var_os("TOOLBOX_TEST_WSL_PARENT").expect("WSL test parent");
        let dir = tempfile::tempdir_in(parent).unwrap();
        let root = dir.path();
        let created = NewProject::create(root, "NewProject".into(), "test").unwrap();
        ProjectRun::prepare(created.path(), "test").unwrap();
        created.rollback();
        if let Some(links) = std::env::var_os("TOOLBOX_TEST_WSL_LINKS") {
            let links = PathBuf::from(links);
            assert!(Directory::open(&links.join("link")).is_err());
            assert!(Directory::open(&links.join("normal")).is_ok());
            assert!(
                Directory::open(&links)
                    .unwrap()
                    .read_input("hard", 64)
                    .is_err()
            );
        }
        fs::write(root.join("AGENTS.md"), "test rules").unwrap();
        fs::write(root.join("sample.txt"), "hello").unwrap();
        let binding = Selection::open_project(root).unwrap();
        assert!(!browse_only(root));
        assert!(ProjectRun::prepare_selected(root, "wrong").is_err());
        ProjectRun::prepare_selected(root, &binding.identity).unwrap();
        let run =
            ProjectRun::open_selected(root, &binding.identity, &std::env::temp_dir()).unwrap();
        assert!(
            run.sandbox_snapshot()
                .unwrap()
                .files
                .contains_key("/project/sample.txt")
        );

        use super::super::task_writeback::{Change, Entry};
        use sha2::{Digest, Sha256};
        let budget = WritebackBudget::new(Default::default());
        let hash = |bytes: &[u8]| Entry::File(format!("{:x}", Sha256::digest(bytes)));
        let edit = Change {
            path: "/project/sample.txt".into(),
            before: Some(hash(b"hello")),
            after: Some(hash(b"new")),
            bytes: b"new".to_vec(),
            moved_from: None,
            copied_from: None,
        };
        let folder = Change {
            path: "/project/src".into(),
            before: None,
            after: Some(Entry::Directory),
            bytes: vec![],
            ..edit.clone()
        };
        let create = Change {
            path: "/project/src/main.rs".into(),
            before: None,
            ..edit.clone()
        };
        let bad = Change {
            after: Some(hash(b"bad")),
            ..create.clone()
        };
        assert!(
            run.commit_project_files(&[edit.clone(), folder.clone(), bad], &budget)
                .is_err()
        );
        assert_eq!(fs::read(root.join("sample.txt")).unwrap(), b"hello");
        assert!(!root.join("src").exists());
        run.commit_project_files(&[edit.clone(), folder, create.clone()], &budget)
            .unwrap();
        assert_eq!(fs::read(root.join("sample.txt")).unwrap(), b"new");
        assert_eq!(fs::read(root.join("src/main.rs")).unwrap(), b"new");
        assert!(run.commit_project_files(&[edit], &budget).is_err());
        let delete = Change {
            before: create.after.clone(),
            after: None,
            ..create.clone()
        };
        let moved = Change {
            path: "/project/main.rs".into(),
            moved_from: Some(create.path.clone()),
            bytes: vec![],
            ..create
        };
        run.commit_project_files(&[delete, moved], &budget).unwrap();
        assert_eq!(fs::read(root.join("main.rs")).unwrap(), b"new");
        assert!(!root.join("src/main.rs").exists());
    }

    #[test]
    fn selected_project_rules_have_the_same_read_budget_with_or_without_a_marker() {
        let parent = tempfile::tempdir().unwrap();
        let marked = NewProject::create(parent.path(), "marked".into(), "id").unwrap();
        let plain = parent.path().join("plain");
        fs::create_dir(&plain).unwrap();
        let tail = "\n- Keep the final project rule.\n";
        for size in [8192, 8193] {
            let rules = "# Project rules\n".to_owned();
            let rules = rules.clone() + &"x".repeat(size - rules.len() - tail.len()) + tail;
            for root in [marked.path(), plain.as_path()] {
                fs::write(root.join("AGENTS.md"), &rules).unwrap();
                let binding = Selection::open_project(root).unwrap();
                let project = ProjectRun::prepare_selected(root, &binding.identity).unwrap();
                assert!(project.prompt.ends_with(&rules));
            }
        }
    }

    #[test]
    fn project_preflight_rechecks_changed_policy_and_rejects_linked_config() {
        let parent = tempfile::tempdir().unwrap();
        let project = NewProject::create(parent.path(), "work".into(), "id").unwrap();
        let root_path = project.path().to_owned();
        drop(project);
        let path = root_path.as_path();
        let cached = ProjectRun::prepare(path, "id").unwrap();
        assert_eq!(fs::read_dir(path).unwrap().count(), 1);
        let config = path.join("config.toml");
        fs::write(&config, "version=1\n[policy]\nallow_file_creation=false").unwrap();
        let run = ProjectRun::open_prepared(path, "id", Some(&cached), parent.path()).unwrap();
        assert!(!run.assembly.writable);
        drop(run);
        fs::hard_link(&config, parent.path().join("linked.toml")).unwrap();
        assert!(ProjectRun::prepare(path, "id").is_err());
    }

    #[test]
    fn project_creation_is_exclusive_and_confined() {
        let parent = tempfile::tempdir().unwrap();
        for invalid in [
            "",
            "../escape",
            "a/b",
            "a\\b",
            "CON.txt",
            "x:stream",
            "COM¹.tmp",
            ".toolbox-project",
            "trailing.",
        ] {
            assert!(
                NewProject::create(parent.path(), invalid.into(), "a").is_err(),
                "{invalid}"
            );
        }
        let project = NewProject::create(parent.path(), "资料".into(), "a").unwrap();
        assert!(project.path().join("upfiles").is_dir());
        assert!(project.path().join("outputs").is_dir());
        let failed = NewProject::create(parent.path(), "rollback".into(), "c").unwrap();
        failed.rollback();
        assert!(!parent.path().join("rollback").exists());
        assert!(NewProject::create(parent.path(), "资料".into(), "b").is_err());
        assert!(NewProject::create(project.path(), "nested".into(), "b").is_err());
        assert!(ProjectRun::open(project.path(), "other").is_err());
        let run = ProjectRun::open(project.path(), "a").unwrap();
        let scratch = run.temp_directory().to_owned();
        fs::write(project.path().join("说明.md"), "本地输出").unwrap();
        assert!(
            run.sandbox_snapshot()
                .unwrap()
                .files
                .contains_key("/project/说明.md")
        );
        drop(run);
        assert!(!scratch.exists());
    }

    #[cfg(windows)]
    #[test]
    fn project_rejects_junction_parents_and_existing_hard_links() {
        let parent = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let alias = parent.path().join("alias");
        assert!(
            std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/j"])
                .arg(&alias)
                .arg(outside.path())
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(NewProject::create(&alias, "escape".into(), "id").is_err());
        assert!(!outside.path().join("escape").exists());
        let project = NewProject::create(parent.path(), "project".into(), "id").unwrap();
        let path = project.path().to_owned();
        drop(project);
        let original = outside.path().join("keep");
        fs::write(&original, b"unchanged").unwrap();
        fs::hard_link(&original, path.join("out")).unwrap();
        let run = ProjectRun::open(&path, "id").unwrap();
        assert!(fs::rename(&path, parent.path().join("swapped")).is_err());
        assert!(
            !run.sandbox_snapshot()
                .unwrap()
                .files
                .contains_key("/project/out")
        );
        assert_eq!(fs::read(original).unwrap(), b"unchanged");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn project_rejects_linked_ancestors_and_existing_output_links() {
        use std::os::unix::fs::symlink;
        let parent = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let alias = parent.path().join("alias");
        symlink(outside.path(), &alias).unwrap();
        assert!(NewProject::create(&alias, "escape".into(), "id").is_err());
        let project = NewProject::create(parent.path(), "project".into(), "id").unwrap();
        let run = ProjectRun::open(project.path(), "id").unwrap();
        symlink(outside.path().join("target"), project.path().join("out")).unwrap();
        assert!(
            !run.sandbox_snapshot()
                .unwrap()
                .files
                .contains_key("/project/out")
        );
        assert!(!outside.path().join("target").exists());
    }
}
