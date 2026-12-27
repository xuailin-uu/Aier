use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, OnceCell, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::error::AppResult;
use crate::infrastructure::cloud_document_files::{
    CloudDocumentFiles, atomic_json, ensure_safe_path,
};
use crate::infrastructure::cloud_document_repository::CloudDocumentRepository;
use crate::tasks::{TaskRegistry, TaskState};

use super::domain::*;

#[derive(Clone)]
pub struct CloudDocumentService {
    pub(super) app_data: PathBuf,
    gate: Arc<Semaphore>,
    blocking_slots: Arc<Semaphore>,
    list_gate: Arc<Semaphore>,
    migration_gate: Arc<Semaphore>,
    repository: Arc<OnceCell<CloudDocumentRepository>>,
    pub(super) tasks: TaskRegistry,
    pub(super) tracker: TaskTracker,
    pub(super) shutdown: CancellationToken,
    pub(super) sync_gate: Arc<Semaphore>,
    pub(super) auto_sync_notify: Arc<Notify>,
    pub(super) auto_sync_started: Arc<AtomicBool>,
    pub(super) protector: Arc<dyn crate::infrastructure::protection::DataProtector>,
    #[cfg(feature = "desktop")]
    pub(super) dialog_app: Arc<parking_lot::Mutex<Option<tauri::AppHandle>>>,
    #[cfg(feature = "desktop")]
    picker_gate: Arc<Semaphore>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LibraryLocation {
    schema_version: u32,
    root: PathBuf,
}

struct TaskCompletion {
    tasks: TaskRegistry,
    id: String,
}
impl Drop for TaskCompletion {
    fn drop(&mut self) {
        self.tasks.remove(&self.id);
    }
}

impl CloudDocumentService {
    pub fn new(app_data: &Path, blocking_slots: Arc<Semaphore>, tasks: TaskRegistry) -> Self {
        Self {
            app_data: app_data.to_owned(),
            gate: Arc::new(Semaphore::new(1)),
            blocking_slots,
            list_gate: Arc::new(Semaphore::new(1)),
            migration_gate: Arc::new(Semaphore::new(1)),
            repository: Arc::new(OnceCell::new()),
            tasks,
            tracker: TaskTracker::new(),
            shutdown: CancellationToken::new(),
            sync_gate: Arc::new(Semaphore::new(1)),
            auto_sync_notify: Arc::new(Notify::new()),
            auto_sync_started: Arc::new(AtomicBool::new(false)),
            protector: Arc::new(crate::infrastructure::protection::UserDataProtector),
            #[cfg(feature = "desktop")]
            dialog_app: Arc::new(parking_lot::Mutex::new(None)),
            #[cfg(feature = "desktop")]
            picker_gate: Arc::new(Semaphore::new(1)),
        }
    }

    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.dialog_app.lock() = Some(app);
    }

