use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::parser_engine_repository::ParserEngineRepository;
use crate::modules::parser_engines::domain::{
    MarkItDownConfig, MarkItDownSampleResult, MarkItDownSampleSuiteResult, MarkItDownSettings,
    MinerUConfig, MinerUInvocationMode, MinerUSettings, ParserEngineKind, ParserEngineSettings,
    ParserEngineTestResult, ParserEngineTestStatus, ParserSecretChange,
    RunMarkItDownSamplesRequest, SaveMarkItDownConfigRequest, SaveMinerUConfigRequest,
    TestMarkItDownRequest, TestMinerURequest, normalize_markitdown_config, normalize_mineru_config,
    validate_api_key,
};
use crate::modules::parser_engines::samples::{SampleFile, create_markitdown_samples};

const MAX_PROCESS_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_HEALTH_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_SAMPLE_PREVIEW_CHARS: usize = 1_200;
const MAX_SAMPLE_SUITE_DIRECTORIES: usize = 5;

struct ProcessOutcome {
    status: Option<ExitStatus>,
    timed_out: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

pub struct ParserEngineService {
    repository: ParserEngineRepository,
    app_data: PathBuf,
    client: Client,
    process_slots: Arc<Semaphore>,
    blocking_slots: Arc<Semaphore>,
}

impl ParserEngineService {
    pub fn new(
        repository: ParserEngineRepository,
        app_data: &Path,
        blocking_slots: Arc<Semaphore>,
    ) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .user_agent("developer-toolbox/0.1")
            .build()
            .map_err(|_| {
                AppErrorDto::new(
                    "parser_engine.client_initialization_failed",
                    "无法初始化解析引擎连接客户端",
                )
            })?;
        Ok(Self {
            repository,
            app_data: app_data.to_owned(),
            client,
            process_slots: Arc::new(Semaphore::new(1)),
            blocking_slots,
        })
    }

    pub(crate) async fn editor_key(&self) -> AppResult<String> {
        self.repository
            .api_key()
            .await?
            .map(|key| key.to_string())
            .ok_or_else(|| {
                AppErrorDto::new("parser_engine.api_key_missing", "尚未保存 MinerU API Key")
            })
    }

    pub async fn get_settings(&self) -> AppResult<ParserEngineSettings> {
        self.repository.get_settings().await
    }

    pub async fn save_markitdown(
        &self,
        request: SaveMarkItDownConfigRequest,
    ) -> AppResult<MarkItDownSettings> {
        let config = normalize_markitdown_config(request.config)?;
        self.repository.save_markitdown(&config).await
    }

    pub async fn save_mineru(&self, request: SaveMinerUConfigRequest) -> AppResult<MinerUSettings> {
        let config = normalize_mineru_config(request.config)?;
        let api_key = self.resolve_api_key(request.api_key_change).await?;
        self.repository
            .save_mineru(&config, api_key.as_deref().map(|value| value.as_str()))
            .await
    }

    pub async fn test_markitdown(
        &self,
        request: TestMarkItDownRequest,
    ) -> AppResult<ParserEngineTestResult> {
        let config = normalize_markitdown_config(request.config)?;
        let started = Instant::now();
        let result = self.run_markitdown_probe(&config, started).await;
        self.repository
            .record_markitdown_test_if_matching(&config, &result)
            .await?;
        Ok(result)
    }

    pub async fn install_and_test_markitdown(
        &self,
        request: TestMarkItDownRequest,
        cancellation: &CancellationToken,
    ) -> AppResult<ParserEngineTestResult> {
        if cancellation.is_cancelled() {
            return Err(install_cancelled());
        }
        let config = normalize_markitdown_config(request.config)?;
        let _permit = self.process_slots.try_acquire().map_err(|_| {
            AppErrorDto::new("parser_engine.busy", "另一个解析引擎操作尚未结束").retryable()
        })?;
        let started = Instant::now();
        let mut test = self
            .probe_markitdown(&config, started, Some(cancellation))
            .await;
        if test.code == "parser_engine.executable_not_found"
            && is_automatic_markitdown(&config.executable_path)
        {
            let tools = self.app_data.join("parser-engine-tools");
            let bin = tools.join("bin");
            self.install_markitdown_package(&tools, &bin, cancellation)
                .await?;
            test = self
                .probe_markitdown(&config, started, Some(cancellation))
                .await;
        }
        if cancellation.is_cancelled() {
            return Err(install_cancelled());
        }
        self.repository
            .record_markitdown_test_if_matching(&config, &test)
            .await?;
        Ok(test)
    }

