use std::{io::Read, path::Path, sync::Arc, time::Duration};

use futures::FutureExt;
use parking_lot::Mutex;
use tauri::{AppHandle, Runtime, Url};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tauri_plugin_updater::UpdaterExt;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
pub(crate) mod handoff;
#[cfg(any(windows, test))]
mod private_github;
mod receipt;

#[derive(Default)]
pub(crate) struct ReleaseChecks {
    cancellation: CancellationToken,
    manual_check: Arc<tokio::sync::Notify>,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    #[cfg(windows)]
    installer: Mutex<Option<handoff::VerifiedInstaller>>,
}

impl ReleaseChecks {
    pub(crate) fn start<R: Runtime>(&self, handle: AppHandle<R>) {
        let Some(page) = configured_page(handle.config()) else {
            return;
        };
        let installed = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join("uninstall.exe")))
            .is_some_and(|uninstaller| uninstaller.is_file());
        if !installed {
            return;
        }
        let mut worker = self.worker.lock();
        if worker.is_some() || self.cancellation.is_cancelled() {
            return;
        }
        let skipped = crate::application_data_dir(&handle)
            .ok()
            .map(|root| root.join("skipped-release.v1.json"));
        let cancellation = self.cancellation.clone();
        *worker = Some(tauri::async_runtime::spawn(check_periodically(
            handle,
            page,
            skipped,
            cancellation,
            Arc::clone(&self.manual_check),
        )));
    }

    pub(crate) fn is_enabled(&self) -> bool {
        !self.cancellation.is_cancelled() && self.worker.lock().is_some()
    }

    pub(crate) fn check_now(&self) {
        if self.is_enabled() {
            self.manual_check.notify_one();
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepared_id(&self) -> Option<uuid::Uuid> {
        self.installer.lock().as_ref().map(|installer| installer.id)
    }

    #[cfg(windows)]
    pub(crate) fn take_installer(&self, id: uuid::Uuid) -> Option<handoff::VerifiedInstaller> {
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

    #[cfg(windows)]
    pub(crate) fn configure_private_access<R: Runtime>(&self, app: &AppHandle<R>) {
        if !uses_private_repository(app.config()) {
            return;
        }
        let Some(page) = configured_page(app.config()) else {
            return;
        };
        let Some((owner, repo)) = private_github::repository(&page) else {
            return;
        };
        match private_github::credential::prompt(&format!("{owner}/{repo}")) {
            Ok(true) => self.check_now(),
            Ok(false) => {}
            Err(code) => app
                .dialog()
                .message(check_error_message(code))
                .title("GitHub 更新权限")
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
    }
}

pub(crate) fn uses_private_repository(config: &tauri::Config) -> bool {
    config
        .plugins
        .0
        .get("aierRelease")
        .and_then(|release| release.get("private"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

#[cfg(windows)]
pub(crate) fn update_public_key(config: &tauri::Config) -> Option<&str> {
    config
        .plugins
        .0
        .get("updater")?
        .get("pubkey")?
        .as_str()
        .filter(|value| !value.trim().is_empty())
}

pub(crate) fn configured_page(config: &tauri::Config) -> Option<Url> {
    if !cfg!(windows) || cfg!(debug_assertions) {
        return None;
    }
    github_release_page(config.plugins.0.get("updater")?)
}

fn github_release_page(settings: &serde_json::Value) -> Option<Url> {
    if settings.get("pubkey")?.as_str()?.trim().is_empty() {
        return None;
    }
    let endpoints = settings.get("endpoints")?.as_array()?;
    let [endpoint] = endpoints.as_slice() else {
        return None;
    };
    let mut url = Url::parse(endpoint.as_str()?).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let segments: Vec<_> = url.path_segments()?.collect();
    let [
        owner,
        repository,
        "releases",
        "latest",
        "download",
        "latest.json",
    ] = segments.as_slice()
    else {
        return None;
    };
    let valid_segment = |value: &str| {
        !value.is_empty()
            && !matches!(value, "." | "..")
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    if !valid_segment(owner) || !valid_segment(repository) {
        return None;
    }
    let page = format!("/{owner}/{repository}/releases/latest");
    url.set_path(&page);
    Some(url)
}

async fn check_periodically<R: Runtime>(
    handle: AppHandle<R>,
    page: Url,
    skipped_path: Option<std::path::PathBuf>,
    cancellation: CancellationToken,
    manual_check: Arc<tokio::sync::Notify>,
) {
    let mut delay = Duration::from_secs(30);
    let mut skipped_version = None;
    if let Some(path) = skipped_path.clone() {
        let release_page = page.clone();
        let current_version = handle.package_info().version.to_string();
        skipped_version = tokio::task::spawn_blocking(move || {
            if let Some(root) = path.parent()
                && let Some(operation_id) =
                    receipt::confirm_target_ready(root, &release_page, &current_version)
            {
                tracing::info!(target: "app::update", %operation_id, version = %current_version,
                    "downloaded target version started with application storage ready");
            }
            load_skipped_version(&path)
        })
        .await
        .ok()
        .flatten();
    }
    loop {
        let mut manual = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            _ = manual_check.notified() => true,
            _ = tokio::time::sleep(delay) => false,
        };
        delay = Duration::from_secs(12 * 60 * 60);
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            result = check_candidate(&handle, &page) => result
        };
        // A tray request made during the network check uses the same result.
        manual |= manual_check.notified().now_or_never().is_some();
        let (candidate, current) = match result {
            Ok(Some(update)) => update,
            Ok(None) => {
                if manual {
                    let dialog = handle
                        .dialog()
                        .message("当前已是最新正式版。")
                        .title("开发者工具箱更新");
                    let _ = show_single_dialog(dialog, &manual_check, &cancellation).await;
                }
                continue;
            }
            Err(code) => {
                tracing::warn!(target: "app::update", code, "update check failed");
                if manual {
                    let dialog = handle
                        .dialog()
                        .message(check_error_message(code))
                        .title("开发者工具箱更新")
                        .kind(MessageDialogKind::Warning);
                    let _ = show_single_dialog(dialog, &manual_check, &cancellation).await;
                }
                continue;
            }
        };
        let version = stable_version(&candidate);
        if !manual && version.is_some() && skipped_version == version {
            continue;
        }
        tracing::info!(target: "app::update", version = %candidate, "new release available");
        let private = uses_private_repository(handle.config());
        let action = if private {
            "查看更新选项"
        } else {
            "查看发行页"
        };
        let message = format!("发现正式版 {candidate}，当前版本为 {current}。");
        const SKIP: &str = "跳过此版本";
        let dialog = handle
            .dialog()
            .message(message)
            .title("开发者工具箱有可用更新")
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::YesNoCancelCustom(
                action.into(),
                SKIP.into(),
                "稍后".into(),
            ));
        match show_single_dialog(dialog, &manual_check, &cancellation).await {
            Some(MessageDialogResult::Custom(button)) if button == action => {
                #[cfg(windows)]
                if private
                    && !offer_private_download(
                        &handle,
                        &page,
                        &candidate,
                        &manual_check,
                        &cancellation,
                    )
                    .await
                {
                    continue;
                }
                let destination = page.to_string();
                let cancelled = cancellation.clone();
                let opened = tokio::task::spawn_blocking(move || {
                    if cancelled.is_cancelled() {
                        return Ok(());
                    }
                    crate::infrastructure::platform::windows::port_processes::open_url(&destination)
                })
                .await;
                if !matches!(opened, Ok(Ok(()))) {
                    tracing::warn!(target: "app::update", code = "update.release_page_failed", "could not open release page");
                }
            }
            Some(MessageDialogResult::Custom(button)) if button == SKIP => {
                skipped_version = version;
                if let (Some(path), Some(version)) = (skipped_path.clone(), skipped_version.clone())
                {
                    let saved = tokio::task::spawn_blocking(move || {
                        crate::infrastructure::cloud_document_files::atomic_json(&path, &version)
                    })
                    .await;
                    if !matches!(saved, Ok(Ok(()))) {
                        tracing::warn!(target: "app::update", code = "update.skip_not_saved", "could not save skipped release");
                        let dialog = handle
                            .dialog()
                            .message("本次运行已跳过该版本，但无法保存更新偏好。")
                            .title("开发者工具箱更新")
                            .kind(MessageDialogKind::Warning);
                        let _ = show_single_dialog(dialog, &manual_check, &cancellation).await;
                    }
                }
            }
            _ => {}
        }
    }
}

async fn check_candidate<R: Runtime>(
    app: &AppHandle<R>,
    _page: &Url,
) -> Result<Option<(String, String)>, &'static str> {
    if uses_private_repository(app.config()) {
        #[cfg(windows)]
        {
            let version = &app.package_info().version;
            let current = (version.major, version.minor, version.patch);
            return private_github::check(_page, current)
                .await
                .map(|candidate| candidate.map(|candidate| (candidate, version.to_string())));
        }
        #[cfg(not(windows))]
        return Err("update.configuration");
    }
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        .version_comparator(|current, release| {
            release.version.pre.is_empty() && release.version.cmp_precedence(&current).is_gt()
        })
        .build()
        .map_err(|_| "update.configuration")?;
    updater
        .check()
        .await
        .map(|update| update.map(|data| (data.version, data.current_version.to_string())))
        .map_err(|_| "update.check_failed")
}

#[cfg(windows)]
async fn offer_private_download<R: Runtime>(
    app: &AppHandle<R>,
    page: &Url,
    version: &str,
    manual: &tokio::sync::Notify,
    cancellation: &CancellationToken,
) -> bool {
    use tauri::Manager;
    const DOWNLOAD: &str = "下载并验证";
    const VIEW: &str = "查看发行页";
    let dialog = app
        .dialog()
        .message("可以下载经过签名验证的 Windows 安装包，或在 GitHub 查看更新说明。")
        .title("开发者工具箱更新")
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            DOWNLOAD.into(),
            VIEW.into(),
            "关闭".into(),
        ));
    match show_single_dialog(dialog, manual, cancellation).await {
        Some(MessageDialogResult::Custom(choice)) if choice == VIEW => return true,
        Some(MessageDialogResult::Custom(choice)) if choice == DOWNLOAD => {}
        _ => return false,
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("保存签名更新安装包")
        .add_filter("Windows 安装程序", &["exe"])
        .set_file_name(format!("DeveloperToolbox-Setup-v{version}.exe"))
        .save_file(move |path| {
            let _ = sender.send(path);
        });
    let destination = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return false,
        result = receiver => match result.ok().flatten() {
            Some(tauri_plugin_dialog::FilePath::Path(path)) => path,
            _ => return false,
        }
    };
    let Some(pubkey) = update_public_key(app.config()) else {
        return false;
    };
    let current = &app.package_info().version;
    let services = app.state::<crate::app::AppState>();
    let task = services.tasks.register("main", "release_download");
    services
        .tasks
        .set_state(&task.id, crate::tasks::TaskState::Running);
    let stop_download = cancellation.child_token();
    let result = tokio::select! {
        biased;
        _ = task.cancellation.cancelled() => Err("update.download_cancelled"),
        _ = cancellation.cancelled() => Err("update.download_cancelled"),
        result = async {
            let _permit = services.blocking_slots.clone().acquire_owned().await.map_err(|_| "update.download_cancelled")?;
            private_github::download(page, version, (current.major, current.minor, current.patch), pubkey, &destination, &stop_download).await
        } => result,
    };
    stop_download.cancel();
    services.tasks.set_state(
        &task.id,
        match &result {
            Ok(_) => crate::tasks::TaskState::Completed,
            Err("update.download_cancelled") => crate::tasks::TaskState::Cancelled,
            Err(_) => crate::tasks::TaskState::Failed,
        },
    );
    services.tasks.remove(&task.id);
    // Coalesce requests made while the last confirmed release was downloading.
    let _ = manual.notified().now_or_never();
    match result {
        Ok(signature) => {
            tracing::info!(target: "app::update", operation_id = %task.id, version, "installer signature and product version verified");
            if let (Ok(root), Ok(id)) = (
                crate::application_data_dir(app),
                uuid::Uuid::parse_str(&task.id),
            ) {
                let page = page.clone();
                let version = version.to_owned();
                if !matches!(
                    tokio::task::spawn_blocking(move || receipt::record_download(
                        &root, &page, &version, id
                    ))
                    .await,
                    Ok(true)
                ) {
                    tracing::warn!(target: "app::update", %id, "download verified but its readiness receipt could not be saved");
                }
            }
            let id = match uuid::Uuid::parse_str(&task.id) {
                Ok(id) => id,
                Err(_) => return false,
            };
            services
                .release_checks
                .installer
                .lock()
                .replace(handoff::VerifiedInstaller {
                    id,
                    path: destination.clone(),
                    version: version.to_owned(),
                    signature,
                });
            let dialog = app.dialog().message("安装包已通过签名及版本校验。选择安装后，工具箱会检查未保存修改和运行中的任务，创建恢复点，然后原位安装并重启。")
                .title("更新安装包已下载")
                .buttons(MessageDialogButtons::YesNoCancelCustom("退出并安装".into(), "打开所在文件夹".into(), "稍后".into()));
            match show_single_dialog(dialog, manual, cancellation).await {
                Some(MessageDialogResult::Custom(choice)) if choice == "退出并安装" => {
                    let window = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        crate::app_lifecycle::request_update_exit(&window)
                    });
                }
                Some(MessageDialogResult::Custom(choice)) if choice == "打开所在文件夹" => {
                    if crate::infrastructure::cloud_document_files::ensure_safe_path(&destination)
                        .is_ok()
                    {
                        let _ =
                            crate::infrastructure::platform::windows::file_shell::open_reply_file(
                                &destination,
                                true,
                            );
                    }
                }
                _ => {}
            }
        }
        Err("update.download_cancelled") => {}
        Err(code) => {
            tracing::warn!(target: "app::update", operation_id = %task.id, code, "installer download failed");
            let dialog = app
                .dialog()
                .message(check_error_message(code))
                .title("更新安装包未下载")
                .kind(MessageDialogKind::Warning);
            let _ = show_single_dialog(dialog, manual, cancellation).await;
        }
    }
    false
}

