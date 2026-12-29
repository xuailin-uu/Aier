use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
};
use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Runtime};

pub(crate) mod residency;
#[cfg(all(windows, feature = "desktop"))]
use residency::host::{Action, Hidden, LOW_AFTER, Open, Phase, RELEASE_AFTER};
#[cfg(all(windows, feature = "desktop"))]
use residency::{WindowReport, WindowResidencyChanged};
#[cfg(all(windows, feature = "desktop"))]
use tauri_specta::Event;

struct Registration {
    id: String,
    requested: bool,
}
// One main-window UI close guard. Tokens make stale StrictMode/unmount cleanup
// unable to remove a newer listener; no callbacks or unbounded registrations.
#[derive(Default)]
pub struct WindowCloseGuard {
    #[cfg(all(windows, feature = "desktop"))]
    phase: Mutex<Phase>,
    #[cfg(all(windows, feature = "desktop"))]
    minimized: std::sync::atomic::AtomicBool,
    exit: std::sync::atomic::AtomicBool,
    draft_exit: Mutex<Option<uuid::Uuid>>,
    restoring_draft: Mutex<Option<uuid::Uuid>>,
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
    pub(crate) fn owns(&self, id: &str) -> bool {
        self.registration
            .lock()
            .as_ref()
            .is_some_and(|record| !record.requested && record.id == id)
    }
    pub(crate) fn hiding(&self, generation: &str) -> bool {
        #[cfg(all(windows, feature = "desktop"))]
        return matches!(&*self.phase.lock(), Phase::Hidden(h) if h.generation.to_string() == generation);
        #[cfg(not(all(windows, feature = "desktop")))]
        {
            let _ = generation;
            false
        }
    }
    pub(crate) fn take_draft_exit(&self, id: &str, generation: &str) -> bool {
        if !self.owns(id) {
            return false;
        }
        let Ok(generation) = uuid::Uuid::parse_str(generation) else {
            return false;
        };
        self.restoring_draft
            .lock()
            .take_if(|pending| *pending == generation);
        self.draft_exit
            .lock()
            .take_if(|pending| *pending == generation)
            .is_some()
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
    schedule_exit(app, id, || true)
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) async fn restart_as_administrator<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
) -> AppResult<()> {
    use crate::infrastructure::platform::windows::administrator;
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    if !guard.begin("main", id)? {
        return Err(AppErrorDto::new("app.closing", "应用正在退出"));
    }
    let result = async {
        let check = || {
            if state.tasks.has_update_blockers() || state.view_handoffs.has_unsaved() {
                return Err(AppErrorDto::new(
                    "app.restart_busy",
                    "请先保存修改并完成或停止正在执行的任务，再以管理员身份重启。",
                ).retryable());
            }
            Ok(())
        };
        check()?;
        let restart = crate::commands::file_manager::blocking(
            state.blocking_slots.clone(),
            "无法启动管理员授权",
            administrator::launch,
        ).await?;
        check()?;
        schedule_exit(app, id, move || restart.commit())
    }.await;
    if let Err(error) = &result {
        guard.retry(id);
        tracing::info!(code = %error.code, "administrator restart not completed");
    }
    result
}