    async fn install_markitdown_package(
        &self,
        tools: &Path,
        bin: &Path,
        cancellation: &CancellationToken,
    ) -> AppResult<()> {
        tokio::fs::create_dir_all(bin).await.app_error(
            "parser_engine.markitdown_install_directory",
            "无法创建 MarkItDown 安装目录",
        )?;
        let uv = resolve_process_executable("uv").await;
        let mut command = Command::new(uv);
        command
            .current_dir(tools)
            .env("UV_TOOL_DIR", tools.join("environments"))
            .env("UV_TOOL_BIN_DIR", bin)
            .env("UV_PYTHON_INSTALL_DIR", tools.join("python"))
            .env("UV_CACHE_DIR", tools.join("cache"))
            .args([
                "--no-config",
                "--no-progress",
                "tool",
                "install",
                "markitdown[all]",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        configure_process(&mut command);
        #[cfg(windows)]
        let launch_slot = tokio::select! {
            _ = cancellation.cancelled() => return Err(install_cancelled()),
            slot = self.blocking_slots.clone().acquire_owned() => slot.map_err(|_| install_cancelled())?,
        };
        #[cfg(windows)]
        command.creation_flags(
            windows::Win32::System::Threading::CREATE_NO_WINDOW.0
                | windows::Win32::System::Threading::CREATE_SUSPENDED.0,
        );
        let mut child = command.spawn().map_err(|_| {
            AppErrorDto::new(
                "parser_engine.uv_unavailable",
                "无法启动 uv，安装 uv 后可重试",
            )
        })?;
        #[cfg(windows)]
        let job = {
            use crate::infrastructure::process_job::{ProcessJob, resume_suspended_child};
            let process_id = child.id();
            let attached = tokio::task::spawn_blocking(move || {
                let _slot = launch_slot;
                let job = ProcessJob::attach(process_id)?;
                resume_suspended_child(process_id.ok_or_else(install_cancelled)?)?;
                Ok(job)
            })
            .await;
            match attached {
                Ok(Ok(job)) => job,
                result => {
                    let _ = child.kill().await;
                    return match result {
                        Ok(Err(error)) => Err(error),
                        _ => Err(AppErrorDto::new(
                            "parser_engine.install_worker",
                            "无法启动安装进程",
                        )),
                    };
                }
            }
        };
        let result = tokio::select! {
            _ = cancellation.cancelled() => Err(install_cancelled()),
            result = tokio::time::timeout(Duration::from_secs(300), child.wait()) => match result {
                Ok(Ok(status)) if status.success() => Ok(()),
                Ok(_) => Err(AppErrorDto::new("parser_engine.markitdown_install_failed", "uv 无法安装 MarkItDown，请检查 Python 和软件包源连接")),
                Err(_) => Err(AppErrorDto::new("parser_engine.markitdown_install_timeout", "MarkItDown 安装超过 5 分钟")),
            },
        };
        if result.is_err() {
            #[cfg(windows)]
            job.terminate();
            let _ = child.kill().await;
        }
        result
    }

    pub async fn test_mineru(
        &self,
        request: TestMinerURequest,
    ) -> AppResult<ParserEngineTestResult> {
        let config = normalize_mineru_config(request.config)?;
        let api_key = self.resolve_api_key(request.api_key_change).await?;
        let started = Instant::now();
        let result = match config.mode {
            MinerUInvocationMode::Local => self.test_mineru_local(&config, started).await,
            MinerUInvocationMode::Api => {
                self.test_mineru_api(
                    &config,
                    api_key.as_deref().map(|value| value.as_str()),
                    started,
                )
                .await
            }
        };
        self.repository
            .record_mineru_test_if_matching(
                &config,
                api_key.as_deref().map(|value| value.as_str()),
                &result,
            )
            .await?;
        Ok(result)
    }

    pub async fn run_markitdown_samples(
        &self,
        request: RunMarkItDownSamplesRequest,
    ) -> AppResult<MarkItDownSampleSuiteResult> {
        let config = normalize_markitdown_config(request.config)?;
        let sample_root = self.app_data.join("parser-engine-tests");
        cleanup_old_sample_suites(&sample_root).await;
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let directory_name = format!(
            "markitdown-{}-{}",
            Utc::now().format("%Y%m%d-%H%M%S"),
            &suffix[..8]
        );
        let output_directory = sample_root.join(directory_name);
        let input_directory = output_directory.join("input");
        let markdown_directory = output_directory.join("output");
        let generation_directory = input_directory.clone();
        let blocking_permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                AppErrorDto::new(
                    "parser_engine.sample_generation_unavailable",
                    "测试文件生成暂不可用",
                )
            })?;
        let samples = tokio::task::spawn_blocking(move || {
            let _permit = blocking_permit;
            create_markitdown_samples(&generation_directory)
        })
        .await
        .map_err(|_| {
            AppErrorDto::new(
                "parser_engine.sample_generation_failed",
                "生成 MarkItDown 测试文件失败",
            )
        })??;
        tokio::fs::create_dir_all(&markdown_directory)
            .await
            .app_error(
                "parser_engine.sample_directory_failed",
                "无法创建 MarkItDown 测试输出目录",
            )?;

        let _process_permit = self.process_slots.acquire().await.map_err(|_| {
            AppErrorDto::new("parser_engine.test_unavailable", "MarkItDown 测试暂不可用")
        })?;
        let mut results = Vec::with_capacity(samples.len());
        for sample in samples {
            results.push(
                self.run_markitdown_sample(&config, &sample, &markdown_directory)
                    .await,
            );
        }
        let succeeded =
            u16::try_from(results.iter().filter(|item| item.success).count()).unwrap_or(u16::MAX);
        let failed = u16::try_from(results.len()).unwrap_or(u16::MAX) - succeeded;
        Ok(MarkItDownSampleSuiteResult {
            output_directory: output_directory.to_string_lossy().into_owned(),
            succeeded,
            failed,
            results,
        })
    }