    // A paced request only updates local scheduling metadata. Do not open or
    // lock the document library and race the user's autosave on every request.
    pub(super) async fn sync_rate_action<T, F>(
        &self,
        cancellation: CancellationToken,
        action: F,
    ) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Path) -> AppResult<T> + Send + 'static,
    {
        let permit = tokio::select! {
            _ = self.shutdown.cancelled() => return Err(cloud_error("shutting_down", "应用正在退出")),
            _ = cancellation.cancelled() => return Err(cloud_error("cancelled", "同步已取消")),
            permit = self.blocking_slots.clone().acquire_owned() => permit.map_err(|_| cloud_error("shutting_down", "文件操作正在退出"))?,
        };
        let root = self.app_data.clone();
        // The enclosing tracked sync task retains and awaits this worker even
        // if its IPC consumer disappears. The permit releases after the write.
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if cancellation.is_cancelled() {
                return Err(cloud_error("cancelled", "同步已取消"));
            }
            action(&root)
        })
        .await
        .map_err(|_| cloud_error("sync_worker_failed", "同步限流记录写入未完成"))?
    }

    pub(super) async fn run<T, F>(&self, selected: Option<PathBuf>, operation: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut CloudDocumentFiles) -> AppResult<T> + Send + 'static,
    {
        self.run_with_upload_budget(selected, false, operation)
            .await
    }

    async fn run_with_upload_budget<T, F>(
        &self,
        selected: Option<PathBuf>,
        upload: bool,
        operation: F,
    ) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut CloudDocumentFiles) -> AppResult<T> + Send + 'static,
    {
        if selected.is_some() && self.sync_gate.available_permits() == 0 {
            return Err(cloud_error("sync_busy", "同步期间不能切换文档库"));
        }
        if self.shutdown.is_cancelled() {
            return Err(cloud_error("shutting_down", "应用正在退出"));
        }
        // Reject overload instead of accumulating pending snapshots/IPC workers.
        let permit =
            self.gate.clone().try_acquire_owned().map_err(|_| {
                cloud_error("busy", "文档库正在处理其他操作，请稍后重试").retryable()
            })?;
        let blocking = self
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "文件操作繁忙，请稍后重试").retryable())?;
        let hosted = crate::modules::settings_operations::active_cancellation();
        let registration = if hosted.is_some() {
            self.tasks
                .register_hosted("cloud-documents", "cloud-document-file-operation")
        } else {
            self.tasks
                .register("cloud-documents", "cloud-document-file-operation")
        };
        self.tasks.set_state(&registration.id, TaskState::Running);
        let completion = TaskCompletion {
            tasks: self.tasks.clone(),
            id: registration.id,
        };
        let cancellation = registration.cancellation;
        if hosted.as_ref().is_some_and(CancellationToken::is_cancelled) {
            cancellation.cancel();
        }
        let shutdown = self.shutdown.clone();
        let app_data = self.app_data.clone();
        // The tracker, not the IPC consumer, owns the operation. Dropping an IPC
        // future must not release the serialization permit while fs work continues.
        let task = self.tracker.spawn(async move {
            let _permit = permit;
            let _completion = completion;
            let cancel_on_shutdown = cancellation.clone();
            let shutdown_worker = shutdown.clone();
            let mut worker = tokio::task::spawn_blocking(move || {
                let _blocking = blocking;
                if shutdown_worker.is_cancelled() {
                    cancellation.cancel();
                }
                if cancellation.is_cancelled() {
                    return Err(cloud_error("cancelled", "操作已取消"));
                }
                ensure_safe_path(&app_data)?;
                std::fs::create_dir_all(&app_data)
                    .map_err(|_| cloud_error("io", "无法创建本机文档配置目录"))?;
                let config = app_data.join("cloud-library.json");
                let (root, allow_create) = match selected.as_ref() {
                    Some(path) => (path.clone(), true),
                    None => match read_location(&config)? {
                        Some(path) => (path, false),
                        None => (app_data.join("cloud-documents"), true),
                    },
                };
                // An OS lock in app data is local-only and automatically released
                // after process failure; it is never propagated through sync.
                let lock_path = app_data.join("cloud-documents.writer.lock");
                ensure_safe_path(&lock_path)?;
                let lock = std::fs::File::options()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&lock_path)
                    .map_err(|_| cloud_error("io", "无法建立本机文档写入锁"))?;
                lock.try_lock()
                    .map_err(|_| cloud_error("busy", "另一个应用实例正在写入文档库").retryable())?;
                let mut files = if allow_create {
                    CloudDocumentFiles::open(&root, cancellation)?
                } else {
                    CloudDocumentFiles::open_existing(&root, cancellation)?
                };
                if upload {
                    files.set_upload_deadline();
                }
                let result = operation(&mut files)?;
                if allow_create {
                    atomic_json(
                        &config,
                        &LibraryLocation {
                            schema_version: SCHEMA_VERSION,
                            root: files.root().to_owned(),
                        },
                    )?;
                }
                Ok(result)
            });
            // Cancellation is cooperative; always await the blocking worker's
            // terminal result rather than detaching it after a timeout.
            let joined = tokio::select! {
                result = &mut worker => result,
                () = async {
                    match hosted {
                        Some(parent) => parent.cancelled().await,
                        None => std::future::pending().await,
                    }
                } => {
                    cancel_on_shutdown.cancel();
                    worker.await
                }
                () = shutdown.cancelled() => {
                    cancel_on_shutdown.cancel();
                    worker.await
                }
            };
            joined
                .map_err(|_| cloud_error("worker_failed", "文档操作未完成，请重新打开检查修订"))?
        });
        task.await
            .map_err(|_| cloud_error("worker_failed", "文档任务未完成"))?
    }

    pub async fn library(&self) -> AppResult<CloudLibrary> {
        self.run(None, |files| Ok(files.library.clone())).await
    }
    pub async fn list(&self, request: CloudListRequest) -> AppResult<CloudDocumentPage> {
        // Rebuild from bounded metadata reads; no document bodies are loaded.
        // A directory watcher can invalidate this index in P9 without changing IPC.
        let _list = self
            .list_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "目录查询繁忙，请稍后重试").retryable())?;
        let service = self.clone();
        self.tracker
            .spawn(async move {
                let _list = _list;
                let entries = service.run(None, |files| files.catalog()).await?;
                if service.shutdown.is_cancelled() {
                    return Err(cloud_error("shutting_down", "应用正在退出"));
                }
                let indexed = async {
                    let index = service
                        .repository
                        .get_or_try_init(CloudDocumentRepository::new)
                        .await?;
                    index.rebuild(&entries).await?;
                    index.list(request.clone()).await
                }
                .await;
                let mut page =
                    match indexed {
                        Ok(page) => page,
                        Err(error) if error.code == "cloud_document.index_failed" => {
                            let blocking =
                                service.blocking_slots.clone().try_acquire_owned().map_err(
                                    |_| cloud_error("busy", "文件操作繁忙，请稍后重试").retryable(),
                                )?;
                            tokio::task::spawn_blocking(move || {
                                let _blocking = blocking;
                                CloudDocumentRepository::list_catalog(&entries, &request)
                            })
                            .await
                            .map_err(|_| {
                                cloud_error("index_failed", "文档目录读取失败，请重试")
                            })??
                        }
                        Err(error) => return Err(error),
                    };
                let root = service.app_data.clone();
                let ids = page
                    .entries
                    .iter()
                    .map(|meta| meta.id.clone())
                    .collect::<std::collections::HashSet<_>>();
                page.activity = service
                    .run(None, move |files| {
                        let mut activity = crate::infrastructure::cloud_document_activity::load(
                            &root,
                            &files.library.id,
                        )?;
                        activity.retain(|id, _| ids.contains(id));
                        Ok(activity)
                    })
                    .await?;
                Ok(page)
            })
            .await
            .map_err(|_| cloud_error("worker_failed", "目录查询未完成"))?
    }

    pub async fn open_document(&self, id: String) -> AppResult<CloudDocument> {
        let root = self.app_data.clone();
        self.run(None, move |files| {
            let document = files.read(&id)?;
            crate::infrastructure::cloud_document_activity::update(
                &root,
                &files.library.id,
                &files.catalog()?,
                Some(&id),
                false,
            )?;
            Ok(document)
        })
        .await
    }

    /// Reattaching a destroyed window is not a new user visit. Check the
    /// active library and read in the same scoped operation, without updating
    /// the recent activity ledger or opening an editor in another library.
    pub async fn resolve_view(&self, library_id: String, id: String) -> AppResult<CloudDocument> {
        self.run(None, move |files| {
            if files.library.id != library_id {
                return Err(cloud_error(
                    "library_changed",
                    "文档库已切换，请重新选择文档",
                ));
            }
            files.read(&id)
        })
        .await
    }
    pub async fn read(&self, id: String) -> AppResult<CloudDocument> {
        self.run(None, move |files| files.read(&id)).await
    }
    pub async fn create(&self, request: CreateCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.run(None, move |files| files.create(request)).await
    }
    pub async fn save(&self, request: SaveCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.run(None, move |files| files.save(request)).await
    }
    pub async fn change(&self, request: ChangeCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.run(None, move |files| files.change(request)).await
    }

    pub async fn copy_document(
        &self,
        request: CopyCloudDocumentRequest,
    ) -> AppResult<CloudDocument> {
        self.run(None, move |files| files.copy_document(request))
            .await
    }

    pub async fn batch(&self, request: CloudBatchRequest) -> AppResult<CloudBatchReport> {
        self.run(None, move |files| files.batch(request)).await
    }

    pub(crate) async fn batch_in_library(
        &self,
        library_id: String,
        request: CloudBatchRequest,
    ) -> AppResult<CloudBatchReport> {
        validate_id(&library_id)?;
        self.run(None, move |files| {
            if files.library.id != library_id {
                return Err(cloud_error(
                    "library_changed",
                    "文档库已切换，请重新选择文档",
                ));
            }
            files.batch(request)
        })
        .await
    }

    pub async fn import_file(
        &self,
        request: ImportCloudDocumentRequest,
    ) -> AppResult<Option<CloudDocumentImport>> {
        if let Some(parent) = &request.parent_id {
            validate_id(parent)?;
        }
        if request.spreadsheet.is_some() {
            return self
                .run(None, move |files| {
                    crate::infrastructure::cloud_document_transfer::commit_spreadsheet(
                        files, request,
                    )
                    .map(|document| CloudDocumentImport::Document(Box::new(document)))
                })
                .await
                .map(Some);
        }
        let Some(path) = self.pick_transfer_file(None).await? else {
            return Ok(None);
        };
        self.run(None, move |files| {
            crate::infrastructure::cloud_document_transfer::prepare_import(files, &path, request)
        })
        .await
        .map(Some)
    }

    pub async fn upload_documents(
        &self,
        request: UploadCloudDocumentsRequest,
        progress: impl Fn(CloudUploadProgress) -> AppResult<()> + Send + 'static,
    ) -> AppResult<Option<CloudUploadReport>> {
        self.upload_in_library(None, request, progress).await
    }

    pub(crate) async fn upload_in_library(
        &self,
        library_id: Option<String>,
        request: UploadCloudDocumentsRequest,
        progress: impl Fn(CloudUploadProgress) -> AppResult<()> + Send + 'static,
    ) -> AppResult<Option<CloudUploadReport>> {
        if let Some(library_id) = &library_id {
            validate_id(library_id)?;
        }
        if let Some(parent) = &request.parent_id {
            validate_id(parent)?;
        }
        // The native picker still owns a live desktop interaction. Protect
        // the window until its callback resolves. The subsequent upload uses
        // process-owned paths and a receipt that survives a WebView restart.
        let paths = {
            let registration = self
                .tasks
                .register("cloud-documents", "cloud-document-picker");
            self.tasks.set_state(&registration.id, TaskState::Running);
            let _owner = TaskCompletion {
                tasks: self.tasks.clone(),
                id: registration.id,
            };
            self.pick_upload_paths(request.directory).await?
        };
        let Some(paths) = paths else {
            return Ok(None);
        };
        if crate::modules::settings_operations::active_cancellation()
            .is_some_and(|token| token.is_cancelled())
        {
            return Err(cloud_error("cancelled", "上传已取消"));
        }
        if paths.is_empty() || paths.len() > 1_000 {
            return Err(cloud_error("upload_limit", "每次最多选择 1,000 个文件"));
        }
        self.run_with_upload_budget(None, true, move |files| {
            if library_id.is_some_and(|id| id != files.library.id) {
                return Err(cloud_error(
                    "library_changed",
                    "文档库已切换，请重新选择文档",
                ));
            }
            crate::infrastructure::cloud_document_upload::upload_paths(
                files, paths, request, progress,
            )
        })
        .await
        .map(Some)
    }

    #[cfg(feature = "desktop")]
    async fn pick_upload_paths(&self, directory: bool) -> AppResult<Option<Vec<PathBuf>>> {
        use tauri_plugin_dialog::DialogExt;
        if self.shutdown.is_cancelled() {
            return Err(cloud_error("shutting_down", "应用正在退出"));
        }
        let picker = self
            .picker_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "文件选择窗口已打开"))?;
        let app = self
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| cloud_error("dialog_unavailable", "文件选择窗口尚未就绪"))?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let callback = move |paths| {
            let _picker = picker;
            let _ = sender.send(paths);
        };
        if directory {
            app.dialog()
                .file()
                .set_title("上传文件夹到云文档库")
                .pick_folder(move |path| callback(path.map(|path| vec![path])));
        } else {
            app.dialog()
                .file()
                .set_title("上传文件到云文档库")
                .pick_files(callback);
        }
        let paths = tokio::select! {
            result = receiver => result.map_err(|_| cloud_error("dialog_unavailable", "文件选择窗口已关闭"))?,
            () = self.shutdown.cancelled() => return Err(cloud_error("shutting_down", "应用正在退出")),
        };
        paths
            .map(|paths| {
                paths
                    .into_iter()
                    .map(|path| {
                        path.into_path()
                            .map_err(|_| cloud_error("invalid_path", "所选上传路径无效"))
                    })
                    .collect()
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn pick_upload_paths(&self, _directory: bool) -> AppResult<Option<Vec<PathBuf>>> {
        Err(cloud_error(
            "dialog_unavailable",
            "当前环境不支持原生文件选择窗口",
        ))
    }

    pub async fn export_file(&self, request: ExportCloudDocumentRequest) -> AppResult<bool> {
        validate_id(&request.id)?;
        validate_id(&request.expected_revision)?;
        let document = self.read(request.id.clone()).await?;
        if document.meta.revision != request.expected_revision {
            return Err(cloud_error("revision_conflict", "文档已改变，请重新导出"));
        }
        if document.meta.kind == CloudDocumentKind::Folder
            || document.meta.deleted
            || document.waiting_for_sync
        {
            return Err(cloud_error("read_only", "当前文档不能导出"));
        }
        let mut name = document.meta.name;
        let extension = if let Some(converted) = &request.converted {
            if document.meta.kind != CloudDocumentKind::Sheet {
                return Err(cloud_error("invalid_format", "只有表格可以转换导出"));
            }
            for suffix in [".univer.json", ".xlsx", ".xls", ".csv"] {
                if name.to_lowercase().ends_with(suffix) {
                    name.truncate(name.len() - suffix.len());
                    break;
                }
            }
            Some(converted.format.extension())
        } else {
            match document.meta.kind {
                CloudDocumentKind::Board => Some(".drawnix"),
                CloudDocumentKind::Sheet => Some(".univer.json"),
                CloudDocumentKind::Document => Some(".univer-docs.json"),
                CloudDocumentKind::Slides => Some(".univer-slides.json"),
                _ => None,
            }
        };
        if let Some(extension) = extension
            && !name.to_lowercase().ends_with(extension)
        {
            name.push_str(extension);
        }
        let Some(path) = self.pick_transfer_file(Some(name)).await? else {
            return Ok(false);
        };
        self.run(None, move |files| {
            crate::infrastructure::cloud_document_transfer::export_file(files, &path, request)
        })
        .await?;
        Ok(true)
    }

    #[cfg(feature = "desktop")]
    async fn pick_transfer_file(&self, save_name: Option<String>) -> AppResult<Option<PathBuf>> {
        use tauri_plugin_dialog::DialogExt;
        if self.shutdown.is_cancelled() {
            return Err(cloud_error("shutting_down", "应用正在退出"));
        }
        let picker = self
            .picker_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "文件选择窗口已打开"))?;
        let app = self
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| cloud_error("dialog_unavailable", "文件选择窗口尚未就绪"))?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let callback = move |path| {
            let _picker = picker;
            let _ = sender.send(path);
        };
        if let Some(name) = save_name {
            app.dialog()
                .file()
                .set_title("导出云文档")
                .set_file_name(name)
                .save_file(callback);
        } else {
            // All files are selectable. Content validation happens after selection.
            app.dialog()
                .file()
                .set_title("上传文件到云文档库")
                .pick_file(callback);
        }
        let selected = tokio::select! {
            result = receiver => result.map_err(|_| cloud_error("dialog_unavailable", "文件选择窗口已关闭"))?,
            () = self.shutdown.cancelled() => return Err(cloud_error("shutting_down", "应用正在退出")),
        };
        selected
            .map(|path| {
                path.into_path()
                    .map_err(|_| cloud_error("invalid_path", "所选文件路径无效"))
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn pick_transfer_file(&self, _save_name: Option<String>) -> AppResult<Option<PathBuf>> {
        Err(cloud_error(
            "dialog_unavailable",
            "当前环境不支持原生文件选择窗口",
        ))
    }

    pub async fn migrate(
        &self,
        repository: crate::infrastructure::quick_draft_repository::QuickDraftRepository,
        offset: u32,
    ) -> AppResult<CloudMigrationReport> {
        let _migration = self
            .migration_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "旧草稿迁移正在进行，请稍后重试").retryable())?;
        let drafts = repository.migration_batch(offset).await?;
        self.run(None, move |files| {
            let next_offset = (drafts.len() == 25).then_some(offset + 25);
            let mut report = CloudMigrationReport {
                imported: 0,
                existing: 0,
                failures: Vec::new(),
                next_offset,
            };
            for draft in drafts {
                match files.migrate_draft(&draft) {
                    Ok(true) => report.imported += 1,
                    Ok(false) => report.existing += 1,
                    Err(error) => report.failures.push(CloudMigrationFailure {
                        draft_id: draft.id,
                        name: draft.name,
                        message: error.message,
                    }),
                }
            }
            Ok(report)
        })
        .await
    }

    #[cfg(feature = "desktop")]
    pub async fn choose_library(&self) -> AppResult<Option<CloudLibrary>> {
        use tauri_plugin_dialog::DialogExt;
        if self.sync_gate.available_permits() == 0 {
            return Err(cloud_error("sync_busy", "同步期间不能切换文档库"));
        }
        let picker = self
            .picker_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("busy", "目录选择窗口已打开"))?;
        let app = self
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| cloud_error("dialog_unavailable", "目录选择窗口尚未就绪"))?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title("选择空目录或已有云文档库")
            .pick_folder(move |path| {
                let _picker = picker;
                let _ = sender.send(path);
            });
        let selected = tokio::select! {
            result = receiver => result.map_err(|_| cloud_error("dialog_unavailable", "目录选择窗口已关闭"))?,
            () = self.shutdown.cancelled() => return Err(cloud_error("shutting_down", "应用正在退出")),
        };
        let Some(selected) = selected else {
            return Ok(None);
        };
        let path = selected
            .into_path()
            .map_err(|_| cloud_error("invalid_path", "所选目录无效"))?;
        if self.sync_gate.available_permits() == 0 {
            return Err(cloud_error("sync_busy", "同步期间不能切换文档库"));
        }
        self.run(Some(path), |files| Ok(files.library.clone()))
            .await
            .map(Some)
    }
    #[cfg(not(feature = "desktop"))]
    pub async fn choose_library(&self) -> AppResult<Option<CloudLibrary>> {
        Err(cloud_error(
            "dialog_unavailable",
            "当前环境不支持原生目录选择",
        ))
    }

    pub fn shutdown(&self) {
        self.shutdown.cancel();
        self.gate.close();
        self.list_gate.close();
        self.migration_gate.close();
        self.sync_gate.close();
        self.tracker.close();
    }
    pub async fn wait_for_shutdown(&self) {
        self.tracker.wait().await;
        if let Some(repository) = self.repository.get() {
            repository.close().await;
        }
    }
}

