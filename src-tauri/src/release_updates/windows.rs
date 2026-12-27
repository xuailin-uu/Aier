use std::{path::PathBuf, time::Duration};

use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Runtime, Url};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_specta::Event;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app::AppState,
    commands::app_lifecycle::{ReleaseUpdateChanged, ReleaseUpdateStatus},
    error::{AppErrorDto, AppResult},
    infrastructure::cloud_document_files::{atomic_json, ensure_safe_path},
    tasks::TaskState,
};

use super::{
    ReleaseHistory, ReleaseNote, configured_page, handoff, load_skipped_version, private_github,
    receipt, setup_name, update_public_key, uses_private_repository,
};

const SKIPPED_FILE: &str = "skipped-release.v1.json";

#[derive(Default)]
pub(crate) struct ReleaseChecks {
    cancellation: CancellationToken,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    operation: tokio::sync::Mutex<()>,
    manual_check: tokio::sync::Mutex<()>,
    available: Mutex<Option<ReleaseNote>>,
    backed_up_version: Mutex<Option<String>>,
    installer: Mutex<Option<handoff::VerifiedInstaller>>,
}

impl ReleaseChecks {
    pub(crate) fn start<R: Runtime>(&self, app: AppHandle<R>) {
        let Some(page) = configured_page(app.config()) else {
            return;
        };
        let installed = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join("uninstall.exe")))
            .is_some_and(|uninstaller| uninstaller.is_file());
        let mut worker = self.worker.lock();
        if !installed || worker.is_some() || self.cancellation.is_cancelled() {
            return;
        }
        *worker = Some(tauri::async_runtime::spawn(check_periodically(app, page)));
    }

    pub(crate) fn is_enabled(&self) -> bool {
        !self.cancellation.is_cancelled() && self.worker.lock().is_some()
    }

    pub(crate) fn status<R: Runtime>(&self, app: &AppHandle<R>) -> ReleaseUpdateStatus {
        ReleaseUpdateStatus {
            current_version: app.package_info().version.to_string(),
            enabled: self.is_enabled(),
            private_repository: uses_private_repository(app.config()),
            available: self.available.lock().clone(),
        }
    }

    pub(crate) fn show_panel<R: Runtime>(&self, app: &AppHandle<R>) {
        let _ = ReleaseUpdateChanged { open_panel: true }.emit_to(app, "main");
    }

    pub(crate) async fn check_now<R: Runtime>(
        &self,
        app: &AppHandle<R>,
    ) -> AppResult<ReleaseUpdateStatus> {
        let page = self.page(app)?;
        let _request = self
            .manual_check
            .try_lock()
            .map_err(|_| update_error("update.busy"))?;
        let _operation = self.operation.lock().await;
        let candidate = self.check(app, &page).await?;
        self.set_available(app, candidate.clone());
        if let Some(note) = candidate {
            self.backup_now(app, &note.version).await?;
        }
        Ok(self.status(app))
    }

    pub(crate) async fn history<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        page_number: u32,
    ) -> AppResult<ReleaseHistory> {
        let page = self.page(app)?;
        tokio::select! {
            _ = self.cancellation.cancelled() => Err(update_error("update.cancelled")),
            result = private_github::history(&page, uses_private_repository(app.config()), page_number) => result.map_err(update_error),
        }
    }

    pub(crate) async fn skip<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        version: &str,
    ) -> AppResult<()> {
        let _operation = self
            .operation
            .try_lock()
            .map_err(|_| update_error("update.busy"))?;
        self.page(app)?;
        self.require_candidate(version)?;
        let path = profile(app)?.join(SKIPPED_FILE);
        let version = version.to_owned();
        tokio::task::spawn_blocking(move || atomic_json(&path, &version))
            .await
            .map_err(|_| update_error("update.skip_not_saved"))?
            .map_err(|_| update_error("update.skip_not_saved"))?;
        self.set_available(app, None);
        Ok(())
    }

    pub(crate) async fn install<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        version: &str,
    ) -> AppResult<()> {
        let operation = self
            .operation
            .try_lock()
            .map_err(|_| update_error("update.busy"))?;
        let page = self.page(app)?;
        self.require_candidate(version)?;
        let services = app.state::<AppState>();
        if services.tasks.has_update_blockers() {
            return Err(crate::app_lifecycle::update_tasks_active());
        }
        self.backup_now(app, version).await?;
        let prepared = self
            .installer
            .lock()
            .as_ref()
            .is_some_and(|installer| installer.version == version);
        if !prepared {
            let installer = self.download(app, &page, version).await?;
            self.installer.lock().replace(installer);
        }
        // WindowCloseGuard may synchronously drain these operations on the UI thread.
        drop(operation);
        let handle = app.clone();
        let (send, receive) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = send.send(crate::app_lifecycle::request_update_exit(&handle));
        })
        .map_err(|_| update_error("update.close_request_failed"))?;
        receive
            .await
            .map_err(|_| update_error("update.close_request_failed"))?
    }

    pub(crate) fn prepared_id(&self) -> Option<Uuid> {
        self.installer.lock().as_ref().map(|installer| installer.id)
    }

    pub(crate) fn take_installer(&self, id: Uuid) -> Option<handoff::VerifiedInstaller> {
        let mut installer = self.installer.lock();
        if installer
            .as_ref()
            .is_some_and(|candidate| candidate.id == id)
        {
            installer.take()
        } else {
            None
        }
    }

    pub(crate) fn configure_private_access<R: Runtime>(&self, app: &AppHandle<R>) {
        let Ok(page) = self.page(app) else { return };
        let Some((owner, repo)) = private_github::repository(&page) else {
            return;
        };
        match private_github::credential::prompt(&format!("{owner}/{repo}")) {
            Ok(true) => {
                crate::app_lifecycle::restore(app);
                self.show_panel(app);
            }
            Ok(false) => {}
            Err(code) => app
                .dialog()
                .message(update_error(code).message)
                .title("Aier GitHub 更新权限")
                .kind(MessageDialogKind::Warning)
                .show(|_| {}),
        }
    }

    pub(crate) fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub(crate) async fn wait_for_shutdown(&self) {
        let worker = self.worker.lock().take();
        if let Some(worker) = worker {
            let _ = worker.await;
        }
        let _operation = self.operation.lock().await;
        self.installer.lock().take();
    }

    fn page<R: Runtime>(&self, app: &AppHandle<R>) -> AppResult<Url> {
        if !self.is_enabled() {
            return Err(update_error("update.configuration"));
        }
        configured_page(app.config()).ok_or_else(|| update_error("update.configuration"))
    }

    fn require_candidate(&self, version: &str) -> AppResult<()> {
        if self
            .available
            .lock()
            .as_ref()
            .is_some_and(|note| note.version == version)
        {
            Ok(())
        } else {
            Err(update_error("update.release_changed"))
        }
    }

    fn set_available<R: Runtime>(&self, app: &AppHandle<R>, candidate: Option<ReleaseNote>) {
        *self.available.lock() = candidate;
        let _ = ReleaseUpdateChanged { open_panel: false }.emit_to(app, "main");
    }

    async fn check<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        page: &Url,
    ) -> AppResult<Option<ReleaseNote>> {
        let current = app.package_info().version.clone();
        tokio::select! {
            _ = self.cancellation.cancelled() => Err(update_error("update.cancelled")),
            result = private_github::check(page, uses_private_repository(app.config()), (current.major, current.minor, current.patch)) =>
                result.map_err(update_error),
        }
    }

    async fn backup_now<R: Runtime>(&self, app: &AppHandle<R>, version: &str) -> AppResult<()> {
        if self.backed_up_version.lock().as_deref() == Some(version) {
            return Ok(());
        }
        let services = app.state::<AppState>();
        let database = profile(app)?.join("tools-desktop.sqlite3");
        let id = Uuid::new_v4();
        let _permit = services
            .blocking_slots
            .acquire()
            .await
            .map_err(|_| update_error("update.cancelled"))?;
        if self.cancellation.is_cancelled() {
            return Err(update_error("update.cancelled"));
        }
        services
            .persistence
            .create_manual_backup(&database, id)
            .await?;
        self.backed_up_version.lock().replace(version.to_owned());
        tracing::info!(target: "app::update", %id, version, "release check backup ready");
        Ok(())
    }

    async fn download<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        page: &Url,
        version: &str,
    ) -> AppResult<handoff::VerifiedInstaller> {
        let services = app.state::<AppState>();
        let root = profile(app)?;
        let key =
            update_public_key(app.config()).ok_or_else(|| update_error("update.configuration"))?;
        let current = &app.package_info().version;
        let id = Uuid::new_v4();
        let _permit = services
            .blocking_slots
            .acquire()
            .await
            .map_err(|_| update_error("update.cancelled"))?;
        if self.cancellation.is_cancelled() {
            return Err(update_error("update.cancelled"));
        }
        let directory = root.clone();
        let stage = tokio::task::spawn_blocking(move || {
            ensure_safe_path(&directory)?;
            tempfile::Builder::new()
                .prefix(".aier-download-")
                .tempdir_in(directory)
                .map_err(|_| update_error("update.destination_invalid"))
        })
        .await
        .map_err(|_| update_error("update.destination_invalid"))??;
        let path = stage.path().join(setup_name(version));
        let task = services
            .tasks
            .register_hosted_id(id.to_string(), "main", "release_download");
        services.tasks.set_state(&task.id, TaskState::Running);
        let version_tuple = (current.major, current.minor, current.patch);
        let result = private_github::download(
            page,
            version,
            uses_private_repository(app.config()),
            version_tuple,
            key,
            &path,
            &task.cancellation,
        )
        .await;
        services.tasks.set_state(
            &task.id,
            match &result {
                Ok(_) => TaskState::Completed,
                Err("update.download_cancelled") => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            },
        );
        services.tasks.remove(&task.id);
        let signature = result.map_err(update_error)?;
        let installer_path = path.clone();
        let product = app
            .config()
            .product_name
            .clone()
            .ok_or_else(|| update_error("update.configuration"))?;
        let identifier = app.config().identifier.clone();
        tokio::task::spawn_blocking(move || {
            handoff::verify_package_identity(&installer_path, &product, &identifier)
        })
        .await
        .map_err(|_| handoff::handoff_error("update.installer_product_invalid"))??;
        if self.cancellation.is_cancelled() {
            return Err(update_error("update.cancelled"));
        }
        let version_for_receipt = version.to_owned();
        let page = page.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || {
                receipt::record_download(&root, &page, &version_for_receipt, id)
            })
            .await,
            Ok(true)
        ) {
            tracing::warn!(target: "app::update", %id, "could not save update readiness receipt");
        }
        Ok(handoff::VerifiedInstaller {
            id,
            path,
            version: version.to_owned(),
            signature,
            _stage: stage,
        })
    }
}