    async fn run_markitdown_probe(
        &self,
        config: &MarkItDownConfig,
        started: Instant,
    ) -> ParserEngineTestResult {
        let _process_permit = match self.process_slots.acquire().await {
            Ok(permit) => permit,
            Err(_) => {
                return failed_result(
                    ParserEngineKind::MarkItDown,
                    started,
                    "parser_engine.test_unavailable",
                    "MarkItDown 测试暂不可用",
                    None,
                );
            }
        };
        self.probe_markitdown(config, started, None).await
    }

    async fn probe_markitdown(
        &self,
        config: &MarkItDownConfig,
        started: Instant,
        cancellation: Option<&CancellationToken>,
    ) -> ParserEngineTestResult {
        let probe_directory = self
            .app_data
            .join("parser-engine-tests")
            .join(format!(".probe-{}", uuid::Uuid::new_v4().simple()));
        let input_path = probe_directory.join("probe.txt");
        let output_path = probe_directory.join("probe.md");
        let marker = "Developer Toolbox MarkItDown probe";
        if tokio::fs::create_dir_all(&probe_directory).await.is_err()
            || tokio::fs::write(&input_path, marker.as_bytes())
                .await
                .is_err()
        {
            return failed_result(
                ParserEngineKind::MarkItDown,
                started,
                "parser_engine.probe_write_failed",
                "无法创建 MarkItDown 探测文件",
                None,
            );
        }
        let args = vec![
            input_path.as_os_str().to_owned(),
            OsString::from("-o"),
            output_path.as_os_str().to_owned(),
        ];
        let executable =
            resolve_markitdown_executable(&config.executable_path, &self.app_data).await;
        let outcome = run_process(
            &executable,
            &args,
            Duration::from_secs(u64::from(config.timeout_seconds)),
            cancellation,
        )
        .await;
        let result = match outcome {
            Err(error) => failed_result(
                ParserEngineKind::MarkItDown,
                started,
                &error.code,
                &error.message,
                None,
            ),
            Ok(outcome) if outcome.timed_out => failed_result(
                ParserEngineKind::MarkItDown,
                started,
                "parser_engine.markitdown_timeout",
                "MarkItDown 探测解析超时",
                None,
            ),
            Ok(outcome) if !outcome.status.is_some_and(|status| status.success()) => failed_result(
                ParserEngineKind::MarkItDown,
                started,
                "parser_engine.markitdown_failed",
                "MarkItDown 无法完成测试文件解析",
                bounded_process_detail(&outcome),
            ),
            Ok(_) => match tokio::fs::read_to_string(&output_path).await {
                Ok(output) if output.contains(marker) => healthy_result(
                    ParserEngineKind::MarkItDown,
                    started,
                    "parser_engine.markitdown_healthy",
                    "MarkItDown 已安装并可正常解析文件",
                    Some("已完成纯文本到 Markdown 的端到端探测。".into()),
                ),
                _ => failed_result(
                    ParserEngineKind::MarkItDown,
                    started,
                    "parser_engine.markitdown_invalid_output",
                    "MarkItDown 已运行，但测试输出无效",
                    None,
                ),
            },
        };
        let _ = tokio::fs::remove_dir_all(&probe_directory).await;
        result
    }

