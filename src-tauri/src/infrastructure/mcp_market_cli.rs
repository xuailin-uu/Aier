use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroize;

use crate::error::{AppErrorDto, AppResult};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketCredentials {
    pub client_id: String,
    pub client_secret: String,
}

impl Drop for MarketCredentials {
    fn drop(&mut self) {
        self.client_id.zeroize();
        self.client_secret.zeroize();
    }
}

#[derive(Deserialize)]
pub struct CliOutput {
    pub ok: bool,
    pub error: Option<String>,
    pub credentials: Option<MarketCredentials>,
    pub data: Option<Value>,
}

pub fn cli_error(kind: &str) -> AppErrorDto {
    let (message, retryable) = match kind {
        "auth_required" => (
            "市场认证被拒绝，请重试认证。若列表可读但详情仍失败，需由市场方检查接口权限。",
            false,
        ),
        "forbidden" => ("市场拒绝访问，请检查当前网络和市场访问权限", false),
        "not_found" => ("市场中未找到该服务", false),
        "rate_limited" => ("市场请求过于频繁，请稍后重试", true),
        "unavailable" => ("暂时无法连接 LobeHub 市场，请检查网络后重试", true),
        "runtime_missing" => (
            "未找到 Windows Node.js 和 pnpm 运行时，请安装项目规定的 pnpm 后重试",
            false,
        ),
        "response_too_large" => ("市场响应超过 16 MiB 上限，请减少每页数量", false),
        "invalid_response" => ("市场 CLI 未返回有效 JSON", false),
        _ => ("官方市场 CLI 执行失败，请检查 pnpm 安装与网络后重试", false),
    };
    let mut error = AppErrorDto::new(format!("mcp_market.{kind}"), message);
    error.retryable = retryable;
    error
}

#[cfg(windows)]
pub async fn run(
    args: &[String],
    credentials: Option<&MarketCredentials>,
    cancellation: &tokio_util::sync::CancellationToken,
    blocking_slots: std::sync::Arc<tokio::sync::Semaphore>,
) -> AppResult<CliOutput> {
    use crate::infrastructure::process_job::ProcessJob;
    use std::{process::Stdio, time::Duration};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use zeroize::Zeroizing;

    // One permit covers all resolver/Job work for this child, including exit cleanup.
    let permit = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        permit = blocking_slots.acquire_owned() => permit.map_err(|_| cancelled())?,
    };
    let (node, pnpm, permit) = tokio::task::spawn_blocking(move || {
        let (node, pnpm) = resolve_runtime()?;
        Ok::<_, AppErrorDto>((node, pnpm, permit))
    })
    .await
    .map_err(|_| cli_error("runtime_missing"))??;
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    let mut command = tokio::process::Command::new(node);
    command
        .args([
            "--max-old-space-size=64",
            "--v8-pool-size=2",
            "-e",
            include_str!("mcp_market_cli.cjs"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(0x08000000)
        .env_clear();
    for name in [
        "PATH",
        "PATHEXT",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "HOMEDRIVE",
        "HOMEPATH",
        "ComSpec",
        "PNPM_HOME",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().map_err(|_| cli_error("runtime_missing"))?;
    let pid = child.id();
    // The bridge waits for stdin before launching pnpm, so descendants cannot escape assignment.
    let attached = tokio::task::spawn_blocking(move || {
        let job = ProcessJob::attach_with_process_budget(pid, Some((8, 768 * 1024 * 1024)));
        (job, permit)
    })
    .await
    .map_err(|_| cli_error("cli_failed"));
    let (job, permit) = match attached {
        Ok((Ok(job), permit)) => (job, permit),
        _ => {
            let _ = child.kill().await;
            return Err(cli_error("cli_failed"));
        }
    };
    let work = async {
        let mut input = child.stdin.take().ok_or_else(|| cli_error("cli_failed"))?;
        let output = child.stdout.take().ok_or_else(|| cli_error("cli_failed"))?;
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Input<'a> {
            pnpm: &'a std::path::Path,
            args: &'a [String],
            client_id: Option<&'a str>,
            client_secret: Option<&'a str>,
        }
        let payload = Zeroizing::new(
            serde_json::to_vec(&Input {
                pnpm: &pnpm,
                args,
                client_id: credentials.map(|c| c.client_id.as_str()),
                client_secret: credentials.map(|c| c.client_secret.as_str()),
            })
            .map_err(|_| cli_error("invalid_response"))?,
        );
        input
            .write_all(&payload)
            .await
            .map_err(|_| cli_error("cli_failed"))?;
        drop(input);
        let mut bytes = Zeroizing::new(Vec::new());
        output
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| cli_error("cli_failed"))?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(cli_error("response_too_large"));
        }
        let status = child.wait().await.map_err(|_| cli_error("cli_failed"))?;
        if !status.success() {
            return Err(cli_error("cli_failed"));
        }
        let result: CliOutput =
            serde_json::from_slice(&bytes).map_err(|_| cli_error("invalid_response"))?;
        if !result.ok {
            return Err(cli_error(result.error.as_deref().unwrap_or("cli_failed")));
        }
        Ok(result)
    };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(Duration::from_secs(90), work) => result.unwrap_or_else(|_| Err(cli_error("unavailable"))),
    };
    let cleanup = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job.terminate_and_wait(Duration::from_secs(2))
    })
    .await
    .map_err(|_| AppErrorDto::new("mcp_market.cleanup_failed", "无法确认市场进程已释放"))?;
    let waited = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    cleanup?;
    if !matches!(waited, Ok(Ok(_))) {
        return Err(AppErrorDto::new(
            "mcp_market.cleanup_failed",
            "无法确认市场进程已退出",
        ));
    }
    result
}

#[cfg(windows)]
fn resolve_runtime() -> AppResult<(std::path::PathBuf, std::path::PathBuf)> {
    use std::path::PathBuf;
    let paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| {
            std::env::split_paths(&value)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    let node = paths
        .iter()
        .map(|p| p.join("node.exe"))
        .find(|p| p.is_file())
        .ok_or_else(|| cli_error("runtime_missing"))?;
    for directory in &paths {
        for relative in [
            "node_modules/pnpm/bin/pnpm.cjs",
            "node_modules/pnpm/bin/pnpm.mjs",
            "node_modules/corepack/dist/pnpm.js",
        ] {
            let pnpm = directory.join(relative);
            if pnpm.is_file() {
                return Ok((node, pnpm));
            }
        }
    }
    Err(cli_error("runtime_missing"))
}

#[cfg(not(windows))]
pub async fn run(
    _args: &[String],
    _credentials: Option<&MarketCredentials>,
    _cancellation: &tokio_util::sync::CancellationToken,
    _blocking_slots: std::sync::Arc<tokio::sync::Semaphore>,
) -> AppResult<CliOutput> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "MCP 市场桌面接入需要 Windows 进程保护和 DPAPI",
    ))
}

pub fn cancelled() -> AppErrorDto {
    AppErrorDto::new("mcp_market.cancelled", "市场获取已取消")
}
