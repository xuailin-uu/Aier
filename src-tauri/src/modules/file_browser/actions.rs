use super::*;
use crate::contracts::{FileEntryAction, FileSearchRequest, FileSearchResponse, FileSearchResult};
use crate::tasks::{TaskRegistry, TaskState};
use tokio::sync::Semaphore;

static MUTATION: Semaphore = Semaphore::const_new(1);
const ENTRY_LIMIT: usize = 100_000;

pub(crate) struct Operation {
    pub(super) cancel: CancellationToken,
    pub(super) deadline: Instant,
}

impl Operation {
    pub(crate) fn check(&self) -> AppResult<()> {
        if self.cancel.is_cancelled() {
            return Err(AppErrorDto::new(
                "file.operation_cancelled",
                "文件操作已取消",
            ));
        }
        if Instant::now() >= self.deadline {
            return Err(AppErrorDto::new(
                "file.operation_timeout",
                "文件操作超时，请缩小目录范围",
            ));
        }
        Ok(())
    }
}

async fn worker<T: Send + 'static>(
    name: &'static str,
    seconds: u64,
    tasks: TaskRegistry,
    slots: Arc<Semaphore>,
    work: impl FnOnce(&Operation) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let task = tasks.register("file-manager", name);
    let op = Operation {
        cancel: task.cancellation.clone(),
        deadline: Instant::now() + Duration::from_secs(seconds),
    };
    tasks.set_state(&task.id, TaskState::Running);
    let result = async {
        let permit = slots
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            op.check()?;
            work(&op)
        })
        .await
        .map_err(|_| AppErrorDto::new("file.worker_failed", "文件操作中断"))?
    }
    .await;
    tasks.set_state(
        &task.id,
        if task.cancellation.is_cancelled() {
            TaskState::Cancelled
        } else if result.is_ok() {
            TaskState::Completed
        } else {
            TaskState::Failed
        },
    );
    tasks.remove(&task.id);
    result
}

impl FileBrowserService {
    fn manager_target(
        &self,
        entry_ref: &str,
        allow_wsl_root: bool,
    ) -> AppResult<(PathBuf, DirectoryScopeState)> {
        let (handle, scope) = self.resolve(entry_ref)?;
        if !scope.session_id.starts_with("file-manager:") {
            return Err(AppErrorDto::new(
                "file.scope_invalid",
                "仅支持文件管理器内的项目",
            ));
        }
        let path = validate_in_scope(
            &scope,
            &handle.path,
            allow_wsl_root && scope.provider == FileProviderKind::Wsl,
        )?;
        Ok((path, scope))
    }

    fn action_target(&self, entry_ref: &str) -> AppResult<(PathBuf, DirectoryScopeState)> {
        self.manager_target(entry_ref, false)
    }

    pub(crate) fn action_path(&self, entry_ref: &str) -> AppResult<PathBuf> {
        self.action_target(entry_ref).map(|(path, _)| path)
    }

    pub(crate) async fn run_entry_action<R: tauri::Runtime>(
        &self,
        window: &tauri::Window<R>,
        entry_ref: String,
        action: FileEntryAction,
        tasks: TaskRegistry,
        slots: Arc<Semaphore>,
    ) -> AppResult<()> {
        let files = self.clone();
        let permit = MUTATION.try_acquire().map_err(|_| {
            AppErrorDto::new("file.action_busy", "仍有文件操作正在进行，请稍后再试")
        })?;
        let destination = if matches!(
            action,
            FileEntryAction::Extract {
                choose_directory: true
            }
        ) {
            use tauri_plugin_dialog::DialogExt;
            let (tx, rx) = tokio::sync::oneshot::channel();
            window
                .dialog()
                .file()
                .set_parent(window)
                .set_title("选择解压目录")
                .pick_folder(move |path| {
                    let _ = tx.send(path);
                });
            let selected = rx
                .await
                .map_err(|_| AppErrorDto::new("file.picker_failed", "无法选择目录"))?
                .ok_or_else(|| AppErrorDto::new("file.picker_cancelled", "已取消选择"))?;
            Some(
                selected
                    .into_path()
                    .map_err(|_| AppErrorDto::new("file.invalid_parent", "请选择文件夹"))?,
            )
        } else {
            None
        };
        worker("entry-action", 300, tasks, slots, move |op| {
            let _permit = permit;
            files.apply_action(&entry_ref, action, destination.as_deref(), op)
        })
        .await
    }