fn check_error_message(code: &str) -> &'static str {
    match code {
        "update.github_credentials_missing" | "update.github_access_denied" => {
            "无法读取私有发行仓库。请从托盘配置或更新 GitHub 更新凭据。"
        }
        "update.github_credentials_invalid" => "请输入细粒度 GitHub Token。",
        "update.github_credentials_failed" => "无法访问 Windows 中保存的 GitHub 更新凭据。",
        "update.github_rate_limited" => "GitHub 暂时限制了更新请求，请稍后重试。",
        "update.github_assets_incomplete" => "GitHub 上的最新发行版缺少完整的 Windows 更新附件。",
        "update.signature_invalid" | "update.installer_version_invalid" => {
            "安装包的签名或程序版本校验失败。"
        }
        "update.destination_exists" => "保存位置已有同名文件，请选择其他文件名。",
        "update.destination_invalid" => "请选择可写入的本机文件夹及有效的 .exe 文件名。",
        "update.release_changed" => "GitHub 的最新发行版已有变化，请重新检查更新。",
        "update.download_failed" | "update.download_source_invalid" => {
            "无法下载完整的更新安装包，请稍后重试。"
        }
        _ => "暂时无法检查 GitHub 更新，请稍后重试。",
    }
}

async fn show_single_dialog<R: Runtime>(
    dialog: MessageDialogBuilder<R>,
    manual_check: &tokio::sync::Notify,
    cancellation: &CancellationToken,
) -> Option<MessageDialogResult> {
    if cancellation.is_cancelled() {
        return None;
    }
    let (sender, mut receiver) = tokio::sync::oneshot::channel();
    dialog.show_with_result(move |result| {
        let _ = sender.send(result);
    });
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => return None,
            _ = manual_check.notified() => {},
            result = &mut receiver => return result.ok(),
        }
    }
}