fn schedule_exit<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    proceed: impl FnOnce() -> bool + Send + 'static,
) -> AppResult<()> {
    let handle = app.clone();
    let token = id.to_owned();
    let result = app.run_on_main_thread(move || {
        if !proceed() {
            handle.state::<AppState>().window_close_guard.retry(&token);
            tracing::warn!("administrator restart process unavailable");
            return;
        }
        let state = handle.state::<AppState>();
        let main = handle.get_webview_window("main");
        // A focused WebView can send WM_SETFOCUS back to its parent during
        // controller destruction. Transfer focus while both are still alive.
        #[cfg(windows)]
        let hid_main = main.as_ref().is_some_and(|window| {
            window.is_visible().unwrap_or(true) && window.hide().is_ok()
        });
        state.shutdown();
        if let Some(window) = main
            && window.destroy().is_err()
        {
            #[cfg(windows)]
            if hid_main {
                let _ = window.show();
            }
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
pub(crate) fn request_update_exit<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    let id = state.release_checks.prepared_id().ok_or_else(|| {
        crate::release_updates::handoff::handoff_error("update.installer_unavailable")
    })?;
    if state.tasks.has_update_blockers() {
        return Err(update_tasks_active());
    }
    restore(app);
    let main = app
        .get_webview_window("main")
        .filter(|_| guard.is_registered())
        .ok_or_else(|| {
            AppErrorDto::new(
                "update.close_guard_unavailable",
                "主窗口还在准备退出保护，请稍后重试。",
            )
            .retryable()
        })?;
    {
        let mut intent = guard.update_exit.lock();
        if intent
            .as_ref()
            .is_some_and(|(_, time)| time.elapsed() <= std::time::Duration::from_secs(5))
        {
            return Err(AppErrorDto::new("update.busy", "正在等待主窗口退出").retryable());
        }
        *intent = Some((id, std::time::Instant::now()));
        guard.exit.store(true, std::sync::atomic::Ordering::Release);
    }
    if main.close().is_err() {
        guard.update_exit.lock().take();
        guard.consume_exit();
        return Err(crate::release_updates::handoff::handoff_error(
            "update.close_request_failed",
        ));
    }
    Ok(())
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn update_tasks_active() -> AppErrorDto {
    AppErrorDto::new(
        "update.tasks_active",
        "请先完成或停止正在执行的任务，再安装更新。",
    )
    .retryable()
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
    if state.tasks.has_update_blockers() {
        return Err(update_tasks_active());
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
    let registry = handoff::install_registry_name(app.config()).to_owned();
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
            match handoff::launch(profile, installer, product, registry, version, key).await {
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
        .title("Aier更新")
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
fn exit_from_tray<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<AppState>();
    let owner = &state.window_close_guard;
    let recovering = *owner.restoring_draft.lock();
    if state.view_handoffs.has_unsaved() || recovering.is_some() {
        let generation = match &*owner.phase.lock() {
            Phase::Releasing { hidden, .. } => Some(hidden.generation),
            Phase::Dormant(id) | Phase::Opening(id) => *id,
            Phase::Visible => recovering,
            _ => None,
        };
        if let Some(id) = generation {
            *owner.draft_exit.lock() = Some(id);
            restore(app);
            return;
        }
        if !owner.is_registered() {
            restore(app);
            return;
        }
    }
    if owner.sleeping() && app.get_webview_window("main").is_none() {
        owner.stop_idle();
        state.shutdown();
        app.exit(0);
        return;
    }
    restore(app);
    if let Some(main) = app.get_webview_window("main") {
        owner.exit.store(true, std::sync::atomic::Ordering::Release);
        if main.close().is_err() {
            owner.consume_exit();
        }
    }
}

#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) fn tray_axis(cursor: f64, origin: i32, span: u32, preferred: f64) -> (i32, u32) {
    let size = (preferred.round() as u32).min(span);
    let offset = (cursor.round() as i64 - i64::from(origin) - i64::from(size))
        .clamp(0, i64::from(span - size));
    (origin.saturating_add_unsigned(offset as u32), size)
}

#[cfg(any(test, all(windows, feature = "desktop")))]
fn tray_conversation(id: String) -> Option<crate::tasks::TrayDestination> {
    (!id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b)))
    .then_some(crate::tasks::TrayDestination::Conversation {
        conversation_id: id,
    })
}

#[cfg(all(windows, feature = "desktop"))]
fn show_tray_popup<R: Runtime>(
    app: &AppHandle<R>,
    click: tauri::PhysicalPosition<f64>,
) -> tauri::Result<()> {
    use crate::commands::app_lifecycle::TrayActivated;
    use crate::infrastructure::platform::windows::tray_popup::{self, Action as Menu};
    use crate::tasks::{TaskCompletionNavigation, TrayDestination};
    let theme = app.state::<AppState>().tray_theme.current();
    tray_popup::show(app, click, theme, move |app, action| {
        let destination = match &action {
            Menu::Open | Menu::Exit { .. } => None,
            Menu::Settings => Some(TrayDestination::Settings),
            Menu::New => Some(TrayDestination::New),
            Menu::Conversation(id) => Some(tray_conversation(id.clone()).ok_or("无法定位该会话")?),
        };
        let pending = destination.is_some();
        if let Some(target) = destination {
            app.state::<TaskCompletionNavigation>().enqueue(target)?;
        }
        // Reserve the navigation before dismissal. A WebView may deadlock
        // if its restoration runs inline inside the Win32 window procedure.
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Menu::Exit { confirmed } = action {
                let state = app.state::<AppState>();
                if !confirmed
                    && !tauri::async_runtime::block_on(state.ai_chat.tray_tasks())
                        .is_ok_and(|rows| rows.is_empty())
                {
                    let _ = show_tray_popup(&app, click);
                    return;
                }
                exit_from_tray(&app);
                return;
            }
            restore(&app);
            if pending {
                let _ = TrayActivated {}.emit_to(&app, "main");
            }
        });
        Ok(())
    })
}

#[cfg(all(windows, feature = "desktop"))]
fn ensure_tray<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    if app.tray_by_id("ai-schedules").is_none() {
        let mut tray = TrayIconBuilder::with_id("ai-schedules")
            .tooltip("Aier · 后台运行")
            .show_menu_on_left_click(false);
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone())
        }
        let opening = Arc::new(AtomicBool::new(false));
        tray.on_tray_icon_event(move |tray, event| {
            let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            else {
                return;
            };
            if !matches!(button, MouseButton::Left | MouseButton::Right)
                || opening.swap(true, Ordering::AcqRel)
            {
                return;
            }
            let app = tray.app_handle().clone();
            let opening = opening.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if button == MouseButton::Left {
                    restore(&app);
                } else if show_tray_popup(&app, position).is_err() {
                    tracing::warn!("could not open tray popup");
                }
                opening.store(false, Ordering::Release);
            });
        })
        .build(app)?;
    }
    Ok(())
}

