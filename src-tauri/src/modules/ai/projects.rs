//! Local project directories selected by the user. Project tool calls can create
//! new text files, but never reopen existing files, follow links or launch plugins.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::project_startup::ProjectAssembly;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::mcp_plugins::{AgentMcpTool, McpToolReply};

const MARKER: &str = ".toolbox-project";
const WRITE_TOOL: &str = "mcp__project_write_file";

fn invalid_directory() -> AppErrorDto {
    AppErrorDto::new(
        "ai.project_directory_invalid",
        "请选择可访问的普通本地目录，项目目录及其上级不能包含链接",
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

fn validate_leaf(name: &str) -> AppResult<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
        })
    });
    if name.is_empty()
        || name.encode_utf16().count() > 160
        || name.ends_with(['.', ' '])
        || name == "."
        || name == ".."
        || name.eq_ignore_ascii_case(MARKER)
        || reserved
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
                crate::infrastructure::platform::windows::ai_project_files::lock_directory(path)
                    .map_err(|_| invalid_directory())?;
            Ok(Self {
                path,
                _ancestors: handles,
            })
        }
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{Mode, OFlags, openat};
            let mut handle = File::open("/").map_err(|_| invalid_directory())?;
            for c in path.components() {
                if let std::path::Component::Normal(name) = c {
                    handle = File::from(
                        openat(
                            &handle,
                            name,
                            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                            Mode::empty(),
                        )
                        .map_err(|_| invalid_directory())?,
                    );
                }
            }
            Ok(Self {
                path: path.to_owned(),
                handle,
            })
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
        let invalid = || {
            AppErrorDto::new(
                "ai.project_config_invalid",
                "项目配置或规则文件不可读取、格式无效或超出大小限制",
            )
        };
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
        let mut text = String::new();
        file.take(limit + 1)
            .read_to_string(&mut text)
            .map_err(|_| invalid())?;
        if text.len() as u64 > limit {
            return Err(invalid());
        }
        Ok(Some(text))
    }

    fn assembly(&self, prior: Option<&Arc<ProjectAssembly>>) -> AppResult<Arc<ProjectAssembly>> {
        ProjectAssembly::prepare(
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(invalid_directory)?,
            self.read_input("config.toml", 8192)?,
            self.read_input("AGENTS.md", 8192)?,
            prior,
        )
    }

    fn identity(&self) -> AppResult<String> {
        #[cfg(windows)]
        {
            let file = self._ancestors.last().ok_or_else(invalid_directory)?;
            crate::infrastructure::platform::windows::ai_project_files::directory_identity(file)
                .map_err(|_| invalid_directory())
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
        let name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid_directory)?;
        let git =
            fs::symlink_metadata(self.base().join(".git")).is_ok_and(|m| m.is_file() || m.is_dir());
        ProjectAssembly::selected(name, git, self.read_input("AGENTS.md", 64 * 1024)?)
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
        let directory = Directory::open(path)?;
        let identity = directory.identity()?;
        let marker = directory.read_input(MARKER, 64)?;
        let path = directory
            .path
            .to_str()
            .ok_or_else(invalid_directory)?
            .to_owned();
        let name = directory
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid_directory)?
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
        fs::create_dir(&root).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                AppErrorDto::new(
                    "ai.project_directory_exists",
                    "目标目录已存在，请更改名称或父目录",
                )
            } else {
                AppErrorDto::new(
                    "ai.project_create_failed",
                    "无法创建项目目录，请检查写入权限",
                )
            }
        })?;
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
        let project = Self { parent, root: dir };
        if marker.write_all(id.as_bytes()).is_err() {
            drop(marker);
            project.rollback();
            return Err(invalid_directory());
        }
        Ok(project)
    }

    pub fn path(&self) -> &Path {
        &self.root.path
    }
    pub fn rollback(self) {
        let file_name = self.root.path.file_name();
        let directory = file_name.map(|name| self.parent.base().join(name));
        let _ = fs::remove_file(self.root.base().join(MARKER));
        drop(self.root);
        if let Some(directory) = directory {
            let _ = fs::remove_dir(directory);
        }
    }
}

