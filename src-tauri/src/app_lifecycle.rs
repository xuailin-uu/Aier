use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
};
use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Runtime};

struct Registration {
    id: String,
    requested: bool,
}
// One main-window UI close guard. Tokens make stale StrictMode/unmount cleanup
// unable to remove a newer listener; no callbacks or unbounded registrations.
#[derive(Default)]
pub struct WindowCloseGuard {
    #[cfg(all(windows, feature = "desktop"))]
    idle: Mutex<Option<tokio_util::sync::CancellationToken>>,
    #[cfg(all(windows, feature = "desktop"))]
    sleeping: std::sync::atomic::AtomicBool,
    exit: std::sync::atomic::AtomicBool,
    #[cfg(all(windows, feature = "desktop"))]
    update_exit: Mutex<Option<(uuid::Uuid, std::time::Instant)>>,
    registration: Mutex<Option<Registration>>,
}
impl WindowCloseGuard {
    pub fn consume_exit(&self) -> bool {
        self.exit.swap(false, std::sync::atomic::Ordering::AcqRel)
    }
    fn owner(owner: &str) -> AppResult<()> {
        if owner != "main" {
            return Err(AppErrorDto::new(
                "app.owner_mismatch",
                "仅主窗口可管理退出保护",
            ));
        }
        Ok(())
    }
    pub fn register(&self, owner: &str) -> AppResult<String> {
        Self::owner(owner)?;
        let mut registration = self.registration.lock();
        if registration.as_ref().is_some_and(|value| value.requested) {
            return Err(AppErrorDto::new("app.closing", "应用正在退出"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        *registration = Some(Registration {
            id: id.clone(),
            requested: false,
        });
        Ok(id)
    }
    pub fn release(&self, owner: &str, id: &str) -> AppResult<()> {
        Self::owner(owner)?;
        let mut registration = self.registration.lock();
        if registration
            .as_ref()
            .is_some_and(|value| value.id == id && !value.requested)
        {
            *registration = None;
        }
        Ok(())
    }
    pub fn is_registered(&self) -> bool {
        self.registration.lock().is_some()
    }
    fn begin(&self, owner: &str, id: &str) -> AppResult<bool> {
        Self::owner(owner)?;
        let mut registration = self.registration.lock();
        let value = registration
            .as_mut()
            .filter(|value| value.id == id)
            .ok_or_else(|| AppErrorDto::new("app.stale_close_guard", "退出保护已变化，请重试"))?;
        if value.requested {
            return Ok(false);
        }
        value.requested = true;
        Ok(true)
    }
    fn retry(&self, id: &str) {
        if let Some(value) = self
            .registration
            .lock()
            .as_mut()
            .filter(|value| value.id == id)
        {
            value.requested = false;
        }
    }
}

pub fn request_close<R: Runtime>(
    app: &AppHandle<R>,
    owner: &str,
    id: &str,
    update_id: Option<String>,
) -> AppResult<()> {
    if !app
        .state::<AppState>()
        .window_close_guard
        .begin(owner, id)?
    {
        return Ok(());
    }
    #[cfg(all(windows, feature = "desktop"))]
    if let Some(update_id) = update_id {
        let result = begin_update_close(app, &update_id);
        if result.is_err() {
            app.state::<AppState>().window_close_guard.retry(id);
        }
        return result;
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    if update_id.is_some() {
        app.state::<AppState>().window_close_guard.retry(id);
        return Err(AppErrorDto::new(
            "update.unsupported_platform",
            "此平台无法执行 Windows 覆盖安装",
        ));
    }
    let handle = app.clone();
    let token = id.to_owned();
    let result = app.run_on_main_thread(move || {
        let state = handle.state::<AppState>();
        // Keep the window alive until the existing bounded shutdown drains all
        // workers. A cancelled UI confirmation never reaches this operation.
        state.shutdown();
        if let Some(window) = handle.get_webview_window("main")
            && window.destroy().is_err()
        {
            state.window_close_guard.retry(&token);
            tracing::error!("main window destruction failed after application shutdown");
            return;
        }
        // Destroying the last WebView does not always end the native event
        // loop (for example after a native modal window). Workers are drained
        // above; explicitly finish the application rather than leaving a
        // background process holding its executable and database handles.
        handle.exit(0);
    });
    if result.is_err() {
        app.state::<AppState>().window_close_guard.retry(id);
        return Err(AppErrorDto::new(
            "app.close_failed",
            "无法安排应用退出，请重试",
        ));
    }
    Ok(())
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn request_update_exit<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    let Some(id) = state.release_checks.prepared_id() else {
        app.dialog()
            .message("请先检查更新并下载经过校验的安装包。")
            .title("开发者工具箱更新")
            .show(|_| {});
        return;
    };
    restore(app);
    let Some(main) = app
        .get_webview_window("main")
        .filter(|_| guard.is_registered())
    else {
        app.dialog()
            .message("主窗口还在准备退出保护。窗口就绪后可从托盘选择安装已验证的更新。")
            .title("开发者工具箱更新")
            .kind(MessageDialogKind::Warning)
            .show(|_| {});
        return;
    };
    {
        let mut intent = guard.update_exit.lock();
        if intent.is_some() {
            return;
        }
        *intent = Some((id, std::time::Instant::now()));
        guard.exit.store(true, std::sync::atomic::Ordering::Release);
    }
    if main.close().is_err() {
        guard.update_exit.lock().take();
        guard.consume_exit();
        app.dialog()
            .message("无法请求主窗口安全退出，请重试。")
            .title("开发者工具箱更新")
            .kind(MessageDialogKind::Warning)
            .show(|_| {});
    }
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn take_update_exit(state: &AppState) -> Option<String> {
    state
        .window_close_guard
        .update_exit
        .lock()
        .take()
        .filter(|(_, requested)| requested.elapsed() <= std::time::Duration::from_secs(5))
        .map(|(id, _)| id.to_string())
}

#[cfg(all(windows, feature = "desktop"))]
fn begin_update_close<R: Runtime>(app: &AppHandle<R>, id: &str) -> AppResult<()> {
    use crate::release_updates::{handoff, update_public_key};
    let state = app.state::<AppState>();
    let id = uuid::Uuid::parse_str(id)
        .map_err(|_| handoff::handoff_error("update.invalid_operation"))?;
    if !state.tasks.active_counts().is_empty() {
        return Err(AppErrorDto::new(
            "update.tasks_active",
            "请先完成或停止正在执行的任务，再从托盘安装已验证的更新。",
        ));
    }
    let profile = crate::application_data_dir(app)
        .map_err(|_| handoff::handoff_error("storage.profile_path"))?;
    let product = app
        .config()
        .product_name
        .clone()
        .ok_or_else(|| handoff::handoff_error("update.installation_unknown"))?;
    let key = update_public_key(app.config())
        .ok_or_else(|| handoff::handoff_error("update.signature_invalid"))?
        .to_owned();
    let installer = state
        .release_checks
        .take_installer(id)
        .ok_or_else(|| handoff::handoff_error("update.installer_unavailable"))?;
    let version = app.package_info().version.to_string();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let state = handle.state::<AppState>();
        if !state.drain_for_shutdown() {
            show_update_stop(
                &handle,
                &handoff::handoff_error("update.shutdown_incomplete"),
            );
            return;
        }
        if let Some(main) = handle.get_webview_window("main") {
            let _ = main.hide();
        }
        tauri::async_runtime::spawn(async move {
            match handoff::launch(profile, installer, product, version, key).await {
                Ok(()) => handle.exit(0),
                Err(error) => show_update_stop(&handle, &error),
            }
        });
    })
    .map_err(|_| handoff::handoff_error("update.close_request_failed"))
}

#[cfg(all(windows, feature = "desktop"))]
fn show_update_stop<R: Runtime>(app: &AppHandle<R>, error: &AppErrorDto) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    tracing::warn!(target: "app::update", code = %error.code, request_id = %error.request_id, "in-app installation stopped");
    let handle = app.clone();
    app.dialog()
        .message(format!("{}\n\n错误码 {}", error.message, error.code))
        .title("开发者工具箱更新")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "重新打开".into(),
            "退出".into(),
        ))
        .show(move |reopen| {
            if reopen {
                handle.request_restart();
            } else {
                handle.exit(1);
            }
        });
}