#[cfg(all(windows, feature = "desktop"))]
pub fn hide_in_tray<R: Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<String> {
    let app = window.app_handle();
    ensure_tray(app)?;
    let state = app.state::<AppState>();
    let owner = &state.window_close_guard;
    let hidden = Hidden::new(state.tasks.finished_count());
    let generation = hidden.generation;
    let token = hidden.timer.clone();
    {
        let mut phase = owner.phase.lock();
        match &*phase {
            Phase::Hidden(h) => return Ok(h.generation.to_string()),
            Phase::Visible => *phase = Phase::Hidden(hidden),
            _ => return Err(tauri::Error::WindowNotFound),
        }
    }
    state.ai_chat.set_window_hidden(true);
    if let Err(error) = window.hide() {
        owner.cancel_hide(generation);
        state.ai_chat.set_window_hidden(false);
        return Err(error);
    }
    crate::infrastructure::platform::windows::side_browser::native::hide();
    tracing::info!(target:"app::performance", %generation, active=?state.tasks.active_counts(), "window hidden");
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let start = tokio::time::Instant::now();
        for deadline in [LOW_AFTER, RELEASE_AFTER] {
            tokio::select! {
                _ = token.cancelled() => return,
                _ = tokio::time::sleep_until(start + deadline) => {}
            }
            let app = handle.clone();
            if handle.run_on_main_thread(move || {
                let Some(main) = app.get_webview_window("main") else { return };
                if main.is_visible().unwrap_or(true) { return; }
                let state = app.state::<AppState>();
                let mut phase = state.window_close_guard.phase.lock();
                let Phase::Hidden(h) = &mut *phase else { return };
                if h.generation != generation { return; }
                if deadline == LOW_AFTER {
                    drop(phase);
                    memory_target(&main, true);
                    tracing::info!(target:"app::performance", %generation, "low memory target requested");
                    return;
                }
                let action = h.mature();
                log_visibility(&state, h, &action);
                drop(phase);
                if let Action::Review(revision) = action {
                    review(&app, generation, revision);
                }
            }).is_err() {
                return;
            }
        }
    });
    Ok(generation.to_string())
}