    fn apply_action(
        &self,
        entry_ref: &str,
        action: FileEntryAction,
        destination: Option<&Path>,
        op: &Operation,
    ) -> AppResult<()> {
        let (path, scope) = self.action_target(entry_ref)?;
        match action {
            FileEntryAction::DeletePermanently {
                confirmed,
                display_path,
                is_directory,
            } => {
                if !confirmed || path != Path::new(&display_path) || path.is_dir() != is_directory {
                    return Err(AppErrorDto::new(
                        "file.delete_confirmation",
                        "请重新确认要永久删除的项目",
                    ));
                }
                if is_directory {
                    walk(&path, &scope, op, true, |_, _| Ok(true))?;
                }
                op.check()?;
                // Re-check after traversal. No fallback to removing an unvalidated path.
                let (current, metadata) = validate_in_scope_with_metadata(&scope, &path, false)?;
                if current != path || metadata.is_dir() != is_directory {
                    return Err(AppErrorDto::new("file.changed", "项目已变化，请刷新后再试"));
                }
                if is_directory {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                }
                .app_error(
                    "file.delete_failed",
                    "无法永久删除项目，请检查权限和占用情况",
                )?;
                self.remove_entry(entry_ref);
                Ok(())
            }
            FileEntryAction::Extract { choose_directory } => {
                if choose_directory != destination.is_some() {
                    return Err(AppErrorDto::new("file.invalid_action", "未选择解压位置"));
                }
                extract(&path, destination, &scope, op)
            }
            _ if !path.is_dir() => Err(AppErrorDto::new("file.not_directory", "仅支持目录")),
            #[cfg(windows)]
            FileEntryAction::Archive { format } => {
                walk(&path, &scope, op, true, |_, _| Ok(true))?;
                crate::infrastructure::platform::windows::file_actions::archive(&path, format, op)
            }
            #[cfg(windows)]
            FileEntryAction::OpenTerminal { shell } => {
                crate::infrastructure::platform::windows::file_actions::open_terminal(&path, shell)
            }
            #[cfg(not(windows))]
            _ => Err(AppErrorDto::new(
                "platform.windows_required",
                "此操作仅支持 Windows",
            )),
        }
    }

    pub(crate) async fn search_folder(
        &self,
        entry_ref: String,
        request: Option<FileSearchRequest>,
        tasks: TaskRegistry,
        slots: Arc<Semaphore>,
    ) -> AppResult<Option<FileSearchResponse>> {
        let token = {
            let mut current = self.folder_search.lock();
            current.cancel();
            *current = CancellationToken::new();
            current.clone()
        };
        let Some(request) = request else {
            return Ok(None);
        };
        let files = self.clone();
        worker("folder-search", 20, tasks, slots, move |op| {
            let (path, scope) = files.manager_target(&entry_ref, true)?;
            find(&path, &scope, op, &token, request).map(Some)
        })
        .await
    }
}

