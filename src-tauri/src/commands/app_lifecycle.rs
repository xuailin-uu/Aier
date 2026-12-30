use crate::{app::AppState, error::AppResult};
use tauri::{Manager, Runtime, State, WebviewWindow};

#[tauri::command]
#[specta::specta]
pub fn record_frontend_performance<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    samples: Vec<crate::modules::ui_performance::UiPerformanceSample>,
) -> AppResult<()> {
    state.ui_performance.record(window.label(), &samples)
}

#[tauri::command]
#[specta::specta]
pub fn register_window_close_guard<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    state.window_close_guard.register(window.label())
}
#[tauri::command]
#[specta::specta]
pub fn release_window_close_guard<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state.window_close_guard.release(window.label(), &id)
}
#[tauri::command]
#[specta::specta]
pub async fn request_application_close<R: Runtime>(
    window: WebviewWindow<R>,
    id: String,
    update_install_id: Option<String>,
    administrator: Option<bool>,
) -> AppResult<()> {
    if administrator == Some(true) {
        require_main(&window)?;
        if update_install_id.is_some() {
            return Err(crate::error::AppErrorDto::new("app.restart_conflict", "请分别执行更新安装和管理员重启"));
        }
        #[cfg(all(windows, feature = "desktop"))]
        return crate::app_lifecycle::restart_as_administrator(window.app_handle(), &id).await;
        #[cfg(not(all(windows, feature = "desktop")))]
        return Err(crate::error::AppErrorDto::new("app.restart_unsupported", "当前平台不支持管理员重启"));
    }
    crate::app_lifecycle::request_close(window.app_handle(), window.label(), &id, update_install_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub fn take_deferred_draft_exit<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
    generation: String,
) -> AppResult<bool> {
    require_main(&window)?;
    Ok(state.window_close_guard.take_draft_exit(&id, &generation))
}

#[tauri::command]
#[specta::specta]
pub fn report_window_residency<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
    report: crate::app_lifecycle::residency::WindowReport,
) -> AppResult<bool> {
    require_main(&window)?;
    if !state.window_close_guard.owns(&id) {
        return Ok(false);
    }
    #[cfg(all(windows, feature = "desktop"))]
    return Ok(crate::app_lifecycle::report_window_residency(
        &window, id, report,
    ));
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = report;
        Ok(false)
    }
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowCloseDisposition {
    hidden: bool,
    generation: Option<String>,
    update_install_id: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn hide_for_ai_schedules<R: Runtime>(
    id: String,
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<WindowCloseDisposition> {
    require_main(&window)?;
    if !state.window_close_guard.owns(&id) {
        return Err(crate::error::AppErrorDto::new(
            "app.stale_close_guard",
            "退出保护已变化，请重试",
        ));
    }
    if state.window_close_guard.consume_exit() {
        #[cfg(all(windows, feature = "desktop"))]
        let update_install_id = if window.label() == "main" {
            crate::app_lifecycle::take_update_exit(&state)
        } else {
            None
        };
        #[cfg(not(all(windows, feature = "desktop")))]
        let update_install_id = None;
        return Ok(WindowCloseDisposition {
            hidden: false,
            generation: None,
            update_install_id,
        });
    }
    #[cfg(all(windows, feature = "desktop"))]
    {
        let failure =
            || crate::error::AppErrorDto::new("app.tray_failed", "无法创建托盘图标，窗口已保留");
        let (send, receive) = tokio::sync::oneshot::channel();
        let main = window.clone();
        window
            .run_on_main_thread(move || {
                let generation = main
                    .state::<AppState>()
                    .window_close_guard
                    .owns(&id)
                    .then(|| crate::app_lifecycle::hide_in_tray(&main).ok())
                    .flatten();
                let _ = send.send(generation);
            })
            .map_err(|_| failure())?;
        let generation = receive.await.ok().flatten().ok_or_else(failure)?;
        Ok(WindowCloseDisposition {
            hidden: true,
            generation: Some(generation),
            update_install_id: None,
        })
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        Ok(WindowCloseDisposition {
            hidden: false,
            generation: None,
            update_install_id: None,
        })
    }
}

#[derive(Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNote {
    pub version: String,
    pub body: Option<String>,
    pub published_at: Option<String>,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseHistory {
    pub releases: Vec<ReleaseNote>,
    pub next_page: Option<u32>,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseUpdateStatus {
    pub current_version: String,
    pub enabled: bool,
    pub available: Option<ReleaseNote>,
}

#[derive(Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseUpdateChanged {
    pub open_panel: bool,
}

pub(super) fn require_main<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "app.owner_mismatch",
            "仅主窗口可执行此操作",
        ));
    }
    Ok(())
}