#[cfg(all(windows, feature = "desktop"))]
fn review<R: Runtime>(app: &AppHandle<R>, generation: uuid::Uuid, revision: u32) {
    if (WindowResidencyChanged::Review {
        generation: generation.to_string(),
        revision,
    })
    .emit_to(app, "main")
    .is_err()
    {
        tracing::warn!(target:"app::performance", %generation, "release review undelivered");
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn log_visibility(state: &AppState, h: &Hidden, action: &Action) {
    tracing::info!(
        target:"app::performance",
        generation=%h.generation, elapsed_ms=h.started.elapsed().as_millis() as u64,
        revision=h.revision, resources=?h.resources, ?action,
        finished=state.tasks.finished_count().saturating_sub(h.finished),
        active=?state.tasks.active_counts(), "window residency"
    );
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn report_window_residency<R: Runtime>(
    main: &tauri::WebviewWindow<R>,
    id: String,
    report: WindowReport,
) -> bool {
    let state = main.state::<AppState>();
    let owner = &state.window_close_guard;
    let mut phase = owner.phase.lock();
    let Phase::Hidden(h) = &mut *phase else {
        return false;
    };
    if report.generation != h.generation.to_string() || !owner.owns(&id) {
        return false;
    }
    let action = h.receive(report);
    let generation = h.generation;
    let revision = h.revision;
    if action != Action::Unchanged {
        log_visibility(&state, h, &action);
    }
    drop(phase);
    match action {
        Action::Review(revision) => review(main.app_handle(), generation, revision),
        Action::Release => {
            let window = main.clone();
            if main
                .run_on_main_thread(move || {
                    release_if_current(&window, &id, generation, revision);
                })
                .is_err()
            {
                tracing::warn!(target:"app::performance", %generation, "could not schedule release");
            }
        }
        _ => {}
    }
    true
}

#[cfg(all(windows, feature = "desktop"))]
fn release_if_current<R: Runtime>(
    main: &tauri::WebviewWindow<R>,
    id: &str,
    generation: uuid::Uuid,
    revision: u32,
) {
    let state = main.state::<AppState>();
    let owner = &state.window_close_guard;
    if main.is_visible().unwrap_or(true)
        || crate::infrastructure::platform::windows::side_browser::native::occupied()
    {
        return;
    }
    {
        let mut phase = owner.phase.lock();
        let Phase::Hidden(h) = &*phase else { return };
        let registration = owner.registration.lock();
        if h.generation != generation
            || h.revision != revision
            || !h.resources.is_some_and(|r| r.allows_release())
            || registration
                .as_ref()
                .is_none_or(|r| r.id != id || r.requested)
        {
            return;
        }
        if !state.tasks.detach_if_idle(|| phase.begin_release()) {
            let Phase::Hidden(h) = &mut *phase else {
                return;
            };
            let Some(cancel) = h.wait_on_consumers() else {
                return;
            };
            let tasks = state.tasks.clone();
            let window = main.clone();
            tracing::info!(target:"app::performance", %generation, active=?tasks.active_counts(), "waiting for window consumers");
            tauri::async_runtime::spawn(async move {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tasks.wait_for_window_idle() => {}
                }
                let state = window.state::<AppState>();
                let action = {
                    let mut phase = state.window_close_guard.phase.lock();
                    let Phase::Hidden(h) = &mut *phase else {
                        return;
                    };
                    if h.generation != generation {
                        return;
                    }
                    h.consumers_idle()
                };
                if let Action::Review(revision) = action {
                    review(window.app_handle(), generation, revision);
                }
            });
            return;
        }
    }
    if main.destroy().is_err() {
        let pending = owner.phase.lock().release_failed();
        tracing::warn!(target:"app::performance", %generation, "could not release hidden WebView");
        if pending == Some(true) {
            restore(main.app_handle());
        }
    }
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
                .message(format!("{}\n\n错误码 {}", error.message, error.code))
                .title("本地数据备份未完成")
                .kind(MessageDialogKind::Warning)
                .show(|_| {});
        }
    }
}