pub(crate) struct ProjectRun {
    pub(super) assembly: Arc<ProjectAssembly>,
    // Drop the scratch handle before TempDir cleans up, while root is still held.
    scratch: Directory,
    temp: tempfile::TempDir,
    write_slot: Arc<Semaphore>,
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
        fs::create_dir_all(scratch_parent).map_err(|_| invalid_directory())?;
        let temp = tempfile::Builder::new()
            .prefix("task-")
            .tempdir_in(scratch_parent)
            .map_err(|_| invalid_directory())?;
        let scratch = Directory::open(temp.path())?;
        Ok(Self {
            root,
            scratch,
            temp,
            assembly,
            write_slot: Arc::new(Semaphore::new(1)),
        })
    }

    #[cfg(test)]
    pub fn open(path: &Path, id: &str) -> AppResult<Self> {
        Self::open_prepared(path, id, None)
    }

    pub(super) fn open_prepared(
        path: &Path,
        id: &str,
        prior: Option<&Arc<ProjectAssembly>>,
    ) -> AppResult<Self> {
        let root = Directory::open(path)?;
        root.verify_owner(id)?;
        let assembly = root.assembly(prior)?;
        let temp = tempfile::Builder::new()
            .prefix(".agent-")
            .tempdir_in(root.base())
            .map_err(|_| invalid_directory())?;
        let scratch = Directory::open(
            &root
                .path
                .join(temp.path().file_name().ok_or_else(invalid_directory)?),
        )?;
        Ok(Self {
            assembly,
            root,
            scratch,
            temp,
            write_slot: Arc::new(Semaphore::new(1)),
        })
    }

    pub fn directory(&self) -> &Path {
        &self.root.path
    }
    pub fn temp_directory(&self) -> &Path {
        &self.scratch.path
    }

    pub fn tool() -> AgentMcpTool {
        AgentMcpTool {
            name: WRITE_TOOL.into(),
            description: "Create a new UTF-8 text file in this project's directory. Supply one file name without a path. Set temporary for scratch files removed at turn end. Existing files are preserved.".into(),
            input_schema: serde_json::json!({"type":"object","properties":{"name":{"type":"string"},"content":{"type":"string"},"temporary":{"type":"boolean"}},"required":["name","content"],"additionalProperties":false}),
        }
    }

    pub async fn call(
        self: &Arc<Self>,
        name: String,
        arguments: serde_json::Value,
        slots: Arc<Semaphore>,
    ) -> AppResult<McpToolReply> {
        let writing = self
            .write_slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ai.agent_busy", "项目正在写入文件"))?;
        let run = self.clone();
        blocking(slots, move || {
            let result = run.write(&name, arguments);
            drop(run);
            drop(writing);
            result
        })
        .await
    }

    pub async fn finish(self: Arc<Self>, slots: Arc<Semaphore>) -> AppResult<()> {
        // A cancelled worker may still own an already dispatched blocking write.
        // Wait for its file handle before closing and removing the scratch directory.
        let _finished = tokio::time::timeout(
            std::time::Duration::from_secs(2),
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

    pub fn write(&self, tool: &str, arguments: serde_json::Value) -> AppResult<McpToolReply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            name: String,
            content: String,
            #[serde(default)]
            temporary: bool,
        }
        if tool != WRITE_TOOL || self.assembly.tools.is_empty() {
            return Err(AppErrorDto::new(
                "ai.agent_tool_not_allowed",
                "该工具未获项目授权",
            ));
        }
        let input: Input = serde_json::from_value(arguments)
            .map_err(|_| AppErrorDto::new("ai.agent_tool_arguments_invalid", "项目文件参数无效"))?;
        validate_leaf(&input.name)?;
        if ["config.toml", "AGENTS.md"]
            .iter()
            .any(|reserved| input.name.eq_ignore_ascii_case(reserved))
        {
            return Err(AppErrorDto::new(
                "ai.project_invalid_name",
                "启动配置和项目规则由用户管理",
            ));
        }
        if input.content.len() > 16 * 1024 {
            return Err(AppErrorDto::new(
                "ai.agent_tool_arguments_invalid",
                "文件内容超过单次工具调用上限",
            ));
        }
        let base = if input.temporary {
            &self.scratch
        } else {
            &self.root
        };
        let path = base.base().join(&input.name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    AppErrorDto::new("ai.project_file_exists", "文件已存在")
                } else {
                    AppErrorDto::new("ai.project_write_failed", "无法创建项目文件")
                }
            })?;
        if file.write_all(input.content.as_bytes()).is_err() {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(AppErrorDto::new(
                "ai.project_write_failed",
                "无法写入项目文件",
            ));
        }
        Ok(McpToolReply {
            output: input.name,
            is_error: false,
        })
    }
}

fn cleanup_failed() -> AppErrorDto {
    AppErrorDto::new("ai.agent_cleanup_failed", "无法清理项目临时目录")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        let run = ProjectRun::open_prepared(path, "id", Some(&cached)).unwrap();
        assert!(run.assembly.tools.is_empty());
        assert!(
            run.write(WRITE_TOOL, json!({"name":"forbidden.txt","content":"x"}))
                .is_err()
        );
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
        assert!(NewProject::create(parent.path(), "资料".into(), "b").is_err());
        assert!(NewProject::create(project.path(), "nested".into(), "b").is_err());
        assert!(ProjectRun::open(project.path(), "other").is_err());
        let run = ProjectRun::open(project.path(), "a").unwrap();
        for invalid in [
            "../escape",
            "x/y",
            "d:\\other",
            ".toolbox-project",
            "NUL",
            "CONFIG.toml",
            "agents.MD",
        ] {
            assert!(
                run.write(WRITE_TOOL, json!({"name":invalid,"content":"x"}))
                    .is_err()
            );
        }
        assert!(
            run.write("unregistered", json!({"name":"x","content":"x"}))
                .is_err()
        );
        let output = json!({"name":"说明.md","content":"本地输出"});
        run.write(WRITE_TOOL, output.clone()).unwrap();
        assert!(run.write(WRITE_TOOL, output).is_err());
        let scratch = run.temp_directory().to_owned();
        run.write(
            WRITE_TOOL,
            json!({"name":"work","content":"tmp","temporary":true}),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(scratch.join("work")).unwrap(), "tmp");
        drop(run);
        assert!(!scratch.exists());
        assert_eq!(
            fs::read_to_string(project.path().join("说明.md")).unwrap(),
            "本地输出"
        );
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
            run.write(WRITE_TOOL, json!({"name":"out","content":"x"}))
                .is_err()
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
            run.write(WRITE_TOOL, json!({"name":"out","content":"x"}))
                .is_err()
        );
        assert!(!outside.path().join("target").exists());
    }
}