async fn check_periodically<R: Runtime>(app: AppHandle<R>, page: Url) {
    let state = app.state::<AppState>();
    let checks = &state.release_checks;
    let skipped = profile(&app).ok().map(|root| root.join(SKIPPED_FILE));
    if let Ok(root) = profile(&app) {
        let page = page.clone();
        let version = app.package_info().version.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(operation_id) = receipt::confirm_target_ready(&root, &page, &version) {
                tracing::info!(target: "app::update", %operation_id, %version, "target version started with storage ready");
            }
        }).await;
    }
    let mut delay = Duration::from_secs(30);
    loop {
        tokio::select! {
            _ = checks.cancellation.cancelled() => return,
            _ = tokio::time::sleep(delay) => {}
        }
        delay = Duration::from_secs(12 * 60 * 60);
        let Ok(_operation) = checks.operation.try_lock() else {
            continue;
        };
        match checks.check(&app, &page).await {
            Ok(candidate) => {
                let selected = if let Some(path) = skipped.clone() {
                    tokio::task::spawn_blocking(move || load_skipped_version(&path))
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };
                checks.set_available(
                    &app,
                    candidate.filter(|note| Some(&note.version) != selected.as_ref()),
                );
            }
            Err(error) => {
                tracing::warn!(target: "app::update", code = %error.code, request_id = %error.request_id, "update check stopped")
            }
        }
    }
}