    async fn test_mineru_local(
        &self,
        config: &MinerUConfig,
        started: Instant,
    ) -> ParserEngineTestResult {
        let _process_permit = match self.process_slots.acquire().await {
            Ok(permit) => permit,
            Err(_) => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.test_unavailable",
                    "MinerU 测试暂不可用",
                    None,
                );
            }
        };
        let executable = resolve_process_executable(&config.executable_path).await;
        let outcome = run_process(
            &executable,
            &[OsString::from("--help")],
            Duration::from_secs(u64::from(config.timeout_seconds)),
            None,
        )
        .await;
        match outcome {
            Err(error) => failed_result(
                ParserEngineKind::MinerU,
                started,
                &error.code,
                &error.message,
                None,
            ),
            Ok(outcome) if outcome.timed_out => failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_timeout",
                "MinerU 本地命令探测超时",
                None,
            ),
            Ok(outcome) if outcome.status.is_some_and(|status| status.success()) => healthy_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_local_healthy",
                "MinerU 本地命令可用",
                Some("命令入口检查通过；模型与推理运行时请在首次实际解析时确认。".into()),
            ),
            Ok(outcome) => failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_local_failed",
                "MinerU 本地命令不可用",
                bounded_process_detail(&outcome),
            ),
        }
    }

    async fn test_mineru_api(
        &self,
        config: &MinerUConfig,
        api_key: Option<&str>,
        started: Instant,
    ) -> ParserEngineTestResult {
        let _operation_permit = match self.process_slots.acquire().await {
            Ok(permit) => permit,
            Err(_) => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.test_unavailable",
                    "MinerU 测试暂不可用",
                    None,
                );
            }
        };
        let url = format!("{}/v1/health", config.api_base_url);
        let mut request = self.client.get(url);
        if let Some(api_key) = api_key.filter(|value| !value.is_empty()) {
            request = request.bearer_auth(api_key);
        }
        let response = match tokio::time::timeout(
            Duration::from_secs(u64::from(config.timeout_seconds)),
            request.send(),
        )
        .await
        {
            Err(_) => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_timeout",
                    "MinerU API 健康检查超时",
                    None,
                );
            }
            Ok(Err(_)) => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_unreachable",
                    "无法连接 MinerU API，请检查地址和网络状态",
                    None,
                );
            }
            Ok(Ok(response)) => response,
        };
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_api_authentication_failed",
                "MinerU API 拒绝了当前 API Key",
                None,
            );
        }
        if !response.status().is_success() {
            return failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_api_health_failed",
                "MinerU API 健康检查返回异常状态",
                Some(format!("HTTP {}", response.status().as_u16())),
            );
        }
        let body = match read_response_bounded(response, MAX_HEALTH_RESPONSE_BYTES).await {
            Ok(body) => body,
            Err(error) => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    &error.code,
                    &error.message,
                    None,
                );
            }
        };
        let value: Value = match serde_json::from_slice(&body) {
            Ok(Value::Object(values)) => Value::Object(values),
            _ => {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_invalid_response",
                    "MinerU API 健康检查响应格式无效",
                    None,
                );
            }
        };
        healthy_result(
            ParserEngineKind::MinerU,
            started,
            "parser_engine.mineru_api_healthy",
            "MinerU V1 API 连接成功",
            health_details(&value),
        )
    }

    async fn run_markitdown_sample(
        &self,
        config: &MarkItDownConfig,
        sample: &SampleFile,
        output_directory: &Path,
    ) -> MarkItDownSampleResult {
        let started = Instant::now();
        let file_name = sample
            .path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("sample")
            .to_owned();
        let output_path = output_directory.join(format!("{file_name}.md"));
        let args = vec![
            sample.path.as_os_str().to_owned(),
            OsString::from("-o"),
            output_path.as_os_str().to_owned(),
        ];
        let executable =
            resolve_markitdown_executable(&config.executable_path, &self.app_data).await;
        let outcome = run_process(
            &executable,
            &args,
            Duration::from_secs(u64::from(config.timeout_seconds)),
            None,
        )
        .await;
        let latency_ms = elapsed_millis(started);
        let outcome = match outcome {
            Err(error) => {
                return MarkItDownSampleResult {
                    file_name,
                    format: sample.format.into(),
                    success: false,
                    latency_ms,
                    output_path: None,
                    preview: None,
                    message: error.message,
                };
            }
            Ok(outcome) => outcome,
        };
        if outcome.timed_out {
            return MarkItDownSampleResult {
                file_name,
                format: sample.format.into(),
                success: false,
                latency_ms,
                output_path: None,
                preview: None,
                message: "解析超时".into(),
            };
        }
        if !outcome.status.is_some_and(|status| status.success()) {
            return MarkItDownSampleResult {
                file_name,
                format: sample.format.into(),
                success: false,
                latency_ms,
                output_path: None,
                preview: None,
                message: bounded_process_detail(&outcome).unwrap_or_else(|| "解析失败".into()),
            };
        }
        match read_file_preview(&output_path).await {
            Ok(preview) if !preview.trim().is_empty() => MarkItDownSampleResult {
                file_name,
                format: sample.format.into(),
                success: true,
                latency_ms,
                output_path: Some(output_path.to_string_lossy().into_owned()),
                preview: Some(preview),
                message: "解析成功".into(),
            },
            _ => MarkItDownSampleResult {
                file_name,
                format: sample.format.into(),
                success: false,
                latency_ms,
                output_path: None,
                preview: None,
                message: "解析命令已完成，但未生成有效 Markdown".into(),
            },
        }
    }

    async fn resolve_api_key(
        &self,
        change: ParserSecretChange,
    ) -> AppResult<Option<Zeroizing<String>>> {
        match change {
            ParserSecretChange::Unchanged => self.repository.api_key().await,
            ParserSecretChange::Replace { value } => {
                validate_api_key(&value)?;
                if value.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Zeroizing::new(value)))
                }
            }
            ParserSecretChange::Clear => Ok(None),
        }
    }
}

