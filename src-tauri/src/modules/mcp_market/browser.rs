use std::sync::Arc;

use crate::error::{AppErrorDto, AppResult};
use tokio::sync::Semaphore;

fn validate_repository_url(value: &str) -> AppResult<reqwest::Url> {
    let invalid = || {
        AppErrorDto::new(
            "mcp_market.invalid_repository_url",
            "仅支持打开 HTTPS GitHub 仓库地址",
        )
    };
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(value).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url
            .path()
            .split('/')
            .filter(|part| !part.is_empty())
            .count()
            < 2
    {
        return Err(invalid());
    }
    Ok(url)
}

pub async fn open_repository(value: String, slots: Arc<Semaphore>) -> AppResult<()> {
    let url = validate_repository_url(&value)?;
    let permit = slots
        .try_acquire_owned()
        .map_err(|_| AppErrorDto::new("mcp_market.busy", "系统正在处理其他操作，请稍后重试"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::infrastructure::platform::windows::port_processes::open_url(url.as_str()).map_err(
            |_| {
                AppErrorDto::new(
                    "mcp_market.browser_open_failed",
                    "无法使用系统默认浏览器打开仓库",
                )
            },
        )
    })
    .await
    .map_err(|_| AppErrorDto::new("mcp_market.browser_open_failed", "打开浏览器失败"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_github_repository() {
        assert!(validate_repository_url("https://github.com/21st-dev/magic-mcp").is_ok());
    }

    #[tokio::test]
    async fn rejects_when_blocking_budget_is_exhausted() {
        let result = open_repository(
            "https://github.com/21st-dev/magic-mcp".into(),
            Arc::new(Semaphore::new(0)),
        )
        .await;
        assert_eq!(
            result.expect_err("budget exhausted").code,
            "mcp_market.busy"
        );
    }

    #[test]
    fn rejects_non_repository_and_unsafe_urls() {
        for value in [
            "file:///C:/Windows",
            "javascript:alert(1)",
            "http://github.com/a/b",
            "https://github.com.evil.test/a/b",
            "https://user@github.com/a/b",
            "https://github.com:8443/a/b",
            "https://github.com/login",
            "https://github.com/a/b\n",
        ] {
            assert!(validate_repository_url(value).is_err(), "{value}");
        }
    }
}
