//! Task-owned Bash executor with scoped writeback and read-only WSL drive mounts.
use std::{process::Stdio, time::Duration};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

const RELAY: &str = include_str!("relay.py");
const WORKER: &str = include_str!("worker.py");
const DRIVE_HELPER: &str = include_str!("drive_files.py");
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
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolchainStatus {
    pub bash: Option<String>,
    pub node: Option<String>,
    pub python: Option<String>,
    pub sandbox_ready: bool,
}

const TOOLCHAIN_PROBE: &str = r#"
probe() {
    version=$(/usr/bin/timeout --kill-after=1s 3s "$2" --version 2>/dev/null | /usr/bin/head -c 128 | /usr/bin/head -n 1)
    if [ -n "$version" ]; then printf '%s\t%s\n' "$1" "$version"; fi
}
probe bash /bin/bash
probe python /usr/bin/python3
for node in "$HOME/.nvm/versions/node/v24.18.0/bin/node" /usr/local/bin/node /usr/bin/node; do
    if [ -x "$node" ] && [ "$(/usr/bin/readlink -f "$node")" = "$node" ]; then
        probe node "$node"
        break
    fi
done
if [ -x /usr/bin/bwrap ] && [ -d /run/systemd/system ] && [ -f /sys/fs/cgroup/cgroup.controllers ]; then
    printf 'sandbox\tready\n'
fi
"#;

pub(crate) async fn probe_toolchain() -> AppResult<AgentToolchainStatus> {
    let _slot = acquire_slot()?;
    #[cfg(windows)]
    let mut command = shell_entry()?;
    #[cfg(not(windows))]
    let mut command = Command::new("/bin/sh");
    #[cfg(windows)]
    command.arg("/bin/sh");
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        command
            .args(["-c", TOOLCHAIN_PROBE])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| AppErrorDto::new("ai.task_shell_timeout", "检测 WSL 工具超时"))?
    .map_err(|_| unavailable())?;
    if !output.status.success() {
        return Err(unavailable());
    }
    let result = String::from_utf8_lossy(&output.stdout);
    let field = |key: &str| {
        result.lines().find_map(|line| {
            let (name, version) = line.split_once('\t')?;
            (name == key
                && !version.is_empty()
                && version.len() <= 128
                && version
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() || byte == b' '))
            .then(|| version.to_owned())
        })
    };
    Ok(AgentToolchainStatus {
        bash: field("bash"),
        node: field("node"),
        python: field("python"),
        sandbox_ready: field("sandbox").as_deref() == Some("ready"),
    })
}

#[cfg(windows)]
fn shell_entry() -> AppResult<Command> {
    let root = std::env::var_os("SystemRoot").ok_or_else(unavailable)?;
    let mut command = Command::new(std::path::PathBuf::from(root).join("System32/wsl.exe"));
    command.creation_flags(0x08000000);
    command.args(["--cd", "/", "--exec"]).env_remove("WSLENV");
    Ok(command)
}

pub(crate) fn validate_path(path: &str) -> AppResult<()> {
    // Linux path syscalls include the longest private staging mount and NUL.
    if path.len() + "/tmp/transaction/external/".len() >= 4096 {
        return Err(invalid());
    }
    for part in path.split('/') {
        super::projects::validate_leaf(part).map_err(|_| invalid())?;
    }
    Ok(())
}
#[derive(Clone)]
pub(super) struct OriginalImage {
    pub name: String,
    pub sequence: i64,
    pub path: std::path::PathBuf,
    pub bytes: u64,
}

impl OriginalImage {
    pub(super) fn filename(id: &str, mime: &str) -> AppResult<String> {
        let id = uuid::Uuid::parse_str(id).map_err(|_| invalid())?;
        let extension = match mime {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/png" => "png",
            _ => return Err(invalid()),
        };
        Ok(format!("{id}.{extension}"))
    }

    pub(super) async fn open(&self) -> AppResult<tokio::fs::File> {
        let missing = || AppErrorDto::new("ai.attachment_not_found", "历史图片文件不可用");
        let metadata = tokio::fs::symlink_metadata(&self.path)
            .await
            .map_err(|_| missing())?;
        if !metadata.is_file() || metadata.len() != self.bytes {
            return Err(missing());
        }
        tokio::fs::File::open(&self.path)
            .await
            .map_err(|_| missing())
    }
}

