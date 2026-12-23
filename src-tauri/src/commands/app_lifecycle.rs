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
pub fn request_application_close<R: Runtime>(
    window: WebviewWindow<R>,
    id: String,
    update_install_id: Option<String>,
) -> AppResult<()> {
    crate::app_lifecycle::request_close(window.app_handle(), window.label(), &id, update_install_id)
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowCloseDisposition {
    hidden: bool,
    update_install_id: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn hide_for_ai_schedules<R: Runtime>(
    can_hibernate: bool,
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<WindowCloseDisposition> {
    if window.label() != "main" || state.window_close_guard.consume_exit() {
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
            update_install_id,
        });
    }
    #[cfg(all(windows, feature = "desktop"))]
    {
        crate::app_lifecycle::hide_in_tray(&window, can_hibernate).map_err(|_| {
            crate::error::AppErrorDto::new("app.tray_failed", "无法创建托盘图标，窗口已保留")
        })?;
        Ok(WindowCloseDisposition {
            hidden: true,
            update_install_id: None,
        })
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = can_hibernate;
        Ok(WindowCloseDisposition {
            hidden: false,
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
    pub private_repository: bool,
    pub available: Option<ReleaseNote>,
}

#[derive(Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseUpdateChanged {
    pub open_panel: bool,
}

fn require_main<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "app.owner_mismatch",
            "仅主窗口可访问 Aier 更新",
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
        private_repository: false,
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

#[tauri::command]
#[specta::specta]
pub async fn install_release_update<R: Runtime>(
    window: WebviewWindow<R>,
    version: String,
) -> AppResult<()> {
    require_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    return window
        .state::<AppState>()
        .release_checks
        .install(window.app_handle(), &version)
        .await;
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = version;
        Err(updates_unavailable())
    }
}
