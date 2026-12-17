//! Task-owned Bash executor with scoped writeback and read-only WSL drive mounts.
use std::{process::Stdio, time::Duration};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

const WORKER: &str = include_str!("worker.py");
const DRIVE_HELPER: &str = include_str!("drive_files.py");
// A 3 MiB snapshot encodes to 4 MiB of base64, before the catalog and receipt metadata.
const MAX_FRAME: u64 = 6 * 1024 * 1024;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub(super) fn acquire_slot() -> AppResult<tokio::sync::SemaphorePermit<'static>> {
    SLOTS
        .try_acquire()
        .map_err(|_| AppErrorDto::new("ai.agent_busy", "任务 Shell 并发已满"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gate {
    suite: String,
    model: Option<String>,
    run: Option<String>,
    command_execution: usize,
    command_accuracy: usize,
    script_assertions: usize,
    script_cases: usize,
}
pub(super) fn meets_thresholds(metrics: [(usize, usize, u32); 4]) -> bool {
    metrics.into_iter().all(|(hits, total, threshold)| {
        total > 0
            && hits <= total
            && (hits as u128) * 100 >= (total as u128) * u128::from(threshold)
    })
}
pub(super) fn writeback_qualified() -> bool {
    static QUALIFIED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *QUALIFIED.get_or_init(|| {
        let gate = serde_json::from_str::<Gate>(include_str!(
            "../../../../../docs/measurements/agent-swe-2026-11-25/t07-native-gate.json"
        ));
        gate.is_ok_and(|g| {
            g.suite == "t07-native-v1"
                && g.model.is_some_and(|s| !s.is_empty())
                && g.run.is_some_and(|s| !s.is_empty())
                && meets_thresholds([
                    (g.command_execution, 20, 95),
                    (g.command_accuracy, 20, 95),
                    (g.script_assertions, 24, 85),
                    (g.script_cases, 8, 85),
                ])
        })
    })
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "任务命令、相对路径或产物参数无效",
    )
}
fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_shell_unavailable",
        "WSL 任务环境不可用，请检查默认 WSL 2 发行版、Python 3、systemd、cgroup v2 与 bubblewrap",
    )
}
pub(crate) fn validate_path(path: &str) -> AppResult<()> {
    if path.len() > 240 || path.split('/').count() > 16 {
        return Err(invalid());
    }
    for part in path.split('/') {
        super::projects::validate_leaf(part).map_err(|_| invalid())?;
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct TaskShell {
    pub(super) environment: std::collections::BTreeMap<String, String>,
    child: Option<Child>,
}
impl TaskShell {
    pub(super) async fn exchange<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
    ) -> AppResult<T> {
        let _permit = acquire_slot()?;
        self.exchange_admitted(frame).await
    }

    // SDK fallbacks share the existing two WSL processes. A wider read window
    // must queue here rather than reporting a spurious busy error.
    pub(super) async fn read_only<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> AppResult<T> {
        let _permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled","任务已取消")),
            permit = SLOTS.acquire() => permit.map_err(|_| AppErrorDto::new("ai.cancelled","任务已关闭"))?,
        };
        self.exchange_admitted(frame).await
    }

    async fn exchange_admitted<T: serde::de::DeserializeOwned>(
        &mut self,
        mut frame: Value,
    ) -> AppResult<T> {
        let framed = frame["capture"] == true;
        if framed {
            frame["logFrames"] = serde_json::json!(true);
        }
        if !self.environment.is_empty() && !frame["command"].is_null() {
            frame["environment"] = serde_json::json!(self.environment);
        }
        // The worker enforces the command deadline. Leave time for WSL startup,
        // collection and receipt delivery before timing out the private pipe.
        let command_ms = frame["timeoutMs"]
            .as_u64()
            .filter(|ms| (1..=60_000).contains(ms))
            .ok_or_else(invalid)?;
        let relay_deadline = Duration::from_millis(command_ms) + Duration::from_secs(11);
        // The live benchmark has an offline dependency set and no access to the host drives.
        #[cfg(test)]
        let frame = {
            if let Ok(deps) = std::env::var("TOOLBOX_T08_PYTHON_DEPS") {
                frame["acceptancePython"] = serde_json::json!(deps);
                frame["network"] = serde_json::json!(false);
            }
            frame
        };
        let mut payload = frame.to_string().into_bytes();
        payload.push(b'\n');
        if payload.len() as u64 > MAX_FRAME {
            return Err(invalid());
        }
        #[cfg(windows)]
        let mut command = {
            let root = std::env::var_os("SystemRoot").ok_or_else(unavailable)?;
            let mut cmd = Command::new(std::path::PathBuf::from(root).join("System32/wsl.exe"));
            cmd.creation_flags(0x08000000);
            cmd.args(["--cd", "/", "--exec", "/usr/bin/python3"]);
            cmd
        };
        #[cfg(not(windows))]
        let mut command = Command::new("/usr/bin/python3");
        command
            .env_remove("WSLENV")
            .args([
                "-I",
                "-c",
                "import sys; exec(sys.argv[1])",
                WORKER,
                DRIVE_HELPER,
                &(command_ms.div_ceil(1000) + 3).to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = self
            .child
            .insert(command.spawn().map_err(|_| unavailable())?);
        let exchange = async {
            child
                .stdin
                .as_mut()
                .ok_or_else(unavailable)?
                .write_all(&payload)
                .await
                .map_err(|_| unavailable())?;
            let mut input = BufReader::new(child.stdout.as_mut().ok_or_else(unavailable)?);
            let mut logs = super::tool_logs::Capture::default();
            loop {
                let mut data = Vec::new();
                (&mut input)
                    .take(MAX_FRAME + 1)
                    .read_until(b'\n', &mut data)
                    .await
                    .map_err(|_| unavailable())?;
                if data.len() as u64 > MAX_FRAME || data.is_empty() {
                    return Err(invalid());
                }
                if !framed {
                    return serde_json::from_slice::<T>(&data).map_err(|_| unavailable());
                }
                let mut value: Value = serde_json::from_slice(&data).map_err(|_| unavailable())?;
                if let Some(stream) = value["log"].as_str() {
                    let bytes = STANDARD
                        .decode(value["data"].as_str().ok_or_else(invalid)?)
                        .map_err(|_| invalid())?;
                    logs.push(stream, &bytes)?;
                } else {
                    logs.finish(&mut value);
                    return serde_json::from_value(value).map_err(|_| unavailable());
                }
            }
        };
        let result = tokio::time::timeout(relay_deadline, exchange).await;
        self.close().await?;
        result.map_err(|_| unavailable())?
    }

    pub async fn close(&mut self) -> AppResult<()> {
        if let Some(child) = self.child.as_mut() {
            drop(child.stdin.take());
            drop(child.stdout.take());
            match tokio::time::timeout(Duration::from_secs(10), child.wait()).await {
                Ok(status) => {
                    status.app_error("ai.agent_cleanup_failed", "无法核实任务 Shell 中继退出")?;
                }
                Err(_) => {
                    child
                        .kill()
                        .await
                        .app_error("ai.agent_cleanup_failed", "任务 Shell 中继回收失败")?;
                    return Err(AppErrorDto::new(
                        "ai.agent_cleanup_timeout",
                        "未收到 WSL 任务环境的退出回执",
                    ));
                }
            }
            self.child.take();
        }
        Ok(())
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "uses the isolated WSL shell and systemd"]
    async fn wsl_dual_stream_tail_and_skill_artifact() {
        use serde_json::json;
        let mut shell = TaskShell::default();
        for skill in [false, true] {
            let mut frame = json!({"capture":true,"project":false,"native":true,"network":false,
                "files":{},"catalog":{},"layout":{},"verify":false,"timeoutMs":10000,
                "command":"printf '%050000d\\n' 0; printf '%050000d\\nerror src/中文.ts:42:3\\n' 0 >&2; exit 7"});
            if skill {
                frame["skill"] = json!({"cwd":"/work","directory":"/skill","files":{"readme":"YQ=="},"env":{},"outputDir":"/work/output"});
                frame["command"] = json!(
                    "printf '%050000d\\n' 0; printf '%050000d\\nerror src/中文.ts:42:3\\n' 0 >&2"
                );
            }
            let receipt: Value = shell.exchange(frame).await.unwrap();
            assert_eq!(
                receipt["exitCode"],
                if skill { 0 } else { 7 },
                "{:?}",
                receipt["error"]
            );
            assert_eq!(receipt["logTruncated"], false);
            assert_eq!(receipt["stdout"].as_str().unwrap().len(), 50001);
            assert!(
                receipt["stderr"]
                    .as_str()
                    .unwrap()
                    .ends_with("src/中文.ts:42:3\n")
            );
            assert_eq!(
                receipt["outputFiles"].as_array().unwrap().len(),
                if skill { 2 } else { 0 }
            );
        }
        shell.close().await.unwrap();
    }
}
