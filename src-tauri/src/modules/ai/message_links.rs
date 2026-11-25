//! User-requested reply links may only launch HTTP(S) in the system browser.
use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::error::{AppErrorDto, AppResult};

pub(crate) fn validate_link(value: &str) -> AppResult<reqwest::Url> {
    let invalid = || {
        AppErrorDto::new(
            "ai.invalid_message_link",
            "仅支持不含登录凭据的 HTTP 或 HTTPS 链接",
        )
    };
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(value).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

pub async fn open_link(value: String, slots: Arc<Semaphore>) -> AppResult<()> {
    let url = validate_link(&value)?;
    let permit = slots
        .try_acquire_owned()
        .map_err(|_| AppErrorDto::new("ai.browser_busy", "系统正在处理其他操作，请稍后重试"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::infrastructure::platform::windows::port_processes::open_url(url.as_str()).map_err(
            |_| AppErrorDto::new("ai.browser_open_failed", "无法使用系统默认浏览器打开链接"),
        )
    })
    .await
    .map_err(|_| AppErrorDto::new("ai.browser_open_failed", "打开浏览器失败"))?
}

pub fn authorize_window(label: &str) -> AppResult<()> {
    if label == "main" {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ai.message_link_forbidden",
            "此窗口不能打开回复链接",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_web_links_and_rejects_protocols_credentials_and_oversize() {
        for url in ["https://example.com/path?q=a#b", "http://localhost:3000/"] {
            assert!(validate_link(url).is_ok());
        }
        for url in [
            "javascript:alert(1)",
            "file:///C:/Windows",
            "data:text/html,test",
            "https://user:password@example.com/",
            "https://example.com/\n",
            "//example.com",
            "",
        ] {
            assert!(validate_link(url).is_err());
        }
        assert!(validate_link(&format!("https://example.com/{}", "x".repeat(4096))).is_err());
    }

    #[test]
    fn rejects_other_windows() {
        assert!(authorize_window("main").is_ok());
        assert!(authorize_window("remote").is_err());
    }

    #[tokio::test]
    async fn exhausted_budget_never_launches_browser() {
        let error = open_link("https://example.com".into(), Arc::new(Semaphore::new(0)))
            .await
            .expect_err("no blocking slot");
        assert_eq!(error.code, "ai.browser_busy");
    }
}