fn stable_version(version: &str) -> Option<String> {
    let version = version.split('+').next()?;
    let mut components = version.split('.');
    let major = components.next()?.parse::<u64>().ok()?;
    let minor = components.next()?.parse::<u64>().ok()?;
    let patch = components.next()?.parse::<u64>().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some(format!("{major}.{minor}.{patch}"))
}

fn load_skipped_version(path: &Path) -> Option<String> {
    crate::infrastructure::cloud_document_files::ensure_safe_path(path).ok()?;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    // A quoted stable release has three u64 fields, two dots and two quotes.
    const MAX_BYTES: usize = 3 * 20 + 2 + 2;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let version: String = serde_json::from_slice(&bytes).ok()?;
    stable_version(&version).filter(|normalized| normalized == &version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn notification_only_opens_the_configured_github_release_page() {
        let valid = "https://github.com/owner/windows-app/releases/latest/download/latest.json";
        let config = |endpoint: &str| json!({ "pubkey": "fixture", "endpoints": [endpoint] });
        assert_eq!(
            github_release_page(&config(valid)).unwrap().as_str(),
            "https://github.com/owner/windows-app/releases/latest"
        );
        for invalid in [
            "http://github.com/owner/app/releases/latest/download/latest.json",
            "https://github.com.example.org/owner/app/releases/latest/download/latest.json",
            "https://name@github.com/owner/app/releases/latest/download/latest.json",
            "https://github.com/owner/app/releases/latest/download/latest.json?next=1",
        ] {
            assert!(github_release_page(&config(invalid)).is_none());
        }
        assert!(github_release_page(&json!({ "pubkey": "", "endpoints": [valid] })).is_none());
    }

    #[test]
    fn skipped_version_round_trips_without_suppressing_a_new_release() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("skipped-release.v1.json");
        assert!(load_skipped_version(&path).is_none());
        let selected = stable_version("1.2.3+build.2026").unwrap();
        crate::infrastructure::cloud_document_files::atomic_json(&path, &selected).unwrap();
        assert_eq!(load_skipped_version(&path), stable_version("1.2.3+second"));
        assert_ne!(load_skipped_version(&path), stable_version("1.2.4"));
        std::fs::write(&path, b"\"1.2.3-rc.1\"").unwrap();
        assert!(load_skipped_version(&path).is_none());
    }
}
