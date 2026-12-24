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
        updating: bool,
        clear_requested: bool,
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
                if slot.updating {
                    return Err(unavailable());
                }
                slot.updating = true;
                slot.tab.take()
            };
            let result = update(&mut tab);
            {
                let mut slot = browser.borrow_mut();
                if !slot.clear_requested {
                    slot.tab = tab;
                    slot.updating = false;
                    return result;
                }
            }
            drop(tab);
            let mut slot = browser.borrow_mut();
            slot.clear_requested = false;
            slot.updating = false;
            Err(unavailable())
        })
    }

    pub(crate) fn clear() {
        let updating = BROWSER.with(|browser| {
            let mut slot = browser.borrow_mut();
            slot.clear_requested = slot.updating;
            slot.updating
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
                        if BROWSER.with(|browser| browser.borrow().clear_requested) {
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
                                    || crate::modules::ai::message_links::validate_link(&url).is_err()
                                {
                                    return;
                                }
                                let window = navigation_owner.clone();
                                let _ = navigation_owner.run_on_main_thread(move || {
                                    let location = BROWSER.with(|browser| {
                                        let slot = browser.try_borrow().ok()?;
                                        let tab = slot.tab.as_ref().filter(|tab| tab.instance == instance)?;
                                        (tab.view.url().ok()? == url).then(|| SideBrowserLocation {
                                            tab_id: format!("browser-{}", tab.id),
                                            requested_url: tab.requested_url.clone(),
                                            revision: tab.revision,
                                            url,
                                        })
                                    });
                                    if let Some(location) = location {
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