fn profile<R: Runtime>(app: &AppHandle<R>) -> AppResult<PathBuf> {
    crate::application_data_dir(app).map_err(|_| update_error("storage.profile_path"))
}

fn update_error(code: &'static str) -> AppErrorDto {
    let message = match code {
        "update.configuration" => "当前安装未配置签名更新源。",
        "update.github_credentials_missing" | "update.github_access_denied" => {
            "无法读取 GitHub 发行记录。私有仓库需要有 Contents 读取权限的 GitHub 凭据。"
        }
        "update.github_credentials_invalid" => "请输入细粒度 GitHub Token。",
        "update.github_credentials_failed" => "无法访问 Windows 中保存的 GitHub 更新凭据。",
        "update.github_rate_limited" => "GitHub 暂时限制了更新请求，请稍后重试。",
        "update.github_assets_incomplete" => "该 GitHub 发行版缺少完整的 Windows 更新附件。",
        "update.signature_invalid" | "update.installer_version_invalid" => {
            "安装包的签名或版本校验失败。"
        }
        "update.release_changed" => "可用版本已有变化，请重新检查更新。",
        "update.skip_not_saved" => "无法保存跳过版本的设置，请重试。",
        "update.busy" => "正在处理另一项更新操作，请稍后重试。",
        "update.cancelled" | "update.download_cancelled" => "更新操作已取消。",
        "update.close_request_failed" => "无法请求主窗口安全退出，请重试。",
        "update.download_failed" | "update.download_source_invalid" => {
            "无法下载完整的更新安装包，请稍后重试。"
        }
        "update.destination_exists" | "update.destination_invalid" => {
            "无法在本机档案中准备更新安装包。"
        }
        "update.history_failed" => "无法读取 GitHub 更新日志，请稍后重试。",
        _ => "暂时无法检查 GitHub 更新，请稍后重试。",
    };
    AppErrorDto::new(code, message).retryable()
}
