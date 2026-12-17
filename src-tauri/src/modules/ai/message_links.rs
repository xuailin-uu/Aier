//! HTTP(S) links and separately authorized files from a conversation directory.
use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::error::{AppErrorDto, AppResult};

use crate::infrastructure::ai_scope_repository::BoundDirectory;

#[derive(serde::Deserialize, specta::Type, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum ReplyFileTarget {
    Preview,
    DefaultApp,
    FileExplorer,
}

// Resolve only against the host's saved bindings. Never pass a WebView path to the OS.
pub(super) fn reply_file_path<'a>(
    project: Option<&'a BoundDirectory>,
    additional: Option<&'a BoundDirectory>,
    raw: &str,
) -> AppResult<(&'a BoundDirectory, Vec<String>)> {
    let invalid = || {
        AppErrorDto::new(
            "ai.reply_file_forbidden",
            "仅可打开当前项目或会话操作目录中的文件",
        )
    };
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(invalid());
    }
    let path = raw.replace('\\', "/");
    let default = project.or(additional).ok_or_else(invalid)?;
    let (root, relative) = if let Some(rest) = path.strip_prefix("/project/") {
        (default, rest)
    } else if let Some(rest) = path.strip_prefix("/external/") {
        (additional.ok_or_else(invalid)?, rest)
    } else if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        [project, additional]
            .into_iter()
            .flatten()
            .find_map(|binding| {
                let base = binding.path.replace('\\', "/");
                let base = base.trim_end_matches('/');
                let rest = path.get(base.len()..)?.strip_prefix('/')?;
                path.get(..base.len())?
                    .eq_ignore_ascii_case(base)
                    .then_some((binding, rest))
            })
            .ok_or_else(invalid)?
    } else {
        (default, path.strip_prefix("./").unwrap_or(&path))
    };
    let parts: Vec<_> = relative.split('/').map(str::to_owned).collect();
    super::projects::browser::validate_path(&parts)?;
    Ok((root, parts))
}

// A file association can execute a program. Scripts and unrecognised formats may only be located.
pub(super) fn preview_extension(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "md" | "mdx"
            | "txt"
            | "log"
            | "json"
            | "jsonl"
            | "toml"
            | "xml"
            | "yaml"
            | "yml"
            | "ini"
            | "csv"
            | "tsv"
            | "pdf"
            | "docx"
            | "xlsx"
            | "pptx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "vue"
            | "svelte"
            | "tsx"
            | "ts"
            | "jsx"
            | "rs"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "sql"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "svg"
            | "mp3"
            | "wav"
            | "mp4"
            | "webm"
            | "mov"
    )
}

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
    fn files_are_resolved_only_within_the_bound_conversation() {
        let root = BoundDirectory {
            group_id: "group".into(),
            path: r"D:\Projects\demo".into(),
            identity: None,
        };
        for path in [
            "src/a.ts",
            "./src/a.ts",
            "/project/src/a.ts",
            "D:/Projects/demo/src/a.ts",
        ] {
            assert_eq!(
                reply_file_path(Some(&root), None, path).unwrap().1,
                ["src", "a.ts"]
            );
        }
        for path in [
            "",
            "../secret.txt",
            "D:/Projects/demo2/file",
            "abc:secret",
            "//server/a.txt",
            "/external/file",
            "a/../b",
            "a.txt:script",
            "nul.txt",
        ] {
            assert!(reply_file_path(Some(&root), None, path).is_err(), "{path}");
        }
        assert!(reply_file_path(None, None, "file.md").is_err());
        assert!(preview_extension("file.MD"));
        for name in [
            "file.md.exe",
            "run.cmd",
            "page.lnk",
            "install.ps1",
            "test.js",
            "script.py",
        ] {
            assert!(!preview_extension(name));
        }
    }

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
