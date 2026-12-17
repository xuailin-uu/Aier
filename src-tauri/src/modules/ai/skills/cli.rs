use crate::error::AppResult;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;

use super::registry::{failure, plain_dir, reparse, safe_relative, safe_under};
use crate::modules::ai::projects::blocking;

static CLI_SLOT: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));
pub(super) static MUTATION: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));
const OUTPUT_LIMIT: usize = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(38);

#[derive(Clone)]
pub(super) struct Cli {
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub runtime: PathBuf,
    pub temp: PathBuf,
    pub slots: Arc<Semaphore>,
    pub cancellation: CancellationToken,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

impl Output {
    pub fn search_page(&self, offset: usize) -> Value {
        const PAGE: usize = 8;
        let lines: Vec<_> = self.stdout.lines().collect();
        let found: Vec<_> = lines
            .windows(2)
            .filter_map(|pair| {
                let url = pair[1].trim().strip_prefix("└ https://skills.sh/")?;
                let (reference, installs) = pair[0]
                    .trim()
                    .split_once(' ')
                    .unwrap_or((pair[0].trim(), ""));
                let (source, name) = reference.rsplit_once('@')?;
                if !source.contains('/')
                    || !super::valid_source(source)
                    || !super::registry::valid_name(name)
                    || url.len() > 256
                    || url.chars().any(char::is_whitespace)
                {
                    return None;
                }
                Some(json!({
                    "reference":reference, "source":source, "name":name,
                    "url":format!("https://skills.sh/{url}"), "installs":installs,
                }))
            })
            .take(256)
            .collect();
        let total = found.len();
        json!({
            "items":found.into_iter().skip(offset).take(PAGE).collect::<Vec<_>>(),
            "nextOffset":(offset.saturating_add(PAGE) < total).then(|| offset + PAGE),
            "exitCode":self.exit_code, "truncated":self.truncated,
            "stderr":self.stderr,
            "notice":(total == 0).then(|| self.stdout.lines().rev().find(|line| !line.is_empty())
                .unwrap_or_default().chars().take(400).collect::<String>()),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target {
    pub id: String,
    pub project_skills_dir: PathBuf,
    pub global_skills_dir: Option<PathBuf>,
}

#[derive(Deserialize)]
pub(super) struct Targets {
    pub version: String,
    pub agents: Vec<Target>,
}

fn io_failed() -> crate::error::AppErrorDto {
    failure("ai.skill_cli_failed", "无法启动或回收 Vercel skills CLI")
}

async fn drain(mut stream: impl AsyncRead + Unpin) -> AppResult<(String, bool)> {
    let mut data = Vec::new();
    let mut chunk = [0; 4096];
    let mut truncated = false;
    loop {
        let count = stream.read(&mut chunk).await.map_err(|_| io_failed())?;
        if count == 0 {
            return Ok((String::from_utf8_lossy(&data).into_owned(), truncated));
        }
        let keep = count.min(OUTPUT_LIMIT - data.len());
        truncated |= keep != count;
        data.extend_from_slice(&chunk[..keep]);
    }
}

// Remote installer diagnostics may contain authenticated URLs. The browser adapter
// only returns its bounded structured page receipt and never forwards process logs.
fn sanitize_cli_log(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.contains("://") && (line.contains('@') || line.contains('?'))
                || line.to_ascii_lowercase().contains("authorization:")
            {
                "[已脱敏的 CLI 输出]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Cli {
    pub async fn run(&self, args: Vec<String>) -> AppResult<Output> {
        self.check_cancelled()?;
        let root = self.runtime.clone();
        let cwd = self.cwd.clone();
        blocking(self.slots.clone(), move || {
            if !cwd.is_dir() {
                return Err(failure(
                    "ai.project_directory_invalid",
                    "技能工作目录不可用，请核对目录授权",
                ));
            }
            let node = root.join(if cfg!(windows) { "node.exe" } else { "node" });
            if !node.is_file() || !root.join("skills-cli/bin/cli.mjs").is_file() {
                return Err(failure(
                    "ai.skill_cli_unavailable",
                    "技能运行环境缺少 Node 或 CLI 入口，请先核对安装状态",
                ));
            }
            Ok(())
        })
        .await?;
        let mut command =
            Command::new(
                self.runtime
                    .join(if cfg!(windows) { "node.exe" } else { "node" }),
            );
        command
            .args(["--max-old-space-size=224", "--v8-pool-size=2"])
            .arg(self.runtime.join("skills-cli/bin/cli.mjs"))
            .args(args);
        let mut output = self.run_program(command).await?;
        output.stdout = sanitize_cli_log(&output.stdout);
        output.stderr = sanitize_cli_log(&output.stderr);
        Ok(output)
    }

    pub(super) async fn install(&self, request: Value) -> AppResult<Output> {
        self.run(vec!["--toolbox-install".into(), request.to_string()])
            .await
    }

    pub(super) async fn scratch_dir(&self) -> AppResult<tempfile::TempDir> {
        let temp_root = self.temp.clone();
        blocking(self.slots.clone(), move || {
            std::fs::create_dir_all(&temp_root).map_err(|_| io_failed())?;
            if !plain_dir(&temp_root) {
                return Err(io_failed());
            }
            tempfile::Builder::new()
                .prefix("skills-cli-")
                .tempdir_in(temp_root)
                .map_err(|_| io_failed())
        })
        .await
    }

    pub(super) async fn run_program(&self, command: Command) -> AppResult<Output> {
        let temp = self.scratch_dir().await?;
        let result = self.run_program_in(command, temp.path(), &[]).await;
        blocking(self.slots.clone(), move || {
            temp.close().map_err(|_| io_failed())
        })
        .await?;
        result
    }

    pub(super) async fn run_program_in(
        &self,
        mut command: Command,
        temp: &Path,
        environment: &[(&str, &Path)],
    ) -> AppResult<Output> {
        let _permit = CLI_SLOT.try_acquire().map_err(|_| {
            failure(
                "ai.skill_cli_busy",
                "另一项 Skill CLI 操作正在运行，请等待其完成",
            )
        })?;
        self.check_cancelled()?;
        command
            .current_dir(&self.cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("APPDATA", self.home.join("AppData/Roaming"))
            .env("LOCALAPPDATA", self.home.join("AppData/Local"))
            .env("TMPDIR", temp)
            .env("TEMP", temp)
            .env("TMP", temp)
            .env("CI", "true")
            .env("NO_COLOR", "1")
            .env("DISABLE_TELEMETRY", "1")
            .env("DO_NOT_TRACK", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("NODE_DISABLE_COMPILE_CACHE", "1")
            .env("NODE_USE_ENV_PROXY", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for key in [
            "PATH",
            "SystemRoot",
            "WINDIR",
            "ComSpec",
            "PATHEXT",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
            "SSL_CERT_FILE",
            "NODE_EXTRA_CA_CERTS",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        for (key, value) in environment {
            command.env(key, value);
        }
        #[cfg(windows)]
        command.creation_flags(0x0800_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
        #[cfg(unix)]
        command.process_group(0);
        let cancellation = self.cancellation.clone();
        #[cfg(windows)]
        let (mut child, job, launch_error) = blocking(self.slots.clone(), move || {
            use crate::infrastructure::process_job::{ProcessJob, resume_suspended_child};
            let child = command.spawn().map_err(|_| io_failed())?;
            match ProcessJob::attach_with_process_budget(child.id(), Some((16, 512 << 20))) {
                Ok(job) => {
                    let error = child
                        .id()
                        .ok_or_else(io_failed)
                        .and_then(resume_suspended_child)
                        .err();
                    Ok((child, Some(job), error))
                }
                Err(error) => Ok((child, None, Some(error))),
            }
        })
        .await?;
        #[cfg(not(windows))]
        let (mut child, launch_error) =
            crate::modules::ai::projects::blocking(self.slots.clone(), move || {
                Ok((command.spawn().map_err(|_| io_failed())?, None))
            })
            .await?;
        #[cfg(unix)]
        let process = ProcessGroup(child.id());
        let mut outcome = Err(io_failed());
        if launch_error.is_none() {
            let out = child.stdout.take().ok_or_else(io_failed)?;
            let err = child.stderr.take().ok_or_else(io_failed)?;
            let collect = async {
                let (status, stdout, stderr) = tokio::try_join!(
                    async {
                        let status = child.wait().await.map_err(|_| io_failed())?;
                        #[cfg(windows)]
                        if let Some(job) = &job {
                            job.terminate();
                        }
                        #[cfg(unix)]
                        process.kill();
                        Ok(status)
                    },
                    drain(out),
                    drain(err)
                )?;
                Ok(Output {
                    exit_code: status.code(),
                    stdout: stdout.0,
                    stderr: stderr.0,
                    truncated: stdout.1 || stderr.1,
                })
            };
            outcome = tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(failure("ai.cancelled", "Skill CLI 调用已取消")),
                result = tokio::time::timeout(TIMEOUT, collect) => result.unwrap_or_else(|_| {
                    Err(failure("ai.skill_cli_timeout", "Vercel skills CLI 执行超时"))
                }),
            };
        }
        #[cfg(windows)]
        if let Some(job) = job {
            blocking(self.slots.clone(), move || {
                job.terminate_and_wait(Duration::from_secs(2))
            })
            .await?;
        }
        #[cfg(unix)]
        process.kill();
        let _ = child.start_kill();
        tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .map_err(|_| io_failed())?
            .map_err(|_| io_failed())?;
        if let Some(error) = launch_error {
            return Err(error);
        }
        outcome
    }

    pub async fn targets(&self) -> AppResult<Targets> {
        let result = self.run(vec!["--toolbox-targets".into()]).await?;
        if result.exit_code != Some(0) || result.truncated {
            return Err(io_failed());
        }
        serde_json::from_str(&result.stdout).map_err(|_| io_failed())
    }

    pub fn root(&self, global: bool) -> &Path {
        if global { &self.home } else { &self.cwd }
    }

    pub fn check_cancelled(&self) -> AppResult<()> {
        if self.cancellation.is_cancelled() {
            return Err(failure("ai.cancelled", "Skill CLI 调用已取消"));
        }
        Ok(())
    }
}

#[cfg(unix)]
struct ProcessGroup(Option<u32>);
#[cfg(unix)]
impl ProcessGroup {
    fn kill(&self) {
        if let Some(id) = self
            .0
            .and_then(|id| i32::try_from(id).ok())
            .filter(|id| *id > 1)
        {
            // SAFETY: the child was created as the leader of its own process group.
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            unsafe {
                kill(-id, 9);
            }
        }
    }
}
#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}

pub(super) fn target_path(target: &Target, root: &Path, global: bool) -> Option<PathBuf> {
    let path = if global {
        target.global_skills_dir.as_ref()?
    } else {
        &target.project_skills_dir
    };
    path.strip_prefix(root)
        .ok()
        .filter(|path| safe_relative_with_hidden(path))?;
    Some(path.clone())
}

fn safe_relative_with_hidden(path: &Path) -> bool {
    path.components().all(|part| {
        matches!(part, std::path::Component::Normal(name)
            if name.to_str().is_some_and(|n| safe_relative(Path::new(n.trim_start_matches('.')))))
    }) && !path.as_os_str().is_empty()
}

pub(super) fn target_state(root: &Path, path: &Path, canonical: &Path) -> AppResult<Option<Value>> {
    if !path.parent().is_some_and(|parent| safe_under(root, parent)) {
        return Err(failure(
            "ai.skill_target_invalid",
            "Skill 目标目录超出范围或包含重解析点",
        ));
    }
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(failure("ai.skill_target_invalid", "Skill 目标路径不可读取")),
    };
    let mode = if reparse(&meta) {
        let actual = path.canonicalize().ok();
        if actual.is_none() || actual != canonical.canonicalize().ok() || !plain_dir(canonical) {
            return Err(failure(
                "ai.skill_target_invalid",
                "Skill 目标链接未指向本范围共享目录",
            ));
        }
        "link"
    } else if !plain_dir(path) {
        return Err(failure(
            "ai.skill_target_invalid",
            "Skill 目标与现有文件冲突",
        ));
    } else if path == canonical {
        "shared"
    } else {
        "copy"
    };
    Ok(Some(
        json!({ "path": path, "kind": mode, "installed": path.join("SKILL.md").is_file() }),
    ))
}
