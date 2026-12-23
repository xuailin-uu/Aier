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
