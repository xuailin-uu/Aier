use tauri::{Runtime, State, WebviewWindow};

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    infrastructure::appearance_package::PortableAppearance,
};

#[tauri::command]
#[specta::specta]
pub async fn export_appearance<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    settings: PortableAppearance,
) -> AppResult<bool> {
    #[cfg(all(windows, feature = "desktop"))]
    return session(&window, &state, Some(settings))
        .await
        .map(|result| result.is_some());
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = (window, state, settings);
        Err(AppErrorDto::new(
            "appearance.platform",
            "当前平台无法导出外观设置数据包",
        ))
    }
}

#[tauri::command]
#[specta::specta]
pub async fn read_appearance<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<Option<PortableAppearance>> {
    #[cfg(all(windows, feature = "desktop"))]
    return session(&window, &state, None).await;
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = (window, state);
        Err(AppErrorDto::new(
            "appearance.platform",
            "当前平台无法导入外观设置数据包",
        ))
    }
}

#[cfg(all(windows, feature = "desktop"))]
async fn session<R: Runtime>(
    window: &WebviewWindow<R>,
    state: &AppState,
    settings: Option<PortableAppearance>,
) -> AppResult<Option<PortableAppearance>> {
    use tauri::Manager;
    use tauri_plugin_dialog::{DialogExt, FilePath};

    use crate::{infrastructure::appearance_package::file, tasks::TaskState};

    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "appearance.window",
            "请在主窗口操作外观设置",
        ));
    }
    let app = window.app_handle();
    let profile = crate::application_data_dir(app)
        .map_err(|_| AppErrorDto::new("appearance.profile", "本地档案目录不可用"))?;
    let task = state.tasks.register(window.label(), "appearance_transfer");
    state.tasks.set_state(&task.id, TaskState::Running);
    let result: AppResult<Option<PortableAppearance>> = async {
        let (send, receive) = tokio::sync::oneshot::channel();
        let callback = move |selected| { let _ = send.send(selected); };
        let dialog = app.dialog().file().add_filter("外观设置数据包", &["json"]);
        if settings.is_some() {
            dialog.set_title("导出外观设置").set_file_name("DeveloperToolbox-Appearance.json").save_file(callback);
        } else {
            dialog.set_title("选择外观设置数据包").pick_file(callback);
        }
        let selected = tokio::select! {
            _ = task.cancellation.cancelled() => return Ok(None),
            value = receive => value.ok().flatten(),
        };
        let Some(FilePath::Path(path)) = selected else { return Ok(None); };
        let permit = tokio::select! {
            _ = task.cancellation.cancelled() => return Ok(None),
            value = state.blocking_slots.clone().acquire_owned() => value.map_err(|_| AppErrorDto::new("appearance.closing", "工具箱正在关闭"))?,
        };
        let cancellation = task.cancellation.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if cancellation.is_cancelled() {
                return Ok(None);
            }
            if let Some(value) = settings {
                crate::portable_transfers::validate_export_path(&path, &profile)?;
                file::write(&path, value)?;
                Ok(Some(value))
            } else {
                file::read(&path).map(Some)
            }
        }).await.map_err(|_| AppErrorDto::new("appearance.transfer_failed", "外观设置数据包操作未能完成"))?
    }.await;
    state.tasks.set_state(
        &task.id,
        match &result {
            Ok(Some(_)) => TaskState::Completed,
            Ok(None) => TaskState::Cancelled,
            Err(_) => TaskState::Failed,
        },
    );
    state.tasks.remove(&task.id);
    if let Err(error) = &result {
        tracing::warn!(target: "app::storage", operation_id = %task.id, code = %error.code, "appearance transfer stopped");
    }
    result
}
