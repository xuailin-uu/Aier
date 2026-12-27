use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SideBrowserAction {
    Show {
        url: String,
        #[serde(rename = "resumeUrl")]
        resume_url: Option<String>,
        revision: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    Hide,
    Close,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SideBrowserLocation {
    tab_id: String,
    requested_url: String,
    revision: u32,
    url: String,
}

pub async fn update<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    tab_id: String,
    action: SideBrowserAction,
) -> AppResult<Option<SideBrowserLocation>> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    let id = tab_id
        .strip_prefix("browser-")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or_else(|| AppErrorDto::new("ai.browser_invalid_tab", "浏览器标签无效"))?;
    if let SideBrowserAction::Show {
        url,
        resume_url,
        x,
        y,
        width,
        height,
        ..
    } = &action
    {
        crate::modules::ai::message_links::validate_link(url)?;
        if let Some(resume_url) = resume_url {
            crate::modules::ai::message_links::validate_link(resume_url)?;
        }
        if *width == 0
            || *height == 0
            || x.saturating_add(*width) > 65_535
            || y.saturating_add(*height) > 65_535
        {
            return Err(AppErrorDto::new(
                "ai.browser_invalid_bounds",
                "浏览器显示区域无效",
            ));
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let parent = window.clone();
        window
            .with_webview(move |platform| {
                let _ = tx.send(native::apply(id, action, &parent, platform));
            })
            .map_err(|_| native::unavailable())?;
        rx.await.map_err(|_| native::unavailable())?
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = id;
        Err(AppErrorDto::new(
            "ai.browser_unavailable",
            "请在 Windows 桌面应用中打开侧边浏览器",
        ))
    }
}

#[cfg(any(test, all(windows, feature = "desktop")))]
#[derive(Default)]
struct Activity {
    updating: bool,
    clear_requested: bool,
    hide_requested: bool,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl Activity {
    fn occupied(&self, has_tab: bool) -> bool {
        self.updating || has_tab
    }

    fn defer_hide(&mut self) -> bool {
        self.hide_requested = self.updating;
        self.updating
    }
}

#[cfg(any(test, all(windows, feature = "desktop")))]
fn applies_to(current: Option<uuid::Uuid>, target: uuid::Uuid, action: &SideBrowserAction) -> bool {
    matches!(action, SideBrowserAction::Show { .. }) || current == Some(target)
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) mod native {
    use super::*;
    use std::cell::RefCell;
    use tauri::{Emitter, EventTarget};
    use uuid::Uuid;
    use wry::{PageLoadEvent, WebView, WebViewBuilder, WebViewBuilderExtWindows};

    struct Tab {
        id: Uuid,
        instance: Uuid,
        view: WebView,
        requested_url: String,
        revision: u32,
    }

    impl Tab {
        fn location(&self) -> Option<SideBrowserLocation> {
            let url = self.view.url().ok()?;
            if url == self.requested_url {
                return None;
            }
            crate::modules::ai::message_links::validate_link(&url).ok()?;
            Some(SideBrowserLocation {
                tab_id: format!("browser-{}", self.id),
                requested_url: self.requested_url.clone(),
                revision: self.revision,
                url,
            })
        }
    }

    #[derive(Default)]
    struct Slot {
        tab: Option<Tab>,
        activity: Activity,
    }

    // WebView2 can dispatch nested window messages while creating or closing a controller.
    // Keep the single slot reserved without holding a RefCell borrow across native calls.
    thread_local! { static BROWSER: RefCell<Slot> = RefCell::default(); }

    pub(super) fn unavailable() -> AppErrorDto {
        AppErrorDto::new("ai.browser_unavailable", "无法打开侧边浏览器，请刷新后重试")
    }

    fn with_tab<T>(update: impl FnOnce(&mut Option<Tab>) -> AppResult<T>) -> AppResult<T> {
        BROWSER.with(|browser| {
            let mut tab = {
                let mut slot = browser.borrow_mut();
                if slot.activity.updating {
                    return Err(unavailable());
                }
                slot.activity.updating = true;
                slot.tab.take()
            };
            let result = update(&mut tab);
            // Never hold the slot across a WebView2 call. A tray transition may arrive
            // during creation or navigation, before there is a controller to hide.
            if browser.borrow().activity.hide_requested {
                if let Some(tab) = tab.as_ref() {
                    let _ = tab.view.set_visible(false);
                }
            }
            if browser.borrow().activity.clear_requested {
                drop(tab);
                browser.borrow_mut().activity = Activity::default();
                return Err(unavailable());
            }
            let mut slot = browser.borrow_mut();
            slot.tab = tab;
            slot.activity = Activity::default();
            result
        })
    }

    pub(crate) fn occupied() -> bool {
        BROWSER.with(|browser| {
            let slot = browser.borrow();
            slot.activity.occupied(slot.tab.is_some())
        })
    }

    pub(crate) fn hide() {
        if !BROWSER.with(|browser| browser.borrow_mut().activity.defer_hide()) {
            let _ = with_tab(|tab| {
                if let Some(tab) = tab {
                    tab.view.set_visible(false).map_err(|_| unavailable())?;
                }
                Ok(())
            });
        }
    }

    pub(crate) fn clear() {
        let updating = BROWSER.with(|browser| {
            let mut slot = browser.borrow_mut();
            slot.activity.clear_requested = slot.activity.updating;
            slot.activity.updating
        });
        if !updating {
            let _ = with_tab(|tab| {
                drop(tab.take());
                Ok(())
            });
        }
    }

    pub(super) fn apply<R: tauri::Runtime>(
        id: Uuid,
        action: SideBrowserAction,
        parent: &tauri::WebviewWindow<R>,
        platform: tauri::webview::PlatformWebview,
    ) -> AppResult<Option<SideBrowserLocation>> {
        use SideBrowserAction::*;
        with_tab(|tab| {
            if !applies_to(tab.as_ref().map(|tab| tab.id), id, &action) {
                return Ok(None);
            }
            if matches!(action, Show { .. })
                && (!parent.is_visible().unwrap_or(false) || parent.is_minimized().unwrap_or(true))
            {
                return Ok(None);
            }
            let released =
                if matches!(action, Close) || tab.as_ref().is_some_and(|tab| tab.id != id) {
                    tab.take().and_then(|previous| previous.location())
                } else {
                    None
                };

            match action {
                Close => {}
                Hide => {
                    if let Some(tab) = tab {
                        tab.view.set_visible(false).map_err(|_| unavailable())?;
                    }
                }
                Show {
                    url,
                    resume_url,
                    revision,
                    x,
                    y,
                    width,
                    height,
                } => {
                    let bounds = wry::Rect {
                        position: tauri::PhysicalPosition::new(x as i32, y as i32).into(),
                        size: tauri::PhysicalSize::new(width, height).into(),
                    };
                    if let Some(tab) = tab {
                        tab.view.set_bounds(bounds).map_err(|_| unavailable())?;
                        if tab.requested_url != url {
                            tab.view.load_url(&url).map_err(|_| unavailable())?;
                            tab.requested_url = url;
                        } else if tab.revision != revision {
                            tab.view.reload().map_err(|_| unavailable())?;
                        }
                        tab.revision = revision;
                        tab.view.set_visible(true).map_err(|_| unavailable())?;
                    } else {
                        if BROWSER.with(|browser| browser.borrow().activity.clear_requested) {
                            return Err(unavailable());
                        }
                        let instance = Uuid::new_v4();
                        let owner = parent.clone();
                        let navigation_owner = parent.clone();
                        // Keep remote content in a child with its own controller and no Tauri IPC.
                        let view = WebViewBuilder::new()
                            .with_environment(platform.environment())
                            .with_incognito(true)
                            .with_url(resume_url.as_deref().unwrap_or(&url))
                            .with_bounds(bounds)
                            .with_focused(false)
                            .with_navigation_handler(|url| {
                                crate::modules::ai::message_links::validate_link(&url).is_ok()
                            })
                            .with_on_page_load_handler(move |event, url| {
                                if !matches!(event, PageLoadEvent::Finished)
                                    || crate::modules::ai::message_links::validate_link(&url)
                                        .is_err()
                                {
                                    return;
                                }
                                let window = navigation_owner.clone();
                                let _ = navigation_owner.run_on_main_thread(move || {
                                    let location = with_tab(|tab| {
                                        let Some(tab) =
                                            tab.as_ref().filter(|tab| tab.instance == instance)
                                        else {
                                            return Ok(None);
                                        };
                                        Ok((tab.view.url().ok().as_ref() == Some(&url)).then(
                                            || SideBrowserLocation {
                                                tab_id: format!("browser-{}", tab.id),
                                                requested_url: tab.requested_url.clone(),
                                                revision: tab.revision,
                                                url,
                                            },
                                        ))
                                    });
                                    if let Ok(Some(location)) = location {
                                        let _ = window.emit_to(
                                            EventTarget::webview_window(window.label()),
                                            "ai-side-browser-location",
                                            location,
                                        );
                                    }
                                });
                            })
                            .with_new_window_req_handler(move |url, _| {
                                if crate::modules::ai::message_links::validate_link(&url).is_ok() {
                                    let _ = owner.run_on_main_thread(move || {
                                        let _ = with_tab(|tab| {
                                            if let Some(tab) =
                                                tab.as_ref().filter(|tab| tab.instance == instance)
                                            {
                                                let _ = tab.view.load_url(&url);
                                            }
                                            Ok(())
                                        });
                                    });
                                }
                                wry::NewWindowResponse::Deny
                            })
                            .with_download_started_handler(|_, _| false)
                            .build_as_child(parent)
                            .map_err(|_| unavailable())?;
                        *tab = Some(Tab {
                            id,
                            instance,
                            view,
                            requested_url: url,
                            revision,
                        });
                    }
                }
            }
            Ok(released)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn stale_release_cannot_hide_or_close_the_next_browser() {
        let old = Uuid::new_v4();
        let current = Uuid::new_v4();
        for action in [SideBrowserAction::Hide, SideBrowserAction::Close] {
            assert!(!applies_to(Some(current), old, &action));
            assert!(!applies_to(None, current, &action));
            assert!(applies_to(Some(current), current, &action));
        }
        assert!(applies_to(
            Some(old),
            current,
            &SideBrowserAction::Show {
                url: "https://example.com/".into(),
                resume_url: None,
                revision: 0,
                x: 1,
                y: 1,
                width: 128,
                height: 128,
            }
        ));
    }

    #[test]
    fn a_reentrant_tray_transition_keeps_the_creating_controller_reserved() {
        let mut activity = Activity::default();
        assert!(!activity.occupied(false));
        assert!(activity.occupied(true));
        assert!(!activity.defer_hide());
        activity.updating = true;
        assert!(activity.occupied(false));
        assert!(activity.defer_hide());
        assert!(activity.hide_requested);
        assert!(!activity.clear_requested);
    }
}