#[derive(Default)]
pub(super) struct TaskShell {
    pub(super) originals: Vec<OriginalImage>,
    pub(super) environment: std::collections::BTreeMap<String, String>,
    child: Option<Child>,
}
impl TaskShell {
    pub(super) async fn exchange<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
    ) -> AppResult<T> {
        let _permit = acquire_slot()?;
        self.exchange_admitted(frame, None).await
    }

    pub(super) async fn exchange_logged<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
        store: &crate::infrastructure::ai_agent_repository::AgentJournal,
    ) -> AppResult<T> {
        let _permit = acquire_slot()?;
        self.exchange_admitted(frame, Some(store)).await
    }

    // SDK fallbacks share the existing two WSL processes. A wider read window
    // must queue here rather than reporting a spurious busy error.
    pub(super) async fn read_only<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> AppResult<T> {
        self.read_only_at(frame, cancellation, None).await
    }

    pub(super) async fn read_only_at<T: serde::de::DeserializeOwned>(
        &mut self,
        frame: Value,
        cancellation: &tokio_util::sync::CancellationToken,
        store: Option<&crate::infrastructure::ai_agent_repository::AgentJournal>,
    ) -> AppResult<T> {
        let _permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled","任务已取消")),
            permit = SLOTS.acquire() => permit.map_err(|_| AppErrorDto::new("ai.cancelled","任务已关闭"))?,
        };
        self.exchange_admitted(frame, store).await
    }

    async fn exchange_admitted<T: serde::de::DeserializeOwned>(
        &mut self,
        mut frame: Value,
        store: Option<&crate::infrastructure::ai_agent_repository::AgentJournal>,
    ) -> AppResult<T> {
        let framed = frame["capture"] == true;
        // Resolve from the task's authorized set, never from a model-supplied host path.
        let mut images = Vec::new();
        if framed
            && frame.get("skill").is_none()
            && let Some(command) = frame["command"].as_str()
        {
            let mut total = 0_u64;
            for suffix in command.split("/inputs/images/").skip(1) {
                let name = suffix
                    .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-'))
                    .next()
                    .unwrap_or_default();
                if name.is_empty() || images.iter().any(|(key, _, _)| *key == name) {
                    continue;
                }
                let image = self
                    .originals
                    .iter()
                    .find(|item| item.name == name)
                    .ok_or_else(|| {
                        AppErrorDto::new(
                            "ai.attachment_not_found",
                            "历史图片不存在或不属于本轮可读范围",
                        )
                    })?;
                total = total.saturating_add(image.bytes);
                if total > super::chat::ORIGINAL_STAGING_BYTES {
                    return Err(AppErrorDto::new(
                        "ai.attachment_total_limit",
                        format!(
                            "本次命令原图超过临时挂载空间 {} MiB，请分批处理",
                            super::chat::ORIGINAL_STAGING_BYTES >> 20
                        ),
                    ));
                }
                images.push((image.name.clone(), image.bytes, image.open().await?));
            }
        }
        if !images.is_empty() {
            frame["originals"] = serde_json::json!(
                images
                    .iter()
                    .map(|(name, size, _)| (name, size))
                    .collect::<Vec<_>>()
            );
        }
        if framed || store.is_some() {
            frame["logFrames"] = serde_json::json!(true);
        }
        if framed {
            frame["fileFrames"] = serde_json::json!(true);
        }
        // Keep metadata and binary payloads separate. This avoids constructing another
        // base64 JSON snapshot and lets the WSL worker stage one bounded block at a time.
        let files = std::mem::replace(&mut frame["files"], serde_json::json!({}));
        if let Some(files) = files.as_object() {
            let sizes = files.iter().map(|(name, encoded)| {
                let encoded = encoded.as_str().ok_or_else(invalid)?;
                Ok((name, encoded.trim_end_matches('=').len() * 6 / 8))
            }).collect::<AppResult<Vec<_>>>()?;
            frame["snapshotFiles"] = serde_json::json!(sizes);
        }
        if !self.environment.is_empty() && !frame["command"].is_null() {
            frame["environment"] = serde_json::json!(self.environment);
        }
        // The worker enforces the command deadline. Leave time for WSL startup,
        // collection and receipt delivery before timing out the private pipe.
        let command_ms = frame["timeoutMs"]
            .as_u64()
            .filter(|ms| (1..=super::sandbox::MAX_COMMAND_TIMEOUT_MS).contains(ms))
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
        let storage = if frame["project"] == true && framed && !frame["command"].is_null() {
            "project"
        } else {
            "transient"
        };
        let mut payload = frame.to_string().into_bytes();
        payload.push(b'\n');
        #[cfg(windows)]
        let mut command = {
            let mut command = shell_entry()?;
            command.arg("/usr/bin/python3");
            command
        };
        #[cfg(not(windows))]
        let mut command = Command::new("/usr/bin/python3");
        command
            .env_remove("WSLENV")
            .args([
                "-I",
                "-c",
                RELAY,
                &(command_ms.div_ceil(1000) + 3).to_string(),
                storage,
                if frame["writableDrives"] == true && frame["acceptancePython"].is_null() {
                    "writable-drives"
                } else {
                    "readonly-drives"
                },
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = self.child.insert(command.spawn().map_err(|error| {
            tracing::warn!(os_code = error.raw_os_error(), "Unable to start the WSL task relay");
            unavailable()
        })?);
        let mut stored_logs = super::tool_logs::StoredCapture::default();
        let exchange = async {
            let input = child.stdin.as_mut().ok_or_else(unavailable)?;
            for script in [WORKER, DRIVE_HELPER] {
                input.write_u64_le(script.len() as u64).await.map_err(|_| unavailable())?;
                input.write_all(script.as_bytes()).await.map_err(|_| unavailable())?;
            }
            input.write_all(&payload).await.map_err(|_| unavailable())?;
            // Raw bytes follow the bounded JSON frame, outside snapshots, logs and writeback.
            for (_, size, file) in images {
                let written = tokio::io::copy(
                    &mut file.take(size),
                    child.stdin.as_mut().ok_or_else(unavailable)?,
                )
                .await
                .map_err(|_| unavailable())?;
                if written != size {
                    return Err(unavailable());
                }
            }
            if let Some(files) = files.as_object() {
                let output = child.stdin.as_mut().ok_or_else(unavailable)?;
                let mut block = vec![0; 48 * 1024];
                for encoded in files.values() {
                    for encoded in encoded.as_str().ok_or_else(invalid)?.as_bytes().chunks(64 * 1024) {
                        let n = STANDARD.decode_slice(encoded, &mut block).map_err(|_| invalid())?;
                        output.write_all(&block[..n]).await.map_err(|_| unavailable())?;
                    }
                }
            }
            let mut input = BufReader::new(child.stdout.as_mut().ok_or_else(unavailable)?);
            let mut logs = super::tool_logs::Capture::default();
            let mut files = serde_json::Map::new();
            loop {
                let mut data = Vec::new();
                input
                    .read_until(b'\n', &mut data)
                    .await
                    .map_err(|_| unavailable())?;
                if data.is_empty() {
                    return Err(unavailable());
                }
                if !framed && store.is_none() {
                    return serde_json::from_slice::<Value>(&data).map_err(|_| unavailable());
                }
                let mut value: Value = serde_json::from_slice(&data).map_err(|_| unavailable())?;
                if let Some(stream) = value["log"].as_str() {
                    let bytes = STANDARD
                        .decode(value["data"].as_str().ok_or_else(invalid)?)
                        .map_err(|_| invalid())?;
                    if let Some(store) = store {
                        stored_logs.push(store, stream, &bytes).await?;
                    } else {
                        logs.push(stream, &bytes)?;
                    }
                } else if let Some(path) = value["file"].as_str() {
                    let size = value["bytes"].as_u64().ok_or_else(invalid)?;
                    let mut remaining = size;
                    let mut encoded = String::new();
                    let mut block = vec![0; 48 * 1024];
                    while remaining > 0 {
                        let n = remaining.min(block.len() as u64) as usize;
                        input.read_exact(&mut block[..n]).await.map_err(|_| unavailable())?;
                        STANDARD.encode_string(&block[..n], &mut encoded);
                        remaining -= n as u64;
                    }
                    if files.insert(path.to_owned(), Value::String(encoded)).is_some() {
                        return Err(invalid());
                    }
                } else {
                    if !files.is_empty() && value["error"].is_null() {
                        value["files"] = Value::Object(files);
                    }
                    logs.finish(&mut value);
                    return Ok(value);
                }
            }
        };
        let result = tokio::time::timeout(relay_deadline, exchange).await;
        let result = self.close().await.and_then(|()| match result {
            Ok(Err(error)) if framed && error.code == "ai.task_shell_unavailable" => {
                Err(AppErrorDto::new(
                    "ai.agent_operation_uncertain",
                    "WSL 命令回执未完整返回，请先核对目标状态",
                ))
            }
            Ok(result) => result,
            Err(_) if framed => Err(AppErrorDto::new(
                "ai.task_shell_timeout",
                "等待 WSL 命令回执超时，请先核对目标状态",
            )),
            Err(_) => Err(unavailable()),
        });
        match result {
            Ok(mut value) => {
                if value["exitCode"].is_number() || frame["command"].is_string() || frame["command"].is_object() {
                    value["timeoutMs"] = serde_json::json!(command_ms);
                }
                if let Some(store) = store {
                    let complete = value["error"].is_null() && value["logTruncated"] != true;
                    stored_logs.finish(store, &mut value, complete).await;
                }
                serde_json::from_value(value).map_err(|_| unavailable())
            }
            Err(mut error) => {
                if let Some(store) = store {
                    let refs = stored_logs.finish(store, &mut serde_json::json!({}), false).await;
                    if !refs.is_empty() {
                        error.message.push_str(&format!("（部分日志 {}）", serde_json::json!(refs)));
                    }
                }
                Err(error)
            }
        }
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
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires WSL, systemd and a mounted D drive"]
    async fn wsl_drive_access_is_per_command_and_verification_stays_read_only() {
        let fixture = tempfile::tempdir_in("/mnt/d/DeveloperToolbox").unwrap();
        let mut shell = TaskShell::default();
        for (name, writable, verify, allowed) in [
            ("full", true, false, true),
            ("approval", false, false, false),
            ("verify", true, true, false),
        ] {
            let target = fixture.path().join(name);
            let result: Value = shell
                .exchange(serde_json::json!({
                    "capture":true,"project":true,"native":true,"network":false,
                    "files":{},"catalog":{},"layout":{},"verify":verify,"timeoutMs":10000,
                    "writableDrives":writable,
                    "command":format!("mkdir '{}' && echo ok > '{}/result'", target.display(), target.display())
                }))
                .await
                .unwrap();
            if allowed {
                assert_eq!(result["exitCode"], 0, "{result}");
                assert_eq!(std::fs::read_to_string(target.join("result")).unwrap(), "ok\n");
            } else {
                assert!(result["stderr"].as_str().unwrap().contains("Read-only file system"), "{result}");
                assert!(!target.exists());
            }
        }
        shell.close().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "uses the isolated WSL shell and systemd"]
    async fn wsl_streams_a_large_binary_snapshot_and_runs_beyond_the_old_deadline() {
        let input = (0..(7 * 1024 * 1024 + 1)).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let mut shell = TaskShell::default();
        let input = STANDARD.encode(input);
        let timeout = super::super::sandbox::command_timeout(Some(25_000), 30_000).unwrap();
        let received: Value = shell.exchange(serde_json::json!({
            "capture":true,"project":false,"native":true,"network":false,
            "files":{"/work/source.bin":input},"catalog":{},"layout":{},"verify":false,"timeoutMs":timeout,
            "command":"sleep 16; cp /work/source.bin /work/result.bin; printf 'verified\\n'"
        })).await.unwrap();
        assert_eq!(received["exitCode"], 0, "{:?}", received["error"]);
        assert_eq!(received["stdout"], "verified\n");
        assert_eq!(received["files"]["/work/source.bin"], input);
        assert_eq!(received["files"]["/work/result.bin"], input);
        shell.close().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "runs a real command beyond six minutes in the isolated WSL shell"]
    async fn wsl_explicit_command_deadline_beyond_six_minutes() {
        let mut shell = TaskShell::default();
        let deadline = super::super::sandbox::command_timeout(Some(375_000), 30_000).unwrap();
        let receipt: Value = shell
            .exchange(serde_json::json!({
                "capture":true,"project":false,"native":true,"network":false,
                "files":{},"catalog":{},"layout":{},"verify":false,"timeoutMs":deadline,
                "command":"sleep 361; printf 'stdout-tail\\n'; printf 'stderr-tail\\n' >&2; exit 7"
            }))
            .await
            .unwrap();
        assert_eq!(receipt["exitCode"], 7, "{:?}", receipt["error"]);
        assert_eq!(receipt["stdout"], "stdout-tail\n");
        assert_eq!(receipt["stderr"], "stderr-tail\n");
        assert_eq!(receipt["logTruncated"], false);
        shell.close().await.unwrap();
        assert!(shell.child.is_none());
    }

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