fn read_location(path: &Path) -> AppResult<Option<PathBuf>> {
    use std::io::Read;
    ensure_safe_path(path)?;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(cloud_error("config_invalid", "无法读取本机文档库位置")),
    };
    let mut bytes = Vec::new();
    file.take(8193)
        .read_to_end(&mut bytes)
        .map_err(|_| cloud_error("config_invalid", "无法读取本机文档库位置"))?;
    if bytes.len() > 8192 {
        return Err(cloud_error("config_invalid", "本机文档库配置超限"));
    }
    let location: LibraryLocation = serde_json::from_slice(&bytes)
        .map_err(|_| cloud_error("config_invalid", "本机文档库配置格式无效"))?;
    if location.schema_version != SCHEMA_VERSION {
        return Err(cloud_error(
            "unsupported_version",
            "本机文档库配置版本不受支持",
        ));
    }
    ensure_safe_path(&location.root)?;
    Ok(Some(location.root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_saved_library_does_not_create_a_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let config = root.join("cloud-library.json");
        let external = root.join("missing-external");
        atomic_json(
            &config,
            &LibraryLocation {
                schema_version: SCHEMA_VERSION,
                root: external.clone(),
            },
        )
        .unwrap();
        let original = std::fs::read(&config).unwrap();
        let service =
            CloudDocumentService::new(root, Arc::new(Semaphore::new(4)), TaskRegistry::default());
        let failure = service.library().await.unwrap_err();
        assert!(failure.code.ends_with("library_location_missing"));
        assert!(!external.exists());
        assert!(!root.join("cloud-documents").exists());
        assert_eq!(std::fs::read(&config).unwrap(), original);
    }

    #[tokio::test]
    async fn list_uses_synced_catalog_when_local_index_is_unavailable() {
        let directory = tempfile::tempdir().expect("fixture");
        let service = CloudDocumentService::new(
            directory.path(),
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
        );
        let folder = service
            .create(CreateCloudDocumentRequest {
                parent_id: None,
                name: "目录".into(),
                kind: CloudDocumentKind::Folder,
            })
            .await
            .expect("folder");
        let child = service
            .create(CreateCloudDocumentRequest {
                parent_id: Some(folder.meta.id.clone()),
                name: "文档.md".into(),
                kind: CloudDocumentKind::Markdown,
            })
            .await
            .expect("document");
        let index = CloudDocumentRepository::new().await.expect("index");
        index.close().await;
        assert!(service.repository.set(index).is_ok());
        let page = service
            .list(CloudListRequest {
                all_documents: false,
                kind: None,
                expanded_ids: Some(vec![folder.meta.id.clone()]),
                reveal_id: None,
                folders_only: false,
                pinned_only: false,
                parent_id: None,
                search: String::new(),
                deleted: false,
                offset: 0,
            })
            .await
            .expect("catalog fallback");
        assert_eq!(
            page.entries
                .iter()
                .map(|meta| meta.id.as_str())
                .collect::<Vec<_>>(),
            vec![folder.meta.id.as_str(), child.meta.id.as_str()]
        );
        assert_eq!(page.folders_with_children, vec![folder.meta.id]);
        service.shutdown();
    }

    #[tokio::test]
    async fn migration_reads_sqlite_recovery_and_retains_original_records() {
        use crate::infrastructure::{
            database::Persistence, protection::TestDataProtector,
            quick_draft_repository::QuickDraftRepository,
        };
        use crate::modules::quick_drafts::domain::{QuickDraftEncoding, ValidatedQuickDraftInput};
        let directory = tempfile::tempdir().expect("fixture");
        let persistence = Persistence::for_test(
            &directory.path().join("legacy.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repository = QuickDraftRepository::from_persistence(&persistence);
        let old = repository
            .create_from_file(
                "migration.md".into(),
                "disk version".into(),
                "C:\\untouched\\source.md".into(),
                QuickDraftEncoding::Utf16Le,
            )
            .await
            .expect("legacy fixture");
        repository
            .update(&ValidatedQuickDraftInput {
                id: old.id.clone(),
                name: old.name.clone(),
                content: "# recovery content\r\n".into(),
            })
            .await
            .expect("unsaved recovery");
        let service = CloudDocumentService::new(
            directory.path(),
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
        );
        let first = service
            .migrate(repository.clone(), 0)
            .await
            .expect("migrate");
        assert_eq!(first.imported, 1);
        assert!(first.failures.is_empty());
        let second = service.migrate(repository.clone(), 0).await.expect("retry");
        assert_eq!(second.existing, 1);
        let page = service
            .list(CloudListRequest {
                all_documents: false,
                kind: None,
                expanded_ids: None,
                reveal_id: None,
                folders_only: false,
                pinned_only: false,
                parent_id: None,
                search: String::new(),
                deleted: false,
                offset: 0,
            })
            .await
            .expect("list");
        assert_eq!(page.entries.len(), 1);
        let migrated = service
            .read(page.entries[0].id.clone())
            .await
            .expect("read");
        assert_eq!(migrated.content, "# recovery content\r\n");
        assert_eq!(migrated.meta.encoding, QuickDraftEncoding::Utf16Le);
        assert_eq!(
            repository
                .get(&old.id)
                .await
                .expect("original retained")
                .content,
            migrated.content
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }
    #[tokio::test]
    async fn service_restarts_and_shutdown_rejects_new_work() {
        let directory = tempfile::tempdir().expect("fixture");
        let service = CloudDocumentService::new(
            directory.path(),
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
        );
        let library = service.library().await.expect("library");
        let initial = service
            .create(CreateCloudDocumentRequest {
                parent_id: None,
                name: "service.custom".into(),
                kind: CloudDocumentKind::Text,
            })
            .await
            .expect("create");
        service
            .save(SaveCloudDocumentRequest {
                id: initial.meta.id.clone(),
                expected_revision: initial.meta.revision,
                content: "持久内容".into(),
            })
            .await
            .expect("save");
        service.shutdown();
        service.wait_for_shutdown().await;
        assert_eq!(
            service.library().await.expect_err("closed").code,
            "cloud_document.shutting_down"
        );
        let restarted = CloudDocumentService::new(
            directory.path(),
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
        );
        assert_eq!(restarted.library().await.expect("library").id, library.id);
        assert_eq!(
            restarted.read(initial.meta.id).await.expect("read").content,
            "持久内容"
        );
        let page = restarted
            .list(CloudListRequest {
                all_documents: false,
                kind: None,
                expanded_ids: None,
                reveal_id: None,
                folders_only: false,
                pinned_only: false,
                parent_id: None,
                search: String::new(),
                deleted: false,
                offset: 0,
            })
            .await
            .expect("index rebuild");
        assert_eq!(page.entries.len(), 1);
        restarted.shutdown();
        restarted.wait_for_shutdown().await;
    }

    #[tokio::test]
    async fn overload_is_rejected_without_queueing_unbounded_workers() {
        let directory = tempfile::tempdir().expect("fixture");
        let slots = Arc::new(Semaphore::new(1));
        let service =
            CloudDocumentService::new(directory.path(), slots.clone(), TaskRegistry::default());
        let _occupied = slots.acquire().await.expect("slot");
        assert_eq!(
            service.library().await.expect_err("busy").code,
            "cloud_document.busy"
        );
        service.shutdown();
        service.wait_for_shutdown().await;
    }
}
