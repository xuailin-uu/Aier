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
    registration: Mutex<Option<Registration>>,
}
impl WindowCloseGuard {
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

pub fn request_close<R: Runtime>(app: &AppHandle<R>, owner: &str, id: &str) -> AppResult<()> {
    if !app
        .state::<AppState>()
        .window_close_guard
        .begin(owner, id)?
    {
        return Ok(());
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