// A folder operation sees only the selected subtree. For destructive operations
// and external archivers refuse an incomplete traversal, including junctions.
fn extract(
    path: &Path,
    destination: Option<&Path>,
    scope: &DirectoryScopeState,
    op: &Operation,
) -> AppResult<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let suffix = [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".zip", ".rar", ".7z", ".tar", ".tgz", ".gz", ".bz2",
        ".xz",
    ]
    .into_iter()
    .find(|suffix| lower.ends_with(suffix) && name.len() > suffix.len() && path.is_file())
    .ok_or_else(|| AppErrorDto::new("file.invalid_archive", "请选择支持的压缩包"))?;
    let stem = &name[..name.len() - suffix.len()];
    validate_name(stem)?;
    let parent = destination
        .or_else(|| path.parent())
        .ok_or_else(|| AppErrorDto::new("file.invalid_parent", "无效的解压目录"))?;
    let root = validate_existing_directory(parent)?;
    if root != parent
        || parent
            .ancestors()
            .any(|dir| fs::symlink_metadata(dir).map_or(true, |m| is_reparse_point(&m)))
    {
        return Err(AppErrorDto::new(
            "file.invalid_parent",
            "请选择没有链接的普通目录",
        ));
    }
    let target = root.join(stem);
    ensure_not_recovery_area(scope, &target)?;
    op.check()?;
    if target
        .try_exists()
        .app_error("file.archive_access", "无法检查解压目标")?
    {
        return Err(AppErrorDto::new(
            "file.conflict",
            "同名文件或文件夹已存在，请更换解压路径",
        ));
    }
    #[cfg(windows)]
    return crate::infrastructure::platform::windows::file_actions::extract(path, &target, op);
    #[cfg(not(windows))]
    Err(AppErrorDto::new(
        "platform.windows_required",
        "仅支持 Windows 解压",
    ))
}

fn walk(
    root: &Path,
    scope: &DirectoryScopeState,
    op: &Operation,
    strict: bool,
    mut visit: impl FnMut(&Path, &fs::Metadata) -> AppResult<bool>,
) -> AppResult<()> {
    let mut pending = vec![root.to_path_buf()];
    let mut count = 0;
    while let Some(path) = pending.pop() {
        op.check()?;
        if scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("file.operation_cancelled", "目录已关闭"));
        }
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(_) if !strict && path != root => continue,
            Err(_) => return Err(AppErrorDto::new("file.read_failed", "无法读取文件夹")),
        };
        for entry in entries {
            op.check()?;
            count += 1;
            if count > ENTRY_LIMIT {
                return Err(AppErrorDto::new(
                    "file.scan_limit",
                    "子项目超过 100,000 项，请缩小目录范围",
                ));
            }
            let (child, metadata) = match entry.and_then(|item| Ok((item.path(), item.metadata()?)))
            {
                Ok(pair) => pair,
                Err(_) if !strict => continue,
                Err(_) => {
                    return Err(AppErrorDto::new(
                        "file.metadata_failed",
                        "无法读取子项目属性",
                    ));
                }
            };
            ensure_lexically_within(root, &child)?;
            if is_reparse_point(&metadata) || is_recovery_area(scope, &child) {
                if strict {
                    return Err(AppErrorDto::new(
                        "file.unsafe_descendant",
                        "目录包含链接或受保护的恢复区，已停止操作",
                    ));
                }
                continue;
            }
            if !visit(&child, &metadata)? {
                return Ok(());
            }
            if metadata.is_dir() {
                pending.push(child);
            }
        }
    }
    Ok(())
}