#[cfg(all(windows, feature = "desktop"))]
pub fn hide_in_tray<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    can_hibernate: bool,
) -> tauri::Result<()> {
    use tauri::{
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    };
    let app = window.app_handle();
    if app.tray_by_id("ai-schedules").is_none() {
        let show = MenuItem::with_id(
            app,
            "schedules-show",
            "打开开发者工具箱",
            true,
            None::<&str>,
        )?;
        let quit = MenuItem::with_id(
            app,
            "schedules-exit",
            "退出并停止后台任务",
            true,
            None::<&str>,
        )?;
        let backup = MenuItem::with_id(
            app,
            "app-schedule-backup",
            "下次启动时备份本地数据",
            true,
            None::<&str>,
        )?;
        let cancel_backup = MenuItem::with_id(
            app,
            "app-cancel-backup",
            "取消待执行的备份",
            true,
            None::<&str>,
        )?;
        let recover = MenuItem::with_id(
            app,
            "app-recovery-copy",
            "从备份创建恢复副本",
            true,
            None::<&str>,
        )?;
        let restore_profile = MenuItem::with_id(
            app,
            "app-restore-profile",
            "从备份恢复本地档案",
            true,
            None::<&str>,
        )?;
        let cancel_restore = MenuItem::with_id(
            app,
            "app-cancel-restore",
            "取消待执行的档案恢复",
            true,
            None::<&str>,
        )?;
        let export_prompts = MenuItem::with_id(
            app,
            "app-export-prompts",
            "导出提示词数据包",
            true,
            None::<&str>,
        )?;
        let import_prompts = MenuItem::with_id(
            app,
            "app-import-prompts",
            "导入提示词数据包",
            true,
            None::<&str>,
        )?;
        let export_connections = MenuItem::with_id(
            app,
            "app-export-database-connections",
            "导出数据库连接数据包",
            true,
            None::<&str>,
        )?;
        let import_connections = MenuItem::with_id(
            app,
            "app-import-database-connections",
            "导入数据库连接数据包",
            true,
            None::<&str>,
        )?;
        let menu = Menu::with_items(
            app,
            &[
                &show,
                &backup,
                &cancel_backup,
                &recover,
                &restore_profile,
                &cancel_restore,
                &export_prompts,
                &import_prompts,
                &export_connections,
                &import_connections,
                &quit,
            ],
        )?;
        if app.state::<AppState>().restoration_review {
            let review = MenuItem::with_id(
                app,
                "app-restore-review",
                "已核对档案，重新启用后台任务",
                true,
                None::<&str>,
            )?;
            menu.insert(&review, 1)?;
        }
        if app.state::<AppState>().release_checks.is_enabled() {
            let check =
                MenuItem::with_id(app, "app-check-updates", "检查更新", true, None::<&str>)?;
            menu.insert(&check, 1)?;
            if crate::release_updates::uses_private_repository(app.config()) {
                let install = MenuItem::with_id(
                    app,
                    "app-install-update",
                    "安装已验证的更新",
                    true,
                    None::<&str>,
                )?;
                menu.insert(&install, 2)?;
                let credentials = MenuItem::with_id(
                    app,
                    "app-update-access",
                    "配置 GitHub 更新凭据",
                    true,
                    None::<&str>,
                )?;
                menu.insert(&credentials, 3)?;
            }
        }
        let mut tray = TrayIconBuilder::with_id("ai-schedules")
            .tooltip("开发者工具箱 · 后台运行")
            .menu(&menu)
            .show_menu_on_left_click(false);
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone())
        }
        tray.on_menu_event(|app, event| match event.id().as_ref() {
            "schedules-show" => {
                restore(app);
            }
            "app-check-updates" => {
                app.state::<AppState>().release_checks.check_now();
            }
            "app-install-update" => request_update_exit(app),
            "app-update-access" => app
                .state::<AppState>()
                .release_checks
                .configure_private_access(app),
            "app-schedule-backup" => change_backup_request(app, true),
            "app-cancel-backup" => change_backup_request(app, false),
            "app-recovery-copy" => app.state::<AppState>().recovery_copies.start(app),
            "app-restore-profile" => app.state::<AppState>().restore_tasks.start(app),
            "app-cancel-restore" => crate::recovery_restore::cancel_pending(app),
            "app-restore-review" => crate::recovery_restore::finish_review(app),
            "app-export-prompts" => app
                .state::<AppState>()
                .portable_transfers
                .start(app, crate::portable_transfers::Dataset::Prompts, crate::portable_transfers::Direction::Export),
            "app-import-prompts" => app
                .state::<AppState>()
                .portable_transfers
                .start(app, crate::portable_transfers::Dataset::Prompts, crate::portable_transfers::Direction::Import),
            "app-export-database-connections" => app
                .state::<AppState>()
                .portable_transfers
                .start(app, crate::portable_transfers::Dataset::DatabaseConnections, crate::portable_transfers::Direction::Export),
            "app-import-database-connections" => app
                .state::<AppState>()
                .portable_transfers
                .start(app, crate::portable_transfers::Dataset::DatabaseConnections, crate::portable_transfers::Direction::Import),
            "schedules-exit" => {
                if app.state::<AppState>().window_close_guard.sleeping()
                    && app.get_webview_window("main").is_none()
                {
                    app.state::<AppState>().shutdown();
                    app.exit(0);
                    return;
                }
                restore(app);
                if let Some(main) = app.get_webview_window("main") {
                    let state = app.state::<AppState>();
                    state
                        .window_close_guard
                        .exit
                        .store(true, std::sync::atomic::Ordering::Release);
                    if main.close().is_err() {
                        state.window_close_guard.consume_exit();
                    }
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                restore(tray.app_handle());
            }
        })
        .build(app)?;
    }
    let state = app.state::<AppState>();
    state.ai_chat.set_window_hidden(true);
    if let Err(error) = window.hide() {
        state.ai_chat.set_window_hidden(false);
        return Err(error);
    }
    let _ = app.run_on_main_thread(|| {
        crate::infrastructure::platform::windows::side_browser::native::clear();
    });
    let token = tokio_util::sync::CancellationToken::new();
    if let Some(old) = state.window_close_guard.idle.lock().replace(token.clone()) {
        old.cancel()
    }
    tracing::info!(target:"app::performance",can_hibernate,active=?state.tasks.active_counts(),"window hidden");
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        for seconds in [15, 105] {
            tokio::select! {_=token.cancelled()=>return,_=tokio::time::sleep(std::time::Duration::from_secs(seconds))=>{}}
            let guard = token.clone();
            let app = handle.clone();
            if handle
                .run_on_main_thread(move || {
                    if guard.is_cancelled() {
                        return;
                    }
                    let Some(main) = app.get_webview_window("main") else {
                        return;
                    };
                    if main.is_visible().unwrap_or(true) {
                        return;
                    }
                    if seconds == 15 {
                        memory_target(&main, true);
                        return;
                    }
                    if !can_hibernate {
                        return;
                    }
                    let state = app.state::<AppState>();
                    let owner = &state.window_close_guard;
                    if owner
                        .registration
                        .lock()
                        .as_ref()
                        .is_none_or(|r| r.requested)
                    {
                        return;
                    }
                    owner
                        .sleeping
                        .store(true, std::sync::atomic::Ordering::Release);
                    if main.destroy().is_err() {
                        owner
                            .sleeping
                            .store(false, std::sync::atomic::Ordering::Release);
                        tracing::warn!("could not release hidden webview");
                    }
                })
                .is_err()
            {
                return;
            }
            if !can_hibernate {
                return;
            }
        }
    });
    Ok(())
}

