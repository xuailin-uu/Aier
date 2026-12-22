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
const LOG_PREVIEW_BYTES: usize = 128 * 1024;
// A structured result is decoded before the model receives a page or a receipt.
// Reserve room for the decoded document and its UTF-8 serialization as well.
const STRUCTURED_OUTPUT_BYTES: usize = crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES / 4;

#[derive(Clone)]
pub(super) struct Cli {
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub runtime: PathBuf,
    pub temp: PathBuf,
    pub slots: Arc<Semaphore>,
    pub cancellation: CancellationToken,
    pub timeout: Duration,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub stdout_truncated: bool,
}

impl Output {
    pub fn search_page(&self, offset: usize) -> Value {
        const PAGE: usize = 8;
        let mut found = self
            .stdout
            .lines()
            .zip(self.stdout.lines().skip(1))
            .filter_map(|(label, link)| {
                let url = link.trim().strip_prefix("└ https://skills.sh/")?;
                let label = label.trim();
                let (reference, installs) = label.split_once(' ').unwrap_or((label, ""));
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
            .peekable();
        let no_results = found.peek().is_none();
        let mut page = found.skip(offset);
        let items = page.by_ref().take(PAGE).collect::<Vec<_>>();
        json!({
            "items":items,
            "nextOffset":page.next().and_then(|_| offset.checked_add(PAGE)),
            "exitCode":self.exit_code, "truncated":self.truncated,
            "stderr":self.stderr,
            "notice":no_results.then(|| self.stdout.lines().rev().find(|line| !line.is_empty())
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

async fn drain(mut stream: impl AsyncRead + Unpin, limit: usize) -> AppResult<(String, bool)> {
    let mut data = Vec::new();
    let mut chunk = vec![0u8; 4096];
    let mut truncated = false;
    loop {
        let count = stream.read(&mut chunk).await.map_err(|_| io_failed())?;
        if count == 0 {
            return Ok((String::from_utf8_lossy(&data).into_owned(), truncated));
        }
        let keep = count.min(limit - data.len());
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
        let structured = args.first().is_some_and(|arg| {
            matches!(arg.as_str(), "find" | "list" | "ls" | "--toolbox-targets" | "--toolbox-install")
        });
        let mut command =
            Command::new(
                self.runtime
                    .join(if cfg!(windows) { "node.exe" } else { "node" }),
            );
        command
            .args(["--max-old-space-size=224", "--v8-pool-size=2"])
            .arg(self.runtime.join("skills-cli/bin/cli.mjs"))
            .args(args);
        let limit = if structured { STRUCTURED_OUTPUT_BYTES } else { LOG_PREVIEW_BYTES };
        let mut output = self.run_program_captured(command, limit).await?;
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
        self.run_program_captured(command, LOG_PREVIEW_BYTES).await
    }

    async fn run_program_captured(&self, command: Command, stdout_bytes: usize) -> AppResult<Output> {
        let temp = self.scratch_dir().await?;
        let result = self.run_program_with_capture(command, temp.path(), &[], stdout_bytes).await;
        blocking(self.slots.clone(), move || {
            temp.close().map_err(|_| io_failed())
        })
        .await?;
        result
    }

    pub(super) async fn run_program_in(
        &self,
        command: Command,
        temp: &Path,
        environment: &[(&str, &Path)],
    ) -> AppResult<Output> {
        self.run_program_with_capture(command, temp, environment, LOG_PREVIEW_BYTES).await
    }

    async fn run_program_with_capture(
        &self,
        mut command: Command,
        temp: &Path,
        environment: &[(&str, &Path)],
        stdout_bytes: usize,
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
                    drain(out, stdout_bytes),
                    drain(err, LOG_PREVIEW_BYTES)
                )?;
                Ok(Output {
                    exit_code: status.code(),
                    stdout: stdout.0,
                    stderr: stderr.0,
                    truncated: stdout.1 || stderr.1,
                    stdout_truncated: stdout.1,
                })
            };
            outcome = tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(failure("ai.cancelled", "Skill CLI 调用已取消")),
                result = tokio::time::timeout(self.timeout, collect) => result.unwrap_or_else(|_| {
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
        if result.exit_code != Some(0) || result.stdout_truncated {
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

#[cfg(test)]
mod tests {
    use super::Output;

    #[tokio::test]
    #[ignore = "requires the packaged Node executable and task-local CLI environment"]
    async fn skill_cli_structured_output_and_deadline_are_independent_of_log_preview() {
        use super::{Cli, Command, Duration, Arc, Semaphore, CancellationToken, STRUCTURED_OUTPUT_BYTES};
        let temporary = tempfile::tempdir().unwrap();
        let runtime = crate::modules::ai::agent::runtime_directory().unwrap();
        let node = runtime.join(if cfg!(windows) { "node.exe" } else { "node" });
        let cli = Cli {
            cwd: temporary.path().into(),
            home: temporary.path().into(),
            runtime,
            temp: temporary.path().into(),
            slots: Arc::new(Semaphore::new(4)),
            cancellation: CancellationToken::new(),
            timeout: Duration::from_secs(3),
        };
        let mut program = Command::new(&node);
        program.args(["-e", "process.stderr.write('e'.repeat(200000)); process.stdout.write(JSON.stringify({payload:'x'.repeat(150000)}));"]);
        let output = cli.run_program_captured(program, STRUCTURED_OUTPUT_BYTES).await.unwrap();
        assert_eq!(output.exit_code, Some(0));
        assert!(output.truncated);
        assert!(!output.stdout_truncated);
        let body: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
        assert_eq!(body["payload"].as_str().unwrap().len(), 150_000);

        let mut short = cli;
        short.timeout = Duration::from_millis(100);
        let mut slow = Command::new(node);
        slow.args(["-e", "setTimeout(() => {}, 15000)"]);
        let error = short.run_program(slow).await.err().unwrap();
        assert_eq!(error.code, "ai.skill_cli_timeout");
    }

    #[test]
    fn skill_search_page_reaches_results_beyond_the_former_catalog_limit() {
        let stdout = (0..267)
            .map(|i| {
                format!(
                    "owner/repo@skill-{i} 1 install\n└ https://skills.sh/owner/repo/skill-{i}\n"
                )
            })
            .collect();
        let result = Output {
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            truncated: false,
            stdout_truncated: false,
        };

        let page = result.search_page(256);
        assert_eq!(page["items"].as_array().unwrap().len(), 8);
        assert_eq!(page["items"][0]["name"], "skill-256");
        assert_eq!(page["nextOffset"], 264);

        let last = result.search_page(264);
        assert_eq!(last["items"][2]["name"], "skill-266");
        assert!(last["nextOffset"].is_null());
        assert!(result.search_page(usize::MAX)["nextOffset"].is_null());
    }
}
