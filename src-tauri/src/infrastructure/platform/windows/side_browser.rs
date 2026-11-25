use crate::error::{AppErrorDto, AppResult};
use serde::Deserialize;
use specta::Type;

#[derive(Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SideBrowserAction {
    Show {
        url: String,
        revision: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    Hide,
    Close,
}

pub async fn update<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    tab_id: String,
    action: SideBrowserAction,
) -> AppResult<()> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    let id = tab_id
        .strip_prefix("browser-")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or_else(|| AppErrorDto::new("ai.browser_invalid_tab", "浏览器标签无效"))?;
    if let SideBrowserAction::Show {
        url,
        x,
        y,
        width,
        height,
        ..
    } = &action
    {
        crate::modules::ai::message_links::validate_link(url)?;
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
    use std::{cell::RefCell, collections::HashMap};
    use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows};

    struct Tab {
        view: WebView,
        url: String,
        revision: u32,
    }

    // WebView2 controllers belong to the window's UI thread. Reserve a slot before
    // creating one: WebView2 initialization can pump nested window messages.
    thread_local! { static TABS: RefCell<HashMap<uuid::Uuid, Option<Tab>>> = RefCell::default(); }

    pub(super) fn unavailable() -> AppErrorDto {
        AppErrorDto::new("ai.browser_unavailable", "无法打开侧边浏览器，请刷新后重试")
    }

    pub(crate) fn clear() {
        let tabs = TABS.with(|tabs| std::mem::take(&mut *tabs.borrow_mut()));
        drop(tabs);
    }

    pub(super) fn apply<R: tauri::Runtime>(
        id: uuid::Uuid,
        action: SideBrowserAction,
        parent: &tauri::WebviewWindow<R>,
        platform: tauri::webview::PlatformWebview,
    ) -> AppResult<()> {
        use SideBrowserAction::*;
        match action {
            Close => {
                let tab = TABS.with(|tabs| tabs.borrow_mut().remove(&id));
                drop(tab);
                Ok(())
            }
            Hide => TABS.with(|tabs| {
                if let Some(Some(tab)) = tabs.borrow().get(&id) {
                    tab.view.set_visible(false).map_err(|_| unavailable())?;
                }
                Ok(())
            }),
            Show {
                url,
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
                let existing = TABS.with(|tabs| -> AppResult<bool> {
                    let mut tabs = tabs.borrow_mut();
                    if let Some(slot) = tabs.get_mut(&id) {
                        let tab = slot.as_mut().ok_or_else(unavailable)?;
                        tab.view.set_bounds(bounds).map_err(|_| unavailable())?;
                        if tab.url != url {
                            tab.view.load_url(&url).map_err(|_| unavailable())?;
                            tab.url.clone_from(&url);
                        } else if tab.revision != revision {
                            tab.view.reload().map_err(|_| unavailable())?;
                        }
                        tab.revision = revision;
                        tab.view.set_visible(true).map_err(|_| unavailable())?;
                        return Ok(true);
                    }
                    if tabs.len() >= 8 {
                        return Err(AppErrorDto::new(
                            "ai.browser_tab_limit",
                            "浏览器最多打开 8 个标签",
                        ));
                    }
                    tabs.insert(id, None);
                    Ok(false)
                })?;
                if existing {
                    return Ok(());
                }
                // An independent Wry child preserves Tauri's main WebviewWindow
                // identity and never installs its privileged initialization scripts.
                let owner = parent.clone();
                let view = WebViewBuilder::new()
                    .with_environment(platform.environment())
                    .with_incognito(true)
                    .with_url(&url)
                    .with_bounds(bounds)
                    .with_focused(false)
                    .with_navigation_handler(|url| {
                        crate::modules::ai::message_links::validate_link(&url).is_ok()
                    })
                    .with_new_window_req_handler(move |url, _| {
                        if crate::modules::ai::message_links::validate_link(&url).is_ok() {
                            let _ = owner.run_on_main_thread(move || {
                                TABS.with(|tabs| {
                                    if let Some(Some(tab)) = tabs.borrow().get(&id) {
                                        let _ = tab.view.load_url(&url);
                                    }
                                });
                            });
                        }
                        wry::NewWindowResponse::Deny
                    })
                    .with_download_started_handler(|_, _| false)
                    .build_as_child(parent);
                TABS.with(|tabs| {
                    let mut tabs = tabs.borrow_mut();
                    match view {
                        Ok(view) => {
                            if let Some(slot) = tabs.get_mut(&id) {
                                *slot = Some(Tab {
                                    view,
                                    url,
                                    revision,
                                });
                            }
                            Ok(())
                        }
                        Err(_) => {
                            tabs.remove(&id);
                            Err(unavailable())
                        }
                    }
                })
            }
        }
    }
}
