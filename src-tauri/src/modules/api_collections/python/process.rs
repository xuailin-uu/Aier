use crate::{error::AppResult, modules::api_collections::domain::error};
#[cfg(windows)]
use std::time::Duration;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Semaphore;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Clone)]
pub(super) struct Context {
    pub cancel: CancellationToken,
    pub jobs: TaskTracker,
    pub blocking: Arc<Semaphore>,
}
impl Context {
    pub async fn blocking<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        if self.cancel.is_cancelled() {
            return Err(error("python_cancelled", "Python 操作已取消"));
        }
        self.cleanup_blocking(job).await
    }
    pub async fn cleanup_blocking<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "Python 后台操作正在关闭"))?;
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                job()
            })
            .await
            .map_err(|_| error("python_worker_failed", "Python 后台操作异常结束"))?
    }
}

#[allow(dead_code)]
pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub success: bool,
}

/// Paths originate from bounded discovery or an owned venv, never IPC input.
#[cfg(windows)]
pub(super) async fn run(
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    input: Vec<u8>,
    timeout: Duration,
    limit: usize,
    context: &Context,
) -> AppResult<Output> {
    execute(program, args, cwd, input, timeout, limit, context, false).await
}

#[cfg(windows)]
pub(super) async fn run_script(
    program: PathBuf,
    cwd: PathBuf,
    input: Vec<u8>,
    context: &Context,
) -> AppResult<Output> {
    execute(
        program,
        vec![
            "-I".into(),
            "-X".into(),
            "utf8".into(),
            "-u".into(),
            "-c".into(),
            include_str!("runner.py").into(),
        ],
        cwd,
        input,
        Duration::from_secs(10),
        256 * 1024,
        context,
        true,
    )
    .await
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
async fn execute(
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    input: Vec<u8>,
    timeout: Duration,
    limit: usize,
    context: &Context,
    cooperative: bool,
) -> AppResult<Output> {
    use crate::infrastructure::process_job::{ProcessJob, resume_suspended_child};
    use std::{
        process::Stdio,
        sync::atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
    use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    if timeout.is_zero() {
        return Err(error("python_timeout", "Python 操作已到时间上限"));
    }
    let cancel = context.cancel.clone();
    let (mut child, job, launch_error, _executable) = context
        .blocking(move || {
            if cancel.is_cancelled() {
                return Err(error("python_cancelled", "Python 操作已取消"));
            }
            let (executable, program, _) =
                crate::infrastructure::platform::windows::collection_files::open_program(&program)?;
            if !program
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Err(error(
                    "python_executable_invalid",
                    "Python/uv 入口必须为普通本地可执行文件",
                ));
            }
            let system_root = std::env::var_os("SystemRoot")
                .ok_or_else(|| error("python_environment_invalid", "Windows 系统目录不可用"))?;
            let mut command = tokio::process::Command::new(program);
            command
                .args(args)
                .current_dir(&cwd)
                .env_clear()
                .env("SystemRoot", system_root)
                .env("TEMP", &cwd)
                .env("TMP", &cwd)
                .env("UV_PYTHON_DOWNLOADS", "never")
                .env("UV_OFFLINE", "1")
                .env("UV_NO_CONFIG", "1")
                .env("PYTHONUTF8", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0)
                .kill_on_drop(true);
            let child = command
                .spawn()
                .map_err(|_| error("python_start_failed", "无法启动 Python/uv，请重新检测环境"))?;
            let job =
                ProcessJob::attach_with_process_budget(child.id(), Some((4, 256 * 1024 * 1024)))
                    .map(Arc::new);
            let (job, launch_error) = match job {
                Ok(job) => {
                    let result = child
                        .id()
                        .ok_or_else(|| error("python_start_failed", "无法识别 Python 子进程"))
                        .and_then(resume_suspended_child);
                    (Some(job), result.err())
                }
                Err(cause) => (None, Some(cause)),
            };
            // Return even failed suspended children to the async owner, which must
            // await the real process exit rather than relying on kill_on_drop.
            Ok((child, job, launch_error, executable))
        })
        .await?;
    if let Some(cause) = launch_error {
        let _ = child.start_kill();
        let _ = child.wait().await;
        if let Some(job) = job {
            context
                .cleanup_blocking(move || job.terminate_and_wait(Duration::from_secs(1)))
                .await?;
        }
        return Err(cause);
    }
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else {
        if let Some(job) = job {
            context
                .cleanup_blocking(move || job.terminate_and_wait(Duration::from_secs(1)))
                .await?;
        }
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Err(error("python_pipe_failed", "Python 输入输出管道不可用"));
    };
    let used = Arc::new(AtomicUsize::new(0));
    async fn read(
        mut stream: impl AsyncRead + Unpin,
        used: Arc<AtomicUsize>,
        limit: usize,
    ) -> AppResult<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let count = stream
                .read(&mut chunk)
                .await
                .map_err(|_| error("python_pipe_failed", "Python 输出管道已断开"))?;
            if count == 0 {
                return Ok(bytes);
            }
            if used
                .fetch_add(count, Ordering::AcqRel)
                .saturating_add(count)
                > limit
            {
                return Err(error("python_output_limit", "Python 输出超过上限"));
            }
            bytes.extend_from_slice(&chunk[..count]);
        }
    }
    let exit_job = job.clone();
    let operation = async {
        let writing = async {
            stdin
                .write_all(&input)
                .await
                .map_err(|_| error("python_pipe_failed", "Python 输入管道已断开"))?;
            if !cooperative {
                stdin
                    .shutdown()
                    .await
                    .map_err(|_| error("python_pipe_failed", "Python 输入管道已断开"))?;
            }
            Ok::<_, crate::error::AppErrorDto>(())
        };
        let reading = async {
            tokio::try_join!(
                read(stdout, used.clone(), limit),
                read(stderr, used, limit),
                writing
            )
        };
        tokio::pin!(reading);
        let waiting = child.wait();
        tokio::pin!(waiting);
        let ((stdout, stderr, ()), status) = tokio::select! {
            result = &mut reading => (result?, waiting.await.map_err(|_| error("python_wait_failed", "无法确认 Python 子进程退出"))?),
            status = &mut waiting => {
                let status = status.map_err(|_| error("python_wait_failed", "无法确认 Python 子进程退出"))?;
                // A script may leave descendants holding inherited pipes. Reap the
                // whole Job as soon as its root exits, then drain the finite pipes.
                if let Some(job) = exit_job { context.cleanup_blocking(move || job.terminate_and_wait(Duration::from_secs(1))).await?; }
                (reading.await?, status)
            }
        };
        Ok(Output {
            stdout,
            stderr,
            success: status.success(),
        })
    };
    let result = tokio::select! { biased;
        _ = context.cancel.cancelled() => Err(error("python_cancelled", "Python 操作已取消")),
        result = tokio::time::timeout(timeout, operation) => result.unwrap_or_else(|_| Err(error("python_timeout", "Python 操作超时"))),
    };
    if cooperative
        && result
            .as_ref()
            .is_err_and(|cause| cause.code != "collection.python_output_limit")
    {
        // The fixed runner interrupts Python normally first. User code can catch
        // that interruption, so the grace period is followed by a Job barrier.
        let _ = tokio::time::timeout(Duration::from_millis(250), async {
            stdin.write_all(b"{\"cancel\":true}\n").await?;
            stdin.flush().await?;
            child.wait().await.map(|_| ())
        })
        .await;
    }
    if let Some(job) = job {
        context
            .cleanup_blocking(move || job.terminate_and_wait(Duration::from_secs(1)))
            .await?;
    }
    let _ = child.start_kill();
    child
        .wait()
        .await
        .map_err(|_| error("python_cleanup_failed", "Python 子进程尚未释放"))?;
    result
}

#[cfg(any(windows, test))]
pub(super) fn validate_probe(output: &Output, environment: bool) -> AppResult<serde_json::Value> {
    let bad = || {
        error(
            "python_probe_failed",
            "解释器未通过隔离模式与标准库自检，请选择其他 Python",
        )
    };
    if !output.success {
        return Err(bad());
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| bad())?;
    let version = value["version"].as_str().ok_or_else(bad)?;
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3
        || parts[0] != "3"
        || !parts[1]
            .parse::<u8>()
            .is_ok_and(|minor| (10..=14).contains(&minor))
    {
        return Err(error(
            "python_version_unsupported",
            "当前支持通过自检的 CPython 3.10–3.14，请选择其他版本",
        ));
    }
    if value["schemaVersion"] != 1
        || value["isolated"] != true
        || (environment && value["environment"] != true)
        || !matches!(value["architecture"].as_str(), Some("32" | "64"))
        || !value["executable"].is_string()
    {
        return Err(bad());
    }
    Ok(value)
}

pub(super) fn executable(environment: &Path) -> PathBuf {
    environment.join("Scripts").join("python.exe")
}