fn install_cancelled() -> AppErrorDto {
    AppErrorDto::new(
        "parser_engine.markitdown_install_cancelled",
        "MarkItDown 安装已取消",
    )
}

async fn run_process(
    executable: &OsStr,
    args: &[OsString],
    timeout: Duration,
    cancellation: Option<&CancellationToken>,
) -> AppResult<ProcessOutcome> {
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_process(&mut command);
    let mut child = command.spawn().map_err(|_| {
        let executable_name = Path::new(executable)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("解析引擎");
        AppErrorDto::new(
            "parser_engine.executable_not_found",
            format!("无法启动 {executable_name}；请先安装，或填写完整可执行文件路径"),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        AppErrorDto::new(
            "parser_engine.process_output_failed",
            "无法读取解析引擎输出",
        )
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        AppErrorDto::new(
            "parser_engine.process_output_failed",
            "无法读取解析引擎错误输出",
        )
    })?;
    let result = tokio::select! {
        _ = async {
            match cancellation {
                Some(token) => token.cancelled().await,
                None => std::future::pending().await,
            }
        } => {
            let _ = child.kill().await;
            return Err(install_cancelled());
        }
        result = tokio::time::timeout(timeout, async {
            tokio::join!(
                child.wait(),
                read_bounded(stdout, MAX_PROCESS_OUTPUT_BYTES),
                read_bounded(stderr, MAX_PROCESS_OUTPUT_BYTES),
            )
        }) => result,
    };
    match result {
        Ok((status, stdout, stderr)) => Ok(ProcessOutcome {
            status: status.ok(),
            timed_out: false,
            stdout,
            stderr,
        }),
        Err(_) => {
            let _ = child.kill().await;
            Ok(ProcessOutcome {
                status: None,
                timed_out: true,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }
}

fn is_automatic_markitdown(executable: &str) -> bool {
    executable.eq_ignore_ascii_case("markitdown")
        || executable.eq_ignore_ascii_case("markitdown.exe")
}

pub(crate) async fn resolve_markitdown_executable(executable: &str, app_data: &Path) -> OsString {
    if is_automatic_markitdown(executable) {
        let name = if cfg!(windows) {
            "markitdown.exe"
        } else {
            "markitdown"
        };
        let managed = app_data.join("parser-engine-tools").join("bin").join(name);
        if tokio::fs::metadata(&managed)
            .await
            .is_ok_and(|metadata| metadata.is_file())
        {
            return managed.into_os_string();
        }
    }
    resolve_process_executable(executable).await
}

pub(crate) async fn resolve_process_executable(executable: &str) -> OsString {
    #[cfg(windows)]
    if !executable.contains(['/', '\\']) {
        let executable_name = if executable.to_ascii_lowercase().ends_with(".exe") {
            executable.to_owned()
        } else {
            format!("{executable}.exe")
        };
        for candidate in windows_user_executable_candidates(&executable_name).await {
            if tokio::fs::metadata(&candidate)
                .await
                .is_ok_and(|metadata| metadata.is_file())
            {
                return candidate.into_os_string();
            }
        }
    }
    OsString::from(executable)
}

#[cfg(windows)]
async fn windows_user_executable_candidates(executable_name: &str) -> Vec<PathBuf> {
    const MAX_PYTHON_INSTALLATIONS: usize = 32;

    let mut candidates = Vec::with_capacity(8);
    if let Some(user_profile) = std::env::var_os("USERPROFILE") {
        candidates.push(
            PathBuf::from(user_profile)
                .join(".local")
                .join("bin")
                .join(executable_name),
        );
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        let python_root = PathBuf::from(app_data).join("Python");
        candidates.push(python_root.join("Scripts").join(executable_name));
        append_python_script_candidates(
            &mut candidates,
            &python_root,
            executable_name,
            MAX_PYTHON_INSTALLATIONS,
        )
        .await;
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        append_python_script_candidates(
            &mut candidates,
            &PathBuf::from(local_app_data)
                .join("Programs")
                .join("Python"),
            executable_name,
            MAX_PYTHON_INSTALLATIONS,
        )
        .await;
    }
    candidates
}

#[cfg(windows)]
async fn append_python_script_candidates(
    candidates: &mut Vec<PathBuf>,
    root: &Path,
    executable_name: &str,
    limit: usize,
) {
    let mut entries = match tokio::fs::read_dir(root).await {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut scanned = 0_usize;
    while scanned < limit {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) | Err(_) => break,
        };
        scanned += 1;
        if !entry
            .file_type()
            .await
            .is_ok_and(|file_type| file_type.is_dir())
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("python") {
            candidates.push(entry.path().join("Scripts").join(executable_name));
        }
    }
}

#[cfg(windows)]
fn configure_process(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn configure_process(_command: &mut Command) {}

async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut kept = Vec::with_capacity(limit.min(8 * 1024));
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let read = match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if kept.len() < limit {
            let remaining = limit - kept.len();
            kept.extend_from_slice(&buffer[..read.min(remaining)]);
        }
    }
    kept
}

async fn read_response_bounded(response: reqwest::Response, limit: usize) -> AppResult<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            "MinerU API 健康检查响应超过大小上限",
        ));
    }
    let mut bytes = Vec::with_capacity(limit.min(8 * 1024));
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AppErrorDto::new(
                "parser_engine.response_read_failed",
                "无法读取 MinerU API 健康检查响应",
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(AppErrorDto::new(
                "parser_engine.response_too_large",
                "MinerU API 健康检查响应超过大小上限",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read_file_preview(path: &Path) -> AppResult<String> {
    let file = tokio::fs::File::open(path).await.app_error(
        "parser_engine.sample_output_failed",
        "无法读取 MarkItDown 测试输出",
    )?;
    let bytes = read_bounded(file, MAX_PROCESS_OUTPUT_BYTES).await;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.chars().take(MAX_SAMPLE_PREVIEW_CHARS).collect())
}

async fn cleanup_old_sample_suites(root: &Path) {
    let mut entries = match tokio::fs::read_dir(root).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => return,
    };
    let mut retained = Vec::<(String, PathBuf)>::with_capacity(MAX_SAMPLE_SUITE_DIRECTORIES);
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("markitdown-") {
            continue;
        }
        let Ok(metadata) = entry.file_type().await else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        retained.push((name, entry.path()));
        retained.sort_unstable_by(|left, right| right.0.cmp(&left.0));
        if retained.len() >= MAX_SAMPLE_SUITE_DIRECTORIES
            && let Some((_, oldest)) = retained.pop()
        {
            let _ = tokio::fs::remove_dir_all(oldest).await;
        }
    }
}