#[cfg(not(all(windows, feature = "desktop")))]
fn updates_unavailable() -> crate::error::AppErrorDto {
    crate::error::AppErrorDto::new("update.configuration", "当前版本未配置 Windows 更新源")
}

#[tauri::command]
#[specta::specta]
pub fn get_release_update_status<R: Runtime>(
    window: WebviewWindow<R>,
) -> AppResult<ReleaseUpdateStatus> {
    require_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    return Ok(window
        .state::<AppState>()
        .release_checks
        .status(window.app_handle()));
    #[cfg(not(all(windows, feature = "desktop")))]
    Ok(ReleaseUpdateStatus {
        current_version: window.package_info().version.to_string(),
        enabled: false,
        available: None,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn check_release_update<R: Runtime>(
    window: WebviewWindow<R>,
) -> AppResult<ReleaseUpdateStatus> {
    require_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    return window
        .state::<AppState>()
        .release_checks
        .check_now(window.app_handle())
        .await;
    #[cfg(not(all(windows, feature = "desktop")))]
    Err(updates_unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn list_release_history<R: Runtime>(
    window: WebviewWindow<R>,
    page: u32,
) -> AppResult<ReleaseHistory> {
    require_main(&window)?;
    if page == 0 {
        return Err(crate::error::AppErrorDto::new(
            "update.invalid_page",
            "更新日志页码无效",
        ));
    }
    #[cfg(all(windows, feature = "desktop"))]
    return window
        .state::<AppState>()
        .release_checks
        .history(window.app_handle(), page)
        .await;
    #[cfg(not(all(windows, feature = "desktop")))]
    Err(updates_unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn skip_release_update<R: Runtime>(
    window: WebviewWindow<R>,
    version: String,
) -> AppResult<()> {
    require_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    return window
        .state::<AppState>()
        .release_checks
        .skip(window.app_handle(), &version)
        .await;
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = version;
        Err(updates_unavailable())
    }
}

#[derive(Clone, serde::Serialize, specta::Type)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum ReleaseUpdateProgress {
    Downloading { downloaded: u64, total: u64 },
    Verifying,
    PreparingInstall,
}

#[tauri::command]
#[specta::specta]
pub async fn install_release_update<R: Runtime>(
    window: WebviewWindow<R>,
    version: String,
    on_progress: tauri::ipc::Channel<ReleaseUpdateProgress>,
) -> AppResult<()> {
    require_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    return window
        .state::<AppState>()
        .release_checks
        .install(window.app_handle(), &version, |progress| {
            // A closed progress view must not invalidate a verified installation.
            let _ = on_progress.send(progress);
        })
        .await;
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = (version, on_progress);
        Err(updates_unavailable())
    }
}

#[derive(Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct TrayActivated {}

#[tauri::command]
#[specta::specta]
pub fn take_tray_activation<R: Runtime>(
    window: WebviewWindow<R>,
    acknowledged_id: Option<String>,
) -> AppResult<Option<crate::tasks::TrayActivation>> {
    require_main(&window)?;
    let navigation = window
        .try_state::<crate::tasks::TaskCompletionNavigation>()
        .ok_or_else(|| crate::error::AppErrorDto::new("app.closing", "应用正在退出"))?;
    Ok(navigation.next(acknowledged_id.as_deref()))
}

#[tauri::command]
#[specta::specta]
pub async fn sync_tray_theme<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    theme: crate::infrastructure::appearance_package::AppearanceTheme,
) -> AppResult<()> {
    require_main(&window)?;
    let pref = state.tray_theme.clone();
    if !pref.select(theme) {
        return Ok(());
    }
    let permit = state
        .blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| crate::error::AppErrorDto::new("app.closing", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        pref.flush()
    })
    .await
    .map_err(|_| crate::error::AppErrorDto::new("tray.theme_write", "未能写入托盘主题"))?
}