#[cfg(all(windows, feature = "desktop"))]
impl WindowCloseGuard {
    pub(crate) fn sleeping(&self) -> bool {
        self.phase.lock().suspended()
    }
    pub(crate) fn stop_idle(&self) {
        *self.phase.lock() = Phase::Exiting;
    }
    fn cancel_hide(&self, generation: uuid::Uuid) {
        let mut phase = self.phase.lock();
        if matches!(&*phase, Phase::Hidden(h) if h.generation == generation) {
            *phase = Phase::Visible;
        }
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
    let handle = app.clone();
    if app
        .run_on_main_thread(move || restore_on_ui(&handle))
        .is_err()
    {
        tracing::warn!(target:"app::performance", "could not schedule tray restore");
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn restore_on_ui<R: Runtime>(app: &AppHandle<R>) {
    crate::infrastructure::platform::windows::tray_popup::dismiss();
    let state = app.state::<AppState>();
    let action = state.window_close_guard.phase.lock().open();
    match action {
        Open::Deferred => {}
        Open::Existing => {
            if let Some(main) = app.get_webview_window("main") {
                show_main(&main);
            }
        }
        Open::Create(generation) => {
            // Showing an HWND does not imply that the recovered editor has registered
            // its close protection. Only the matching ready signal can complete recovery.
            let draft = state.view_handoffs.has_unsaved();
            *state.window_close_guard.restoring_draft.lock() = generation.filter(|_| draft);
            // Notifications can arrive on the native event loop. Building a WebView
            // synchronously inside a Windows event handler can deadlock WebView2.
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let built = app.config().app.windows.iter().find(|c| c.label == "main")
                    .ok_or(tauri::Error::WindowNotFound)
                    .and_then(|config| tauri::WebviewWindowBuilder::from_config(&app, config))
                    .and_then(|builder| {
                        let builder = match generation {
                            Some(id) => builder.initialization_script(format!(
                                "Object.defineProperties(window,{{__toolboxResumeGeneration:{{value:'{id}'}},__toolboxDraftPending:{{value:{draft}}}}});"
                            )),
                            None => builder,
                        };
                        builder.build()
                    });
                match built {
                    Ok(main) => {
                        if app.run_on_main_thread(move || show_main(&main)).is_err() {
                            tracing::error!(target:"app::performance", ?generation, "could not show rebuilt window");
                        }
                    }
                    Err(_) => {
                        app.state::<AppState>()
                            .window_close_guard
                            .phase
                            .lock()
                            .open_failed();
                        tracing::error!(target:"app::performance", ?generation, "tray restore failed");
                    }
                }
            });
        }
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn show_main<R: Runtime>(main: &tauri::WebviewWindow<R>) {
    let state = main.state::<AppState>();
    let guard = &state.window_close_guard;
    if matches!(
        *guard.phase.lock(),
        Phase::Exiting | Phase::Releasing { .. } | Phase::Dormant(_)
    ) {
        return;
    }
    if main.show().is_err() {
        let mut phase = guard.phase.lock();
        if matches!(*phase, Phase::Opening(_)) {
            *phase = Phase::Visible;
        }
        tracing::warn!(target:"app::performance", "could not show main window");
        return;
    }
    {
        let mut phase = guard.phase.lock();
        if matches!(
            *phase,
            Phase::Exiting | Phase::Releasing { .. } | Phase::Dormant(_)
        ) {
            return;
        }
        if let Phase::Hidden(h) = &*phase {
            tracing::info!(target:"app::performance", generation=%h.generation,
                finished=state.tasks.finished_count().saturating_sub(h.finished), "resume retained main window");
        }
        *phase = Phase::Visible;
    }
    state.ai_chat.set_window_hidden(false);
    guard
        .minimized
        .store(false, std::sync::atomic::Ordering::Release);
    memory_target(main, false);
    let _ = main.unminimize();
    let _ = main.set_focus();
    let _ = WindowResidencyChanged::Visible.emit_to(main.app_handle(), "main");
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn on_released<R: Runtime>(app: &AppHandle<R>) -> bool {
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    let result = guard.phase.lock().released();
    if let Some((generation, pending)) = result {
        guard.registration.lock().take();
        tracing::info!(target:"app::performance", %generation, active=?state.tasks.active_counts(), "main webview released");
        if pending {
            restore(app);
        }
        return true;
    }
    false
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn start_background<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    *state.window_close_guard.phase.lock() = Phase::Dormant(None);
    if ensure_tray(app).is_err() {
        let config = app
            .config()
            .app
            .windows
            .iter()
            .find(|c| c.label == "main")
            .ok_or(tauri::Error::WindowNotFound)?;
        tauri::WebviewWindowBuilder::from_config(app, config)?.build()?;
        *state.window_close_guard.phase.lock() = Phase::Visible;
    } else {
        state.ai_chat.set_window_hidden(true);
    }
    Ok(())
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) fn resized<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<AppState>();
    let guard = &state.window_close_guard;
    if !matches!(*guard.phase.lock(), Phase::Visible) {
        return;
    }
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let Ok(minimized) = main.is_minimized() else {
        return;
    };
    if guard
        .minimized
        .swap(minimized, std::sync::atomic::Ordering::AcqRel)
        != minimized
    {
        let event = if minimized {
            WindowResidencyChanged::Minimized
        } else {
            WindowResidencyChanged::Visible
        };
        let _ = event.emit_to(app, "main");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tray_exit_waits_for_the_restored_draft_owner_and_is_consumed_once() {
        let guard = WindowCloseGuard::default();
        let old = guard.register("main").expect("first");
        let id = guard.register("main").expect("restored");
        let phase = uuid::Uuid::new_v4();
        *guard.draft_exit.lock() = Some(phase);
        *guard.restoring_draft.lock() = Some(phase);
        assert!(!guard.take_draft_exit(&old, &phase.to_string()));
        assert!(!guard.take_draft_exit(&id, &uuid::Uuid::new_v4().to_string()));
        assert_eq!(*guard.restoring_draft.lock(), Some(phase));
        assert!(guard.take_draft_exit(&id, &phase.to_string()));
        assert!(guard.restoring_draft.lock().is_none());
        assert!(!guard.take_draft_exit(&id, &phase.to_string()));
    }

    #[test]
    fn tray_accepts_only_conversation_ids() {
        assert!(tray_conversation("abc-1_x:2".into()).is_some());
        for bad in ["", "../x", "https://invalid", "a?x=y", "a#b"] {
            assert!(tray_conversation(bad.into()).is_none());
        }
    }

    #[test]
    fn tray_stays_in_work_area_on_scaled_and_negative_monitors() {
        assert_eq!(tray_axis(-12.0, -1920, 1920, 320.0 * 1.5), (-492, 480));
        assert_eq!(tray_axis(-1919.0, -1920, 1920, 320.0), (-1920, 320));
        assert_eq!(tray_axis(1079.0, 0, 1040, 480.0), (560, 480));
        assert_eq!(tray_axis(450.0, 36, 420, 480.0), (36, 420));
    }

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