fn healthy_result(
    engine: ParserEngineKind,
    started: Instant,
    code: &str,
    message: &str,
    details: Option<String>,
) -> ParserEngineTestResult {
    ParserEngineTestResult {
        engine,
        status: ParserEngineTestStatus::Healthy,
        latency_ms: elapsed_millis(started),
        tested_at: Utc::now().to_rfc3339(),
        code: code.into(),
        message: message.into(),
        details,
    }
}

fn failed_result(
    engine: ParserEngineKind,
    started: Instant,
    code: &str,
    message: &str,
    details: Option<String>,
) -> ParserEngineTestResult {
    ParserEngineTestResult {
        engine,
        status: ParserEngineTestStatus::Failed,
        latency_ms: elapsed_millis(started),
        tested_at: Utc::now().to_rfc3339(),
        code: code.into(),
        message: message.into(),
        details,
    }
}

fn bounded_process_detail(outcome: &ProcessOutcome) -> Option<String> {
    let bytes = if outcome.stderr.is_empty() {
        &outcome.stdout
    } else {
        &outcome.stderr
    };
    let detail = String::from_utf8_lossy(bytes)
        .lines()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    let detail = detail.trim();
    (!detail.is_empty()).then(|| detail.chars().take(500).collect())
}

fn health_details(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    let mut details = Vec::with_capacity(3);
    if let Some(version) = object.get("version").and_then(Value::as_str) {
        details.push(format!("版本 {version}"));
    }
    if let Some(tier) = object.get("tier").and_then(Value::as_str) {
        details.push(format!("默认质量层级 {tier}"));
    }
    if let Some(formats) = object
        .get("features")
        .and_then(|value| value.get("output_formats"))
        .and_then(Value::as_array)
    {
        details.push(format!("{} 种输出格式", formats.len()));
    }
    (!details.is_empty()).then(|| details.join("；"))
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::parser_engines::domain::{MinerUTier, ParserSecretChange};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn bounded_reader_drains_but_keeps_only_the_limit() {
        let source = tokio::io::repeat(7).take(128);
        let bytes = read_bounded(source, 32).await;
        assert_eq!(bytes, vec![7; 32]);
    }

    #[tokio::test]
    async fn missing_executable_error_is_actionable() {
        let error = match run_process(
            OsStr::new("definitely-missing-parser-engine.exe"),
            &[],
            Duration::from_secs(1),
            None,
        )
        .await
        {
            Ok(_) => panic!("missing executable must fail"),
            Err(error) => error,
        };
        assert_eq!(error.code, "parser_engine.executable_not_found");
        assert!(
            error
                .message
                .contains("definitely-missing-parser-engine.exe")
        );
        assert!(error.message.contains("完整可执行文件路径"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn install_and_check_keeps_the_configured_command_and_healthy_status() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().expect("tempdir");
        let bin = directory.path().join("parser-engine-tools/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let executable = bin.join("markitdown");
        std::fs::write(&executable, b"#!/bin/sh\ncp \"$1\" \"$3\"\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let database = Persistence::for_test(
            &directory.path().join("parser-install.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&database),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .unwrap();
        let config = MarkItDownConfig::default();
        let test = service
            .install_and_test_markitdown(
                TestMarkItDownRequest {
                    config: config.clone(),
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(test.status, ParserEngineTestStatus::Healthy);
        let settings = service.get_settings().await.unwrap().mark_it_down;
        assert_eq!(settings.config, config);
        assert_eq!(settings.test.status, ParserEngineTestStatus::Healthy);
        assert_eq!(
            resolve_markitdown_executable("/custom/markitdown", directory.path()).await,
            OsStr::new("/custom/markitdown"),
        );
        database.close().await;
    }

    #[test]
    fn health_details_exposes_only_bounded_capability_summary() {
        let value = serde_json::json!({
            "version": "4.0.0",
            "tier": "standard",
            "features": { "output_formats": ["markdown", "json"] },
            "secret": "must-not-be-rendered"
        });
        let details = health_details(&value).expect("details");
        assert!(details.contains("4.0.0"));
        assert!(details.contains("2 种输出格式"));
        assert!(!details.contains("must-not-be-rendered"));
    }

    #[tokio::test]
    async fn mineru_api_test_uses_v1_health_and_bearer_authentication() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while request.len() < 8 * 1024 {
                let read = socket.read(&mut buffer).await.expect("read request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8(request).expect("request");
            assert!(request.starts_with("GET /v1/health HTTP/1.1"));
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer test-key")
            );
            let body = r#"{"version":"4.0.0","tier":"standard","features":{"output_formats":["markdown"]}}"#;
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .expect("write response");
        });
        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-service.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .expect("service");
        let result = service
            .test_mineru(TestMinerURequest {
                config: MinerUConfig {
                    mode: MinerUInvocationMode::Api,
                    executable_path: "mineru".into(),
                    api_base_url: format!("http://{address}"),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 5,
                },
                api_key_change: ParserSecretChange::Replace {
                    value: "test-key".into(),
                },
            })
            .await
            .expect("test API");
        assert_eq!(result.status, ParserEngineTestStatus::Healthy);
        assert_eq!(result.code, "parser_engine.mineru_api_healthy");
        server.await.expect("server");
        persistence.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn markitdown_sample_suite_runs_all_formats_and_retains_five_runs() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("tempdir");
        let executable = directory.path().join("markitdown");
        std::fs::write(&executable, b"#!/bin/sh\ncp \"$1\" \"$3\"\n").expect("script");
        let mut permissions = std::fs::metadata(&executable)
            .expect("metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&executable, permissions).expect("permissions");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-samples.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .expect("service");
        let request = RunMarkItDownSamplesRequest {
            config: MarkItDownConfig {
                executable_path: executable.to_string_lossy().into_owned(),
                timeout_seconds: 5,
            },
        };
        for _ in 0..6 {
            let suite = service
                .run_markitdown_samples(request.clone())
                .await
                .expect("sample suite");
            assert_eq!(suite.succeeded, 9);
            assert_eq!(suite.failed, 0);
        }
        let mut directories = tokio::fs::read_dir(directory.path().join("parser-engine-tests"))
            .await
            .expect("sample root");
        let mut count = 0;
        while let Some(entry) = directories.next_entry().await.expect("entry") {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("markitdown-")
            {
                count += 1;
            }
        }
        assert_eq!(count, MAX_SAMPLE_SUITE_DIRECTORIES);
        persistence.close().await;
    }
}