#[cfg(all(windows, feature = "desktop"))]
fn change_backup_request<R: Runtime>(app: &AppHandle<R>, schedule: bool) {
    use crate::infrastructure::desktop_profile::DesktopProfile;
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

    // Keep queue edits ordered with other native tray events. The files contain only
    // an operation ID. SQLite and the companion files are read at the next startup.
    let profile = app.state::<DesktopProfile>();
    let result = if schedule {
        profile.schedule_backup().map(|backup_id| {
            tracing::info!(target: "app::storage", %backup_id, "manual backup requested");
            "下次启动工具箱时会先备份本地数据库及应用拥有的附件和配置。请通过托盘正常退出后重新打开。"
        })
    } else {
        profile.clear_backup_request().map(|()| {
            tracing::info!(target: "app::storage", "pending manual backup cancelled");
            "已清除待执行的备份请求。"
        })
    };
    let (message, kind) = match result {
        Ok(message) => (message.to_owned(), MessageDialogKind::Info),
        Err(error) => (
            format!("{}\n\n错误码 {}", error.message, error.code),
            MessageDialogKind::Warning,
        ),
    };
    app.dialog()
        .message(message)
        .title("本地数据备份")
        .kind(kind)
        .show(|_| {});
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn report_scheduled_backup<R: Runtime>(
    app: &AppHandle<R>,
    profile: &std::path::Path,
    result: AppResult<Option<uuid::Uuid>>,
) {
    use crate::infrastructure::{
        cloud_document_files::ensure_safe_path, platform::windows::file_shell,
    };
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    match result {
        Ok(None) => {}
        Ok(Some(backup_id)) => {
            let folder = profile
                .join("database-recovery")
                .join(format!("manual-{backup_id}"));
            app.dialog()
                .message(format!("本地数据备份已完成并通过校验。\n\n备份编号 {backup_id}"))
                .title("本地数据备份")
                .buttons(MessageDialogButtons::OkCancelCustom("打开备份目录".into(), "关闭".into()))
                .show(move |open| {
                    if open && ensure_safe_path(&folder).is_ok() && folder.is_dir()
                        && file_shell::open_reply_file(&folder, false).is_err()
                    {
                        tracing::warn!(target: "app::storage", %backup_id, code = "storage.recovery_directory_open", "could not open manual backup directory");
                    }
                });
        }
        Err(error) => {
            tracing::warn!(target: "app::storage", code = %error.code, request_id = %error.request_id, "scheduled backup failed");
            app.dialog()
                .message(format!(
                    "{}\n\n错误码 {}\n可从托盘取消待执行的备份。",
                    error.message, error.code
                ))
                .title("本地数据备份未完成")
                .kind(MessageDialogKind::Warning)
                .show(|_| {});
        }
    }
}

#[cfg(all(windows, feature = "desktop"))]
impl WindowCloseGuard {
    pub(crate) fn sleeping(&self) -> bool {
        self.sleeping.load(std::sync::atomic::Ordering::Acquire)
    }
    pub(crate) fn stop_idle(&self) {
        if let Some(token) = self.idle.lock().take() {
            token.cancel()
        }
    }
    pub(crate) fn released(&self) {
        self.registration.lock().take();
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn memory_target<R: Runtime>(main: &tauri::WebviewWindow<R>, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use wv_core::Interface;
    let _ = main.with_webview(move |view| {
        // SAFETY: the controller is borrowed on its UI thread. Older runtimes
        // can reject the optional interface without affecting the window.
        unsafe {
            if let Ok(web) = view
                .controller()
                .CoreWebView2()
                .and_then(|v| v.cast::<ICoreWebView2_19>())
            {
                let _ = web.SetMemoryUsageTargetLevel(if low {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                });
            }
        }
    });
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn restore<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    guard.stop_idle();
    let main = if let Some(main) = app.get_webview_window("main") {
        main
    } else if guard.sleeping() {
        let Some(config) = app.config().app.windows.iter().find(|c| c.label == "main") else {
            return;
        };
        match tauri::WebviewWindowBuilder::from_config(app, config)
            .and_then(|builder| builder.build())
        {
            Ok(window) => window,
            Err(_) => {
                tracing::error!("tray restore failed");
                return;
            }
        }
    } else {
        return;
    };
    if main.show().is_err() {
        return;
    }
    guard
        .sleeping
        .store(false, std::sync::atomic::Ordering::Release);
    state.ai_chat.set_window_hidden(false);
    memory_target(&main, false);
    let _ = main.unminimize();
    let _ = main.set_focus();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_guard_owns_one_token_and_stale_cleanup_cannot_remove_new_listener() {
        let guard = WindowCloseGuard::default();
        let first = guard.register("main").expect("register");
        let second = guard.register("main").expect("replace");
        guard.release("main", &first).expect("stale cleanup");
        assert!(guard.is_registered());
        assert!(guard.begin("main", &first).is_err());
        assert!(guard.begin("main", &second).expect("close"));
        assert!(!guard.begin("main", &second).expect("idempotent close"));
        guard
            .release("main", &second)
            .expect("pending cannot release");
        assert!(guard.is_registered());
        guard.retry(&second);
        guard.release("main", &second).expect("cleanup");
        assert!(!guard.is_registered());
    }
    #[test]
    fn other_windows_cannot_register_release_or_close_main_window() {
        let guard = WindowCloseGuard::default();
        let token = guard.register("main").expect("register");
        assert_eq!(
            guard.register("other").expect_err("owner").code,
            "app.owner_mismatch"
        );
        assert!(guard.release("other", &token).is_err());
        assert!(guard.begin("other", &token).is_err());
        assert!(guard.is_registered());
    }
}
