use std::{sync::Arc, time::Duration};

use parking_lot::Mutex;
use tauri::{AppHandle, Runtime, Url};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::UpdaterExt;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(crate) struct ReleaseChecks {
    cancellation: CancellationToken,
    manual_check: Arc<tokio::sync::Notify>,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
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
        let cancellation = self.cancellation.clone();
        *worker = Some(tauri::async_runtime::spawn(check_periodically(
            handle,
            page,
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
    cancellation: CancellationToken,
    manual_check: Arc<tokio::sync::Notify>,
) {
    let mut delay = Duration::from_secs(30);
    let mut prompted_version = None;
    loop {
        let manual = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            _ = manual_check.notified() => true,
            _ = tokio::time::sleep(delay) => false,
        };
        delay = Duration::from_secs(12 * 60 * 60);
        let updater = match handle
            .updater_builder()
            .timeout(Duration::from_secs(15))
            .version_comparator(|current, release| {
                release.version.pre.is_empty() && release.version > current
            })
            .build()
        {
            Ok(updater) => updater,
            Err(_) => {
                tracing::warn!(target: "app::update", code = "update.configuration", "update checker unavailable");
                return;
            }
        };
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            result = updater.check() => result
        };
        let update = match result {
            Ok(Some(update)) => update,
            Ok(None) => {
                if manual {
                    handle
                        .dialog()
                        .message("当前已是最新正式版。")
                        .title("开发者工具箱更新")
                        .show(|_| {});
                }
                continue;
            }
            Err(_) => {
                tracing::warn!(target: "app::update", code = "update.check_failed", "update check failed");
                if manual {
                    handle
                        .dialog()
                        .message("暂时无法检查 GitHub 更新，请稍后重试。")
                        .title("开发者工具箱更新")
                        .kind(MessageDialogKind::Warning)
                        .show(|_| {});
                }
                continue;
            }
        };
        if !manual && prompted_version.as_ref() == Some(&update.version) {
            continue;
        }
        prompted_version = Some(update.version.clone());
        tracing::info!(target: "app::update", version = %update.version, "new release available");
        let message = format!(
            "发现正式版 {}，当前版本为 {}。可前往 GitHub 发行页查看更新说明和 Windows 安装包。",
            update.version, update.current_version
        );
        let destination = page.to_string();
        let cancelled = cancellation.clone();
        handle
            .dialog()
            .message(message)
            .title("开发者工具箱有可用更新")
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "查看发行页".into(),
                "稍后".into(),
            ))
            .show(move |open| {
                if open
                    && !cancelled.is_cancelled()
                    && crate::infrastructure::platform::windows::port_processes::open_url(
                        &destination,
                    )
                    .is_err()
                {
                    tracing::warn!(target: "app::update", code = "update.release_page_failed", "could not open release page");
                }
            });
    }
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
}