fn find(
    path: &Path,
    scope: &DirectoryScopeState,
    op: &Operation,
    token: &CancellationToken,
    request: FileSearchRequest,
) -> AppResult<FileSearchResponse> {
    let started = Instant::now();
    let term = request.query.trim();
    if (term.is_empty() && request.file_type.is_none())
        || term.len() > 1024
        || !(1..=256).contains(&request.limit)
        || request.offset >= 10240
        || !request.drive_ids.is_empty()
    {
        return Err(AppErrorDto::new(
            "file.search_invalid",
            "搜索词、范围或分页参数无效",
        ));
    }
    let pattern = if request.regex {
        term.to_owned()
    } else {
        regex::escape(term)
    };
    let matcher = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!request.match_case)
        .size_limit(1 << 20)
        .build()
        .map_err(|_| AppErrorDto::new("file.search_regex", "正则表达式无效或过于复杂"))?;
    let filter = request
        .file_type
        .as_ref()
        .map(crate::modules::file_search::file_extensions);
    #[cfg(windows)]
    if scope.provider == FileProviderKind::Wsl && path == scope.root {
        return super::wsl_search::search(scope, op, token, &request, &matcher, filter);
    }
    let mut items = Vec::new();
    let mut total = 0;
    let drive_id = scope.session_id.trim_start_matches("file-manager:");
    walk(path, scope, op, false, |file, meta| {
        if token.is_cancelled() {
            return Err(AppErrorDto::new(
                "file.operation_cancelled",
                "已取消旧的搜索",
            ));
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if !matcher.is_match(&name) {
            return Ok(true);
        }
        if let Some(allowed) = filter {
            let ext = file.extension().and_then(OsStr::to_str).unwrap_or_default();
            if meta.is_dir() || !allowed.split(';').any(|a| a.eq_ignore_ascii_case(ext)) {
                return Ok(true);
            }
        }
        total += 1;
        if total > request.offset && items.len() < usize::from(request.limit) {
            items.push(FileSearchResult {
                drive_id: drive_id.to_owned(),
                name: name.into_owned(),
                display_path: file.to_string_lossy().into_owned(),
                parent_path: file.parent().unwrap_or(path).to_string_lossy().into_owned(),
                is_directory: meta.is_dir(),
                is_symlink: false,
                size_bytes: (!meta.is_dir()).then_some(meta.len() as i64),
                modified_at: meta.modified().ok().map(system_time_to_string),
            });
        }
        Ok(true)
    })?;
    Ok(FileSearchResponse {
        request_id: uuid::Uuid::new_v4().to_string(),
        partial: false,
        total_count: total,
        offset: request.offset,
        has_more: request.offset + (items.len() as u64) < total,
        items,
        elapsed_ms: elapsed_millis(started) as i64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{FileArchiveFormat, FileSearchType};

    #[test]
    fn extraction_rejects_invalid_names_and_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let scope = DirectoryScopeState {
            session_id: "file-manager:test".into(),
            root: dir.path().into(),
            recovery_base: dir.path().into(),
            provider: FileProviderKind::Windows,
            cancellation: CancellationToken::new(),
        };
        let op = Operation {
            cancel: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_secs(30),
        };
        for (name, code) in [
            ("readme.txt", "file.invalid_archive"),
            ("...zip", "file.name_invalid"),
            ("项目.v2.TAR.GZ", "file.conflict"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"test").unwrap();
            let output = dir.path().join("项目.v2");
            fs::write(&output, b"keep").unwrap();
            assert_eq!(extract(&path, None, &scope, &op).unwrap_err().code, code);
            assert_eq!(fs::read(&output).unwrap(), b"keep");
        }
    }

    #[test]
    fn folder_search_accepts_a_file_type_without_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        fs::write(root.join("数据.CSV"), b"test").unwrap();
        fs::write(root.join("image.png"), b"test").unwrap();
        fs::create_dir(root.join("folder.csv")).unwrap();
        let scope = DirectoryScopeState {
            session_id: "file-manager:test".into(),
            root: root.clone(),
            recovery_base: root.clone(),
            provider: FileProviderKind::Windows,
            cancellation: CancellationToken::new(),
        };
        let op = Operation {
            cancel: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_secs(30),
        };
        let request = FileSearchRequest {
            query: String::new(),
            drive_ids: vec![],
            regex: false,
            match_case: false,
            file_type: Some(FileSearchType::Document),
            limit: 10,
            offset: 0,
        };
        let results = find(&root, &scope, &op, &CancellationToken::new(), request).unwrap();
        assert_eq!(results.total_count, 1);
        assert_eq!(results.items[0].name, "数据.CSV");
    }

    #[test]
    #[ignore = "isolated Windows fixture on D:; exercises real archivers and permanent deletion"]
    fn file_menu_native_actions() {
        let dir = tempfile::Builder::new()
            .prefix("menu-")
            .tempdir_in(std::env::var("TOOLBOX_VIEWS_ROOT").unwrap())
            .unwrap();
        let files = FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        let scope = files.open_computer_scope("D").unwrap();
        let root = files
            .resolve_directory_path(&scope.initial_ref, dir.path().to_str().unwrap())
            .unwrap();
        let folder = files
            .create_directory(&root.directory_ref, "测试 项目.1")
            .unwrap();
        let child = files.create_directory(&folder.entry_ref, "下一级").unwrap();
        let file = files.create_file(&child.entry_ref, "测试.log").unwrap();
        assert!(files.create_file(&child.entry_ref, "测试.log").is_err());
        assert!(files.create_file(&child.entry_ref, r"..\outside").is_err());
        let outside = files.create_file(&root.directory_ref, "测试.log").unwrap();
        let op = Operation {
            cancel: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_secs(30),
        };
        assert!(files.action_path(&scope.root_ref).is_err());
        assert!(files.action_path("unknown").is_err());
        let (path, scope) = files.action_target(&folder.entry_ref).unwrap();
        let request = FileSearchRequest {
            query: "测试".into(),
            drive_ids: vec![],
            regex: false,
            match_case: false,
            file_type: None,
            limit: 10,
            offset: 0,
        };
        let results = find(
            &path,
            &scope,
            &op,
            &CancellationToken::new(),
            request.clone(),
        )
        .unwrap();
        assert_eq!(results.items.len(), 1);
        assert_eq!(results.items[0].display_path, file.display_path);
        let filter = FileSearchRequest {
            file_type: Some(FileSearchType::Image),
            ..request.clone()
        };
        assert!(
            find(&path, &scope, &op, &CancellationToken::new(), filter)
                .unwrap()
                .items
                .is_empty()
        );
        let invalid = FileSearchRequest {
            regex: true,
            query: "[".into(),
            ..request.clone()
        };
        assert!(find(&path, &scope, &op, &CancellationToken::new(), invalid).is_err());
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(find(&path, &scope, &op, &cancelled, request).is_err());
        for (format, ext) in [
            (FileArchiveFormat::Zip, "zip"),
            (FileArchiveFormat::Tar, "tar"),
            (FileArchiveFormat::Rar, "rar"),
        ] {
            let action = FileEntryAction::Archive { format };
            files
                .apply_action(&folder.entry_ref, action.clone(), None, &op)
                .unwrap();
            let target = dir.path().join(format!("测试 项目.1.{ext}"));
            assert!(target.metadata().unwrap().len() > 0);
            assert_eq!(
                files
                    .apply_action(&folder.entry_ref, action, None, &op)
                    .unwrap_err()
                    .code,
                "file.conflict"
            );
            let list = std::process::Command::new(r"C:\Windows\System32\tar.exe")
                .arg("-tf")
                .arg(&target)
                .output()
                .unwrap();
            assert!(list.status.success(), "{ext}");
            assert!(String::from_utf8_lossy(&list.stdout).contains(".log"));
            eprintln!("{ext} contents verified");
        }
        let delete = |entry: &DirectoryEntry, confirmed: bool| FileEntryAction::DeletePermanently {
            confirmed,
            display_path: entry.display_path.clone(),
            is_directory: entry.is_directory,
        };
        assert!(
            files
                .apply_action(&file.entry_ref, delete(&file, false), None, &op)
                .is_err()
        );
        assert!(
            files
                .apply_action(&file.entry_ref, delete(&outside, true), None, &op)
                .is_err()
        );
        assert!(
            files
                .apply_action(&folder.entry_ref, delete(&file, true), None, &op)
                .is_err()
        );
        assert!(Path::new(&file.display_path).exists());
        files
            .apply_action(&file.entry_ref, delete(&file, true), None, &op)
            .unwrap();
        assert!(!Path::new(&file.display_path).exists());
        files
            .apply_action(&folder.entry_ref, delete(&folder, true), None, &op)
            .unwrap();
        assert!(!path.exists());
        assert!(Path::new(&outside.display_path).exists());
    }
}
