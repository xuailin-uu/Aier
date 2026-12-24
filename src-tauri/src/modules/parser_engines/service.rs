use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures::StreamExt;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::parser_engine_repository::ParserEngineRepository;
use crate::modules::parser_engines::domain::{
    MarkItDownConfig, MarkItDownSampleResult, MarkItDownSampleSuiteResult, MarkItDownSettings,
    MinerUConfig, MinerUInvocationMode, MinerUSampleProgressEvent, MinerUSampleStage,
    MinerUSampleTestResult, MinerUSettings, ParserEngineKind, ParserEngineSettings,
    ParserEngineTestResult, ParserEngineTestStatus, ParserSecretChange,
    RunMarkItDownSamplesRequest, SaveMarkItDownConfigRequest, SaveMinerUConfigRequest,
    TestMarkItDownRequest, TestMinerURequest, TestMinerUSampleRequest, is_explicit_mineru_v4_url,
    normalize_markitdown_config, normalize_mineru_config, validate_api_key,
    validate_mineru_transfer_url,
};
use crate::modules::parser_engines::mineru_v4::{
    WaitOutcome, await_with_cancel, build_mineru_http_client, describe_mineru_v4_error,
    extract_mineru_markdown_from_zip, format_mineru_progress, join_non_empty, mineru_code_string,
    mineru_msg_string, mineru_progress_pages, mineru_trace_id_string, remaining_duration,
    sanitize_cache_key,
};
use crate::modules::parser_engines::samples::{
    SampleFile, create_markitdown_samples, mineru_probe_pdf_bytes,
};

const MAX_PROCESS_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_HEALTH_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_MINERU_ZIP_BYTES: usize = 8 * 1024 * 1024;
const MAX_MINERU_MARKDOWN_BYTES: usize = 256 * 1024;
const MAX_SAMPLE_PREVIEW_CHARS: usize = 1_200;
const MAX_SAMPLE_SUITE_DIRECTORIES: usize = 5;
const MAX_MINERU_CACHE_DIRECTORIES: usize = 5;
const MINERU_UPLOAD_CHUNK_BYTES: usize = 4 * 1024;
const MINERU_V4_PROBE_TASK_ID: &str = "00000000-0000-0000-0000-000000000000";
const MINERU_PROBE_FILE_NAME: &str = "mineru-probe.pdf";
const MINERU_POLL_INTERVAL: Duration = Duration::from_secs(2);
const MINERU_PROGRESS_INTERVAL: Duration = Duration::from_millis(80);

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
        let client = build_mineru_http_client()?;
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
        let explicit_v4 = is_explicit_mineru_v4_url(&request.config.api_base_url);
        let config = normalize_mineru_config(request.config)?;
        let api_key = self.resolve_api_key(request.api_key_change).await?;
        let started = Instant::now();
        let result = match config.mode {
            MinerUInvocationMode::Local => self.test_mineru_local(&config, started).await,
            MinerUInvocationMode::Api => {
                self.test_mineru_api(
                    &config,
                    api_key.as_deref().map(|value| value.as_str()),
                    explicit_v4,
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

    pub async fn test_mineru_sample<F>(
        &self,
        request: TestMinerUSampleRequest,
        cancellation: &CancellationToken,
        on_progress: F,
    ) -> AppResult<MinerUSampleTestResult>
    where
        F: Fn(MinerUSampleProgressEvent) + Send + Sync,
    {
        if cancellation.is_cancelled() {
            return Err(mineru_sample_cancelled());
        }
        let config = normalize_mineru_config(request.config)?;
        let api_key = self.resolve_api_key(request.api_key_change).await?;
        let started = Instant::now();
        let _operation_permit = tokio::select! {
            _ = cancellation.cancelled() => return Err(mineru_sample_cancelled()),
            permit = self.process_slots.acquire() => permit.map_err(|_| {
                AppErrorDto::new("parser_engine.test_unavailable", "MinerU 测试暂不可用")
            })?,
        };
        let result = match config.mode {
            MinerUInvocationMode::Local => {
                self.test_mineru_local_sample(&config, started, cancellation, &on_progress)
                    .await
            }
            MinerUInvocationMode::Api => {
                self.test_mineru_api_sample(
                    &config,
                    api_key.as_deref().map(|value| value.as_str()),
                    request.prefer_cache,
                    started,
                    cancellation,
                    &on_progress,
                )
                .await
            }
        };
        if cancellation.is_cancelled() {
            return Err(mineru_sample_cancelled());
        }
        let terminal_stage = if result.status == ParserEngineTestStatus::Healthy {
            MinerUSampleStage::Done
        } else {
            MinerUSampleStage::Failed
        };
        on_progress(MinerUSampleProgressEvent {
            stage: terminal_stage,
            percent: 100,
            message: result.message.clone(),
            loaded_bytes: None,
            total_bytes: None,
            extracted_pages: None,
            total_pages: None,
            reused_cache: result.reused_cache,
        });
        let snapshot = result.test_result();
        self.repository
            .record_mineru_test_if_matching(
                &config,
                api_key.as_deref().map(|value| value.as_str()),
                &snapshot,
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
        let marker = "Aier MarkItDown probe";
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
        explicit_v4: bool,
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
        let api_key = api_key.map(str::trim).filter(|value| !value.is_empty());
        if explicit_v4 {
            let Some(api_key) = api_key else {
                return failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.api_key_missing",
                    "MinerU v4 API 需要配置 API Key",
                    Some("请填写 MinerU API 管理页创建的 Bearer Token 后重试。".into()),
                );
            };
            return match self.probe_mineru_v4(config, api_key, started).await {
                V4ProbeOutcome::Result(result) => result,
                V4ProbeOutcome::NotFoundNonMineru => failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_health_failed",
                    "未找到 MinerU v4 接口，请检查 API 地址",
                    Some(format!(
                        "GET {}/api/v4/extract/task/{MINERU_V4_PROBE_TASK_ID} 返回 HTTP 404。",
                        config.api_base_url
                    )),
                ),
            };
        }
        if let Some(api_key) = api_key {
            match self.probe_mineru_v4(config, api_key, started).await {
                V4ProbeOutcome::Result(result) => return result,
                V4ProbeOutcome::NotFoundNonMineru => {}
            }
        }
        self.probe_mineru_v1_health(config, api_key, started).await
    }

    async fn probe_mineru_v4(
        &self,
        config: &MinerUConfig,
        api_key: &str,
        started: Instant,
    ) -> V4ProbeOutcome {
        let url = format!(
            "{}/api/v4/extract/task/{MINERU_V4_PROBE_TASK_ID}",
            config.api_base_url
        );
        let request = self
            .client
            .get(url)
            .bearer_auth(api_key)
            .header(reqwest::header::ACCEPT, "*/*");
        let response = match tokio::time::timeout(
            Duration::from_secs(u64::from(config.timeout_seconds)),
            request.send(),
        )
        .await
        {
            Err(_) => {
                return V4ProbeOutcome::Result(failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_timeout",
                    "MinerU API 连接探测超时",
                    None,
                ));
            }
            Ok(Err(_)) => {
                return V4ProbeOutcome::Result(failed_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_unreachable",
                    "无法连接 MinerU API，请检查地址和网络状态",
                    None,
                ));
            }
            Ok(Ok(response)) => response,
        };
        let status = response.status();
        let body = read_response_bounded_with_label(
            response,
            MAX_HEALTH_RESPONSE_BYTES,
            "MinerU API 探测响应",
        )
        .await;
        let parsed = body
            .as_ref()
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .filter(Value::is_object);
        let code = parsed.as_ref().and_then(mineru_code_string);
        let msg = parsed.as_ref().and_then(mineru_msg_string);
        let trace_id = parsed.as_ref().and_then(mineru_trace_id_string);

        if status == StatusCode::NOT_FOUND && code.is_none() {
            return V4ProbeOutcome::NotFoundNonMineru;
        }
        if let Some(code) = code.as_deref() {
            return V4ProbeOutcome::Result(match code {
                "0" => healthy_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_healthy",
                    "MinerU v4 API 连接成功",
                    join_non_empty(vec![
                        Some("已通过 v4 接口探测；可运行「简单文件测试」验证上传与解析结果。".into()),
                        trace_id.map(|id| format!("trace_id: {id}")),
                    ]),
                ),
                "-60012" => healthy_result(
                    ParserEngineKind::MinerU,
                    started,
                    "parser_engine.mineru_api_healthy",
                    "MinerU v4 API 连接与鉴权正常",
                    join_non_empty(vec![
                        Some("已通过 v4 鉴权探测（任务不存在，未消耗解析额度）；可运行「简单文件测试」验证上传与解析。".into()),
                        trace_id.map(|id| format!("trace_id: {id}")),
                    ]),
                ),
                other => {
                    let (error_code, error_message) = describe_mineru_v4_error(other, msg.as_deref());
                    failed_result(
                        ParserEngineKind::MinerU,
                        started,
                        error_code,
                        &error_message,
                        join_non_empty(vec![
                            msg.filter(|text| !text.is_empty()),
                            trace_id.map(|id| format!("trace_id: {id}")),
                        ]),
                    )
                }
            });
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return V4ProbeOutcome::Result(failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_api_authentication_failed",
                "MinerU API 拒绝了当前 API Key",
                Some(format!("HTTP {}", status.as_u16())),
            ));
        }
        if !status.is_success() {
            return V4ProbeOutcome::Result(failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_api_health_failed",
                "MinerU v4 API 探测返回异常状态",
                Some(format!("HTTP {}", status.as_u16())),
            ));
        }
        match body {
            Err(error) => V4ProbeOutcome::Result(failed_result(
                ParserEngineKind::MinerU,
                started,
                &error.code,
                &error.message,
                None,
            )),
            Ok(_) => V4ProbeOutcome::Result(failed_result(
                ParserEngineKind::MinerU,
                started,
                "parser_engine.mineru_api_invalid_response",
                "MinerU v4 API 响应缺少 code 字段",
                None,
            )),
        }
    }

    async fn probe_mineru_v1_health(
        &self,
        config: &MinerUConfig,
        api_key: Option<&str>,
        started: Instant,
    ) -> ParserEngineTestResult {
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
        let body = match read_response_bounded_with_label(
            response,
            MAX_HEALTH_RESPONSE_BYTES,
            "MinerU API 健康检查响应",
        )
        .await
        {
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

    async fn test_mineru_local_sample<F>(
        &self,
        config: &MinerUConfig,
        started: Instant,
        cancellation: &CancellationToken,
        on_progress: &F,
    ) -> MinerUSampleTestResult
    where
        F: Fn(MinerUSampleProgressEvent) + Send + Sync,
    {
        emit_progress(on_progress, MinerUSampleStage::Preparing, 10, "准备本地测试 PDF 文件", None, None, None, None, false);
        let cache_root = self.mineru_cache_root();
        let (input_path, _input_bytes, _input_hash, reused_input) =
            match load_or_create_mineru_probe_pdf(&cache_root).await {
                Ok(data) => data,
                Err(_) => {
                    return mineru_sample_failed(
                        started, None, None, None, None, None, None, false,
                        "parser_engine.probe_write_failed",
                        "无法准备 MinerU 测试 PDF 文件",
                        None,
                    );
                }
            };
        let saved_input_path = Some(input_path.to_string_lossy().into_owned());
        let output_directory = cache_root.join(format!("local-{}", uuid::Uuid::new_v4().simple()));
        if tokio::fs::create_dir_all(&output_directory).await.is_err() {
            return mineru_sample_failed(
                started, None, None, None, None, saved_input_path, None, reused_input,
                "parser_engine.probe_write_failed",
                "无法创建 MinerU 本地测试输出目录",
                None,
            );
        }
        emit_progress(on_progress, MinerUSampleStage::Parsing, 45, "正在执行本地 MinerU 解析", None, None, None, None, reused_input);
        let executable = resolve_process_executable(&config.executable_path).await;
        let args = vec![
            OsString::from("-p"),
            input_path.as_os_str().to_owned(),
            OsString::from("-o"),
            output_directory.as_os_str().to_owned(),
            OsString::from("-m"),
            OsString::from("auto"),
        ];
        let outcome = run_process(
            &executable,
            &args,
            Duration::from_secs(u64::from(config.timeout_seconds)),
            Some(cancellation),
        )
        .await;
        let result = match outcome {
            Err(error) => mineru_sample_failed(
                started, None, None, None, None, saved_input_path, None, reused_input,
                &error.code, &error.message, None,
            ),
            Ok(outcome) if outcome.timed_out => mineru_sample_failed(
                started, None, None, Some("timeout".into()), None, saved_input_path, None, reused_input,
                "parser_engine.mineru_sample_timeout",
                "MinerU 本地简单文件测试超时",
                Some("可增大超时时间后重试。".into()),
            ),
            Ok(outcome) if !outcome.status.is_some_and(|status| status.success()) => {
                mineru_sample_failed(
                    started, None, None, Some("failed".into()), None, saved_input_path, None, reused_input,
                    "parser_engine.mineru_local_failed",
                    "MinerU 本地解析测试失败",
                    bounded_process_detail(&outcome),
                )
            }
            Ok(_) => {
                emit_progress(on_progress, MinerUSampleStage::Extracting, 92, "正在读取解析结果", None, None, None, None, reused_input);
                let output_md = output_directory
                    .join("mineru-probe")
                    .join("auto")
                    .join("mineru-probe.md");
                match read_file_preview(&output_md).await {
                    Ok(preview) if !preview.trim().is_empty() => MinerUSampleTestResult {
                        status: ParserEngineTestStatus::Healthy,
                        file_name: MINERU_PROBE_FILE_NAME.into(),
                        model_version: None,
                        batch_id: None,
                        task_state: Some("done".into()),
                        trace_id: None,
                        latency_ms: elapsed_millis(started),
                        tested_at: Utc::now().to_rfc3339(),
                        code: "parser_engine.mineru_sample_healthy".into(),
                        message: "MinerU 本地简单文件解析成功".into(),
                        details: Some("已完成 1 页 PDF 解析并提取 Markdown 预览。".into()),
                        preview: Some(preview),
                        saved_input_path,
                        saved_output_path: Some(output_md.to_string_lossy().into_owned()),
                        reused_cache: reused_input,
                    },
                    _ => mineru_sample_failed(
                        started, None, None, Some("done".into()), None, saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_empty",
                        "MinerU 本地命令已完成，但未生成有效 Markdown",
                        None,
                    ),
                }
            }
        };
        if result.status != ParserEngineTestStatus::Healthy {
            let _ = tokio::fs::remove_dir_all(&output_directory).await;
        }
        cleanup_old_mineru_caches(&cache_root).await;
        result
    }

    async fn test_mineru_api_sample<F>(
        &self,
        config: &MinerUConfig,
        api_key: Option<&str>,
        prefer_cache: bool,
        started: Instant,
        cancellation: &CancellationToken,
        on_progress: &F,
    ) -> MinerUSampleTestResult
    where
        F: Fn(MinerUSampleProgressEvent) + Send + Sync,
    {
        let model_version = config.tier.v4_model_version().to_owned();
        let cache_root = self.mineru_cache_root();

        emit_progress(on_progress, MinerUSampleStage::Preparing, 5, "准备测试 PDF 文件", None, None, None, None, false);
        let (input_path, input_bytes, input_sha256, reused_input) =
            match load_or_create_mineru_probe_pdf(&cache_root).await {
                Ok(data) => data,
                Err(_) => {
                    return mineru_sample_failed(
                        started, Some(model_version), None, None, None, None, None, false,
                        "parser_engine.probe_write_failed",
                        "无法保存或读取 MinerU 测试 PDF 文件",
                        None,
                    );
                }
            };
        let saved_input_path = Some(input_path.to_string_lossy().into_owned());
        let input_total_bytes = input_bytes.len() as u64;

        // Reuse previously saved result ZIP/Markdown when requested and matching current config + sample.
        if prefer_cache {
            if let Some(cached) =
                read_latest_mineru_cache(&cache_root, &config.api_base_url, &model_version, &input_sha256).await
            {
                emit_progress(on_progress, MinerUSampleStage::Downloading, 85, "已复用本地保存的测试结果", None, None, None, None, true);
                emit_progress(on_progress, MinerUSampleStage::Extracting, 95, "正在读取缓存 Markdown 预览", None, None, None, None, true);
                let details = join_non_empty(vec![
                    Some(format!("model_version: {model_version}")),
                    Some(format!("batch_id: {}", cached.meta.batch_id)),
                    cached.meta.trace_id.clone().map(|id| format!("trace_id: {id}")),
                    Some("已复用本地缓存结果（未重复上传与下载）".into()),
                ]);
                return MinerUSampleTestResult {
                    status: ParserEngineTestStatus::Healthy,
                    file_name: MINERU_PROBE_FILE_NAME.into(),
                    model_version: Some(model_version),
                    batch_id: Some(cached.meta.batch_id),
                    task_state: Some("done".into()),
                    trace_id: cached.meta.trace_id,
                    latency_ms: elapsed_millis(started),
                    tested_at: Utc::now().to_rfc3339(),
                    code: "parser_engine.mineru_sample_healthy".into(),
                    message: "已复用本地保存的 MinerU 测试文件".into(),
                    details,
                    preview: Some(cached.preview),
                    saved_input_path,
                    saved_output_path: Some(cached.meta.zip_path),
                    reused_cache: true,
                };
            }
        }

        let Some(api_key) = api_key.map(str::trim).filter(|value| !value.is_empty()) else {
            return mineru_sample_failed(
                started, None, None, None, None, saved_input_path, None, reused_input,
                "parser_engine.api_key_missing",
                "MinerU v4 API 简单文件测试需要 API Key",
                Some("请先填写或保存 MinerU API Key 后再执行测试。".into()),
            );
        };

        let data_id = format!("probe-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let deadline = started + Duration::from_secs(u64::from(config.timeout_seconds));

        // Step 1: Request pre-signed upload URL via POST /api/v4/file-urls/batch.
        emit_progress(on_progress, MinerUSampleStage::RequestingUpload, 15, "正在申请上传地址", None, None, None, None, reused_input);
        let batch_url = format!("{}/api/v4/file-urls/batch", config.api_base_url);
        let payload = serde_json::json!({
            "files": [{ "name": MINERU_PROBE_FILE_NAME, "data_id": data_id }],
            "model_version": model_version,
        });
        let Some(remaining) = remaining_duration(deadline) else {
            return mineru_sample_failed(
                started, Some(model_version), None, None, None, saved_input_path, None, reused_input,
                "parser_engine.mineru_sample_timeout", "MinerU 简单文件测试超时", None,
            );
        };
        let batch_req = self
            .client
            .post(batch_url)
            .bearer_auth(api_key)
            .header(reqwest::header::ACCEPT, "*/*")
            .json(&payload);
        let batch_resp = match await_with_cancel(remaining, cancellation, batch_req.send()).await {
            WaitOutcome::Cancelled => {
                return mineru_sample_failed(
                    started, Some(model_version), None, None, None, saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_cancelled", "MinerU 简单文件测试已取消", None,
                );
            }
            WaitOutcome::TimedOut => {
                return mineru_sample_failed(
                    started, Some(model_version), None, None, None, saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_timeout", "申请 MinerU 上传地址超时", None,
                );
            }
            WaitOutcome::Ready(Err(_)) => {
                return mineru_sample_failed(
                    started, Some(model_version), None, None, None, saved_input_path, None, reused_input,
                    "parser_engine.mineru_api_unreachable", "无法连接 MinerU API 申请上传地址", None,
                );
            }
            WaitOutcome::Ready(Ok(response)) => response,
        };
        let batch_status = batch_resp.status();
        let batch_body = match read_response_bounded_with_label(
            batch_resp, MAX_HEALTH_RESPONSE_BYTES, "MinerU 上传地址响应",
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(error) => {
                return mineru_sample_failed(
                    started, Some(model_version), None, None, None, saved_input_path, None, reused_input,
                    &error.code, &error.message, None,
                );
            }
        };
        let batch_json: Option<Value> = serde_json::from_slice(&batch_body).ok().filter(Value::is_object);
        let batch_trace_id = batch_json.as_ref().and_then(mineru_trace_id_string);
        if let Some(code) = batch_json.as_ref().and_then(mineru_code_string) {
            if code != "0" {
                let msg = batch_json.as_ref().and_then(mineru_msg_string);
                let (error_code, error_message) = describe_mineru_v4_error(&code, msg.as_deref());
                return mineru_sample_failed(
                    started, Some(model_version), None, None, batch_trace_id, saved_input_path, None, reused_input,
                    error_code, &error_message, msg.filter(|text| !text.is_empty()),
                );
            }
        } else if matches!(batch_status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return mineru_sample_failed(
                started, Some(model_version), None, None, batch_trace_id, saved_input_path, None, reused_input,
                "parser_engine.mineru_api_authentication_failed", "MinerU API 拒绝了当前 API Key",
                Some(format!("HTTP {}", batch_status.as_u16())),
            );
        } else if !batch_status.is_success() {
            return mineru_sample_failed(
                started, Some(model_version), None, None, batch_trace_id, saved_input_path, None, reused_input,
                "parser_engine.mineru_sample_batch_failed", "申请 MinerU 文件上传地址失败",
                Some(format!("HTTP {}", batch_status.as_u16())),
            );
        } else {
            return mineru_sample_failed(
                started, Some(model_version), None, None, batch_trace_id, saved_input_path, None, reused_input,
                "parser_engine.mineru_api_invalid_response", "MinerU 上传地址响应格式无效", None,
            );
        }
        let batch_json = batch_json.unwrap_or(Value::Null);
        let batch_id = batch_json
            .pointer("/data/batch_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let upload_url_raw = batch_json
            .pointer("/data/file_urls/0")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let (Some(batch_id), Some(upload_url_raw)) = (batch_id, upload_url_raw) else {
            return mineru_sample_failed(
                started, Some(model_version), None, None, batch_trace_id, saved_input_path, None, reused_input,
                "parser_engine.mineru_api_invalid_response", "MinerU 响应缺少 batch_id 或 file_urls", None,
            );
        };
        let upload_url = match validate_mineru_transfer_url(upload_url_raw) {
            Ok(url) => url,
            Err(error) => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), None, batch_trace_id, saved_input_path, None, reused_input,
                    &error.code, &error.message, None,
                );
            }
        };

        // Step 2: Upload raw PDF bytes with streaming progress.
        // MinerU v4 docs require omitting Content-Type (and we must never send Authorization to OSS).
        let Some(remaining) = remaining_duration(deadline) else {
            return mineru_sample_failed(
                started, Some(model_version), Some(batch_id), Some("waiting-file".into()), batch_trace_id,
                saved_input_path, None, reused_input,
                "parser_engine.mineru_sample_timeout", "上传测试文件前已超时", None,
            );
        };
        emit_progress(on_progress, MinerUSampleStage::Uploading, 20, "正在上传测试文件", Some(0), Some(input_total_bytes), None, None, reused_input);
        let mut chunks: Vec<Vec<u8>> = input_bytes
            .chunks(MINERU_UPLOAD_CHUNK_BYTES)
            .map(|slice| slice.to_vec())
            .collect();
        if chunks.is_empty() {
            chunks.push(Vec::new());
        }
        let (progress_tx, mut progress_rx) =
            tokio::sync::mpsc::channel::<MinerUSampleProgressEvent>(32);
        let mut uploaded: u64 = 0;
        let upload_stream = futures::stream::iter(chunks).map(move |chunk| {
            uploaded = uploaded.saturating_add(chunk.len() as u64);
            let percent = 20_u8.saturating_add(
                ((uploaded.saturating_mul(25)) / input_total_bytes.max(1)).min(25) as u8,
            );
            let _ = progress_tx.try_send(MinerUSampleProgressEvent {
                stage: MinerUSampleStage::Uploading,
                percent,
                message: "正在上传测试文件".into(),
                loaded_bytes: Some(uploaded),
                total_bytes: Some(input_total_bytes),
                extracted_pages: None,
                total_pages: None,
                reused_cache: reused_input,
            });
            Ok::<bytes::Bytes, std::io::Error>(bytes::Bytes::from(chunk))
        });
        let upload_req = self
            .client
            .put(upload_url)
            .header(reqwest::header::CONTENT_LENGTH, input_total_bytes)
            .body(reqwest::Body::wrap_stream(upload_stream));
        let upload_fut = await_with_cancel(remaining, cancellation, upload_req.send());
        tokio::pin!(upload_fut);
        let upload_resp = loop {
            tokio::select! {
                event = progress_rx.recv() => {
                    if let Some(event) = event {
                        on_progress(event);
                    }
                }
                outcome = &mut upload_fut => {
                    while let Ok(event) = progress_rx.try_recv() {
                        on_progress(event);
                    }
                    break outcome;
                }
            }
        };
        let upload_resp = match upload_resp {
            WaitOutcome::Cancelled => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), None, batch_trace_id,
                    saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_cancelled", "MinerU 简单文件测试已取消", None,
                );
            }
            WaitOutcome::TimedOut => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), Some("waiting-file".into()), batch_trace_id,
                    saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_timeout", "上传测试文件到 MinerU 对象存储超时", None,
                );
            }
            WaitOutcome::Ready(Err(_)) => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), Some("waiting-file".into()), batch_trace_id,
                    saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_upload_failed", "上传测试文件到 MinerU 对象存储失败", None,
                );
            }
            WaitOutcome::Ready(Ok(response)) => response,
        };
        if !upload_resp.status().is_success() {
            return mineru_sample_failed(
                started, Some(model_version), Some(batch_id), Some("waiting-file".into()), batch_trace_id,
                saved_input_path, None, reused_input,
                "parser_engine.mineru_sample_upload_failed", "MinerU 对象存储拒绝了测试文件上传",
                Some(format!("HTTP {}", upload_resp.status().as_u16())),
            );
        }
        emit_progress(on_progress, MinerUSampleStage::Uploading, 45, "测试文件上传完成", Some(input_total_bytes), Some(input_total_bytes), None, None, reused_input);

        // Step 3: Poll GET /api/v4/extract-results/batch/{batch_id}.
        let poll_url = format!("{}/api/v4/extract-results/batch/{batch_id}", config.api_base_url);
        let mut last_state: Option<String> = Some("waiting-file".into());
        let mut last_progress: Option<String> = None;
        let mut last_trace_id = batch_trace_id;
        let mut poll_count: u8 = 0;
        let full_zip_url = loop {
            let Some(remaining) = remaining_duration(deadline) else {
                let details = join_non_empty(vec![
                    Some(format!("batch_id: {batch_id}")),
                    last_state.clone().map(|state| format!("最后状态: {state}")),
                    last_progress.clone(),
                    Some("任务已在云端提交，可增大超时时间后重试。".into()),
                ]);
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                    saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_timeout", "等待 MinerU 解析结果超时", details,
                );
            };
            poll_count = poll_count.saturating_add(1);
            let poll_req = self
                .client
                .get(&poll_url)
                .bearer_auth(api_key)
                .header(reqwest::header::ACCEPT, "*/*");
            let poll_resp = match await_with_cancel(remaining, cancellation, poll_req.send()).await {
                WaitOutcome::Cancelled => {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_cancelled", "MinerU 简单文件测试已取消", None,
                    );
                }
                WaitOutcome::TimedOut => {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_timeout", "轮询 MinerU 解析结果超时",
                        Some("任务已在云端提交，可增大超时时间后重试。".into()),
                    );
                }
                WaitOutcome::Ready(Err(_)) => {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_api_unreachable", "轮询 MinerU 解析结果时网络中断", None,
                    );
                }
                WaitOutcome::Ready(Ok(response)) => response,
            };
            let poll_status = poll_resp.status();
            let poll_body = match read_response_bounded_with_label(
                poll_resp, MAX_HEALTH_RESPONSE_BYTES, "MinerU 任务结果响应",
            )
            .await
            {
                Ok(bytes) => bytes,
                Err(error) => {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        &error.code, &error.message, None,
                    );
                }
            };
            let poll_json: Option<Value> = serde_json::from_slice(&poll_body).ok().filter(Value::is_object);
            if let Some(trace) = poll_json.as_ref().and_then(mineru_trace_id_string) {
                last_trace_id = Some(trace);
            }
            if let Some(code) = poll_json.as_ref().and_then(mineru_code_string) {
                if code != "0" {
                    let msg = poll_json.as_ref().and_then(mineru_msg_string);
                    let (error_code, error_message) = describe_mineru_v4_error(&code, msg.as_deref());
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        error_code, &error_message, msg.filter(|text| !text.is_empty()),
                    );
                }
            } else if !poll_status.is_success() {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                    saved_input_path, None, reused_input,
                    "parser_engine.mineru_sample_poll_failed", "查询 MinerU 解析结果失败",
                    Some(format!("HTTP {}", poll_status.as_u16())),
                );
            }
            let item = poll_json
                .as_ref()
                .and_then(|json| json.pointer("/data/extract_result"))
                .and_then(Value::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .find(|item| item.get("data_id").and_then(Value::as_str) == Some(data_id.as_str()))
                        .or_else(|| items.first())
                });
            if let Some(item) = item {
                if let Some(state) = item.get("state").and_then(Value::as_str) {
                    last_state = Some(state.to_owned());
                    let (extracted_pages, total_pages) = mineru_progress_pages(item.get("extract_progress"));
                    last_progress = format_mineru_progress(item.get("extract_progress"));
                    let parse_percent = match (extracted_pages, total_pages) {
                        (Some(done), Some(total)) if total > 0 => {
                            45_u8.saturating_add(((done.saturating_mul(35)) / total).min(35) as u8)
                        }
                        _ => 45_u8.saturating_add(poll_count.saturating_mul(4).min(30)),
                    };
                    let parse_msg = match (state, extracted_pages, total_pages) {
                        ("waiting-file", _, _) => "等待云端接收上传文件".to_owned(),
                        ("pending", _, _) => "云端任务排队中".to_owned(),
                        ("converting", _, _) => "云端转换结果格式中".to_owned(),
                        (_, Some(done), Some(total)) => format!("云端解析中（{done}/{total} 页）"),
                        _ => "云端解析中".to_owned(),
                    };
                    if state == "done" {
                        emit_progress(on_progress, MinerUSampleStage::Parsing, 80, "云端解析完成", None, None, extracted_pages, total_pages, reused_input);
                        let Some(zip_url) = item
                            .get("full_zip_url")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                        else {
                            return mineru_sample_failed(
                                started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                                saved_input_path, None, reused_input,
                                "parser_engine.mineru_api_invalid_response", "MinerU 解析已完成，但未返回 full_zip_url", None,
                            );
                        };
                        match validate_mineru_transfer_url(zip_url) {
                            Ok(url) => break url,
                            Err(error) => {
                                return mineru_sample_failed(
                                    started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                                    saved_input_path, None, reused_input,
                                    &error.code, &error.message, None,
                                );
                            }
                        }
                    }
                    if state == "failed" {
                        let err_msg = item
                            .get("err_msg")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(|value| value.chars().take(500).collect::<String>());
                        return mineru_sample_failed(
                            started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                            saved_input_path, None, reused_input,
                            "parser_engine.mineru_sample_parse_failed", "MinerU 云端解析任务失败", err_msg,
                        );
                    }
                    emit_progress(on_progress, MinerUSampleStage::Parsing, parse_percent, &parse_msg, None, None, extracted_pages, total_pages, reused_input);
                }
            }
            let Some(sleep_for) = remaining_duration(deadline) else {
                continue;
            };
            tokio::select! {
                _ = cancellation.cancelled() => {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), last_state, last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_cancelled", "MinerU 简单文件测试已取消", None,
                    );
                }
                _ = tokio::time::sleep(sleep_for.min(MINERU_POLL_INTERVAL)) => {}
            }
        };

        // Step 4: Download result ZIP (or reuse cached batch ZIP) and persist locally.
        let batch_dir = cache_root.join(format!("mineru-{}", sanitize_cache_key(&batch_id)));
        let zip_path = batch_dir.join("result.zip");
        let md_path = batch_dir.join("full.md");
        let mut reused_zip = false;
        let zip_bytes = if tokio::fs::metadata(&zip_path).await.is_ok_and(|meta| meta.is_file()) {
            match tokio::fs::read(&zip_path).await {
                Ok(bytes) if !bytes.is_empty() => {
                    reused_zip = true;
                    let len = bytes.len() as u64;
                    emit_progress(on_progress, MinerUSampleStage::Downloading, 95, "已复用本地保存的结果压缩包", Some(len), Some(len), None, None, true);
                    Some(bytes)
                }
                _ => None,
            }
        } else {
            None
        };
        let zip_bytes = match zip_bytes {
            Some(bytes) => bytes,
            None => {
                let Some(remaining) = remaining_duration(deadline) else {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id.clone()), Some("done".into()), last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_timeout",
                        "解析已完成，但下载结果压缩包前已超时",
                        Some(format!("batch_id: {batch_id}")),
                    );
                };
                emit_progress(on_progress, MinerUSampleStage::Downloading, 80, "正在下载解析结果", Some(0), None, None, None, false);
                let zip_resp = match await_with_cancel(remaining, cancellation, self.client.get(full_zip_url).send()).await {
                    WaitOutcome::Cancelled => {
                        return mineru_sample_failed(
                            started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                            saved_input_path, None, reused_input,
                            "parser_engine.mineru_sample_cancelled", "MinerU 简单文件测试已取消", None,
                        );
                    }
                    WaitOutcome::TimedOut => {
                        return mineru_sample_failed(
                            started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                            saved_input_path, None, reused_input,
                            "parser_engine.mineru_sample_timeout", "下载 MinerU 解析结果压缩包超时", None,
                        );
                    }
                    WaitOutcome::Ready(Err(_)) => {
                        return mineru_sample_failed(
                            started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                            saved_input_path, None, reused_input,
                            "parser_engine.mineru_sample_download_failed", "下载 MinerU 解析结果压缩包失败", None,
                        );
                    }
                    WaitOutcome::Ready(Ok(response)) => response,
                };
                if !zip_resp.status().is_success() {
                    return mineru_sample_failed(
                        started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                        saved_input_path, None, reused_input,
                        "parser_engine.mineru_sample_download_failed", "MinerU 结果压缩包下载返回异常状态",
                        Some(format!("HTTP {}", zip_resp.status().as_u16())),
                    );
                }
                match read_response_bounded_with_progress(
                    zip_resp,
                    MAX_MINERU_ZIP_BYTES,
                    "MinerU 解析结果压缩包",
                    on_progress,
                )
                .await
                {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        return mineru_sample_failed(
                            started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                            saved_input_path, None, reused_input,
                            &error.code, &error.message, None,
                        );
                    }
                }
            }
        };

        emit_progress(on_progress, MinerUSampleStage::Extracting, 96, "正在解压并保存结果", None, None, None, None, reused_zip);
        let blocking_permit = match self.blocking_slots.clone().acquire_owned().await {
            Ok(permit) => permit,
            Err(_) => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                    saved_input_path, None, reused_zip,
                    "parser_engine.test_unavailable", "MinerU 结果解压暂不可用", None,
                );
            }
        };
        let zip_for_extract = zip_bytes.clone();
        let extracted = tokio::task::spawn_blocking(move || {
            let _permit = blocking_permit;
            extract_mineru_markdown_from_zip(zip_for_extract, MAX_MINERU_MARKDOWN_BYTES, Some(MAX_SAMPLE_PREVIEW_CHARS))
        })
        .await;
        let preview = match extracted {
            Ok(Ok(text)) => text,
            Ok(Err(error)) => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                    saved_input_path, None, reused_zip,
                    &error.code, &error.message, None,
                );
            }
            Err(_) => {
                return mineru_sample_failed(
                    started, Some(model_version), Some(batch_id), Some("done".into()), last_trace_id,
                    saved_input_path, None, reused_zip,
                    "parser_engine.mineru_sample_extract_failed", "无法解压 MinerU 解析结果压缩包", None,
                );
            }
        };

        let mut saved_output_path = None;
        if tokio::fs::create_dir_all(&batch_dir).await.is_ok()
            && tokio::fs::write(&zip_path, &zip_bytes).await.is_ok()
            && tokio::fs::write(&md_path, preview.as_bytes()).await.is_ok()
        {
            let zip_path_str = zip_path.to_string_lossy().into_owned();
            let md_path_str = md_path.to_string_lossy().into_owned();
            let meta = CachedMinerUSampleMeta {
                api_base_url: config.api_base_url.clone(),
                model_version: model_version.clone(),
                input_sha256,
                batch_id: batch_id.clone(),
                trace_id: last_trace_id.clone(),
                zip_path: zip_path_str.clone(),
                markdown_path: md_path_str,
                tested_at: Utc::now().to_rfc3339(),
            };
            if let Ok(json) = serde_json::to_vec_pretty(&meta) {
                let _ = tokio::fs::write(cache_root.join("latest.json"), json).await;
            }
            saved_output_path = Some(zip_path_str);
            cleanup_old_mineru_caches(&cache_root).await;
        }

        let details = join_non_empty(vec![
            Some(format!("model_version: {model_version}")),
            Some(format!("batch_id: {batch_id}")),
            last_trace_id.clone().map(|id| format!("trace_id: {id}")),
            saved_output_path.as_ref().map(|_| "已保存到本地缓存".into()),
        ]);
        MinerUSampleTestResult {
            status: ParserEngineTestStatus::Healthy,
            file_name: MINERU_PROBE_FILE_NAME.into(),
            model_version: Some(model_version),
            batch_id: Some(batch_id),
            task_state: Some("done".into()),
            trace_id: last_trace_id,
            latency_ms: elapsed_millis(started),
            tested_at: Utc::now().to_rfc3339(),
            code: "parser_engine.mineru_sample_healthy".into(),
            message: "MinerU 简单文件上传与解析成功".into(),
            details,
            preview: Some(preview),
            saved_input_path,
            saved_output_path,
            reused_cache: reused_zip,
        }
    }

    fn mineru_cache_root(&self) -> PathBuf {
        self.app_data.join("parser-engine-tests").join("mineru-cache")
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

enum V4ProbeOutcome {
    Result(ParserEngineTestResult),
    NotFoundNonMineru,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedMinerUSampleMeta {
    api_base_url: String,
    model_version: String,
    input_sha256: String,
    batch_id: String,
    trace_id: Option<String>,
    zip_path: String,
    markdown_path: String,
    tested_at: String,
}

struct CachedMinerUSample {
    meta: CachedMinerUSampleMeta,
    preview: String,
}

fn mineru_sample_cancelled() -> AppErrorDto {
    AppErrorDto::new(
        "parser_engine.mineru_sample_cancelled",
        "MinerU 简单文件测试已取消",
    )
}

#[allow(clippy::too_many_arguments)]
fn emit_progress<F>(
    callback: &F,
    stage: MinerUSampleStage,
    percent: u8,
    message: &str,
    loaded_bytes: Option<u64>,
    total_bytes: Option<u64>,
    extracted_pages: Option<u64>,
    total_pages: Option<u64>,
    reused_cache: bool,
) where
    F: Fn(MinerUSampleProgressEvent) + Send + Sync,
{
    callback(MinerUSampleProgressEvent {
        stage,
        percent: percent.min(100),
        message: message.to_owned(),
        loaded_bytes,
        total_bytes,
        extracted_pages,
        total_pages,
        reused_cache,
    });
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

async fn load_or_create_mineru_probe_pdf(
    cache_root: &Path,
) -> AppResult<(PathBuf, Vec<u8>, String, bool)> {
    tokio::fs::create_dir_all(cache_root).await.app_error(
        "parser_engine.probe_write_failed",
        "无法创建 MinerU 测试缓存目录",
    )?;
    let path = cache_root.join(MINERU_PROBE_FILE_NAME);
    if tokio::fs::metadata(&path)
        .await
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            if !bytes.is_empty() {
                let hash = hex_sha256(&bytes);
                return Ok((path, bytes, hash, true));
            }
        }
    }
    let bytes = mineru_probe_pdf_bytes();
    let hash = hex_sha256(&bytes);
    tokio::fs::write(&path, &bytes).await.app_error(
        "parser_engine.probe_write_failed",
        "无法写入 MinerU 测试 PDF 文件",
    )?;
    Ok((path, bytes, hash, false))
}

async fn read_latest_mineru_cache(
    cache_root: &Path,
    api_base_url: &str,
    model_version: &str,
    input_sha256: &str,
) -> Option<CachedMinerUSample> {
    let meta_bytes = tokio::fs::read(cache_root.join("latest.json")).await.ok()?;
    let meta: CachedMinerUSampleMeta = serde_json::from_slice(&meta_bytes).ok()?;
    if meta.api_base_url != api_base_url
        || meta.model_version != model_version
        || meta.input_sha256 != input_sha256
    {
        return None;
    }
    let zip_path = Path::new(&meta.zip_path);
    let md_path = Path::new(&meta.markdown_path);
    if !zip_path.starts_with(cache_root) || !md_path.starts_with(cache_root) {
        return None;
    }
    if !tokio::fs::metadata(zip_path)
        .await
        .is_ok_and(|info| info.is_file() && info.len() > 0)
    {
        return None;
    }
    let preview = tokio::fs::read_to_string(md_path).await.ok()?;
    if preview.trim().is_empty() {
        return None;
    }
    Some(CachedMinerUSample {
        meta,
        preview: preview.chars().take(MAX_SAMPLE_PREVIEW_CHARS).collect(),
    })
}

async fn cleanup_old_mineru_caches(cache_root: &Path) {
    let mut entries = match tokio::fs::read_dir(cache_root).await {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut dirs = Vec::<(std::time::SystemTime, PathBuf)>::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("mineru-") && !name.starts_with("local-") {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        dirs.push((modified, entry.path()));
    }
    dirs.sort_unstable_by(|left, right| right.0.cmp(&left.0));
    for (_, old_dir) in dirs.into_iter().skip(MAX_MINERU_CACHE_DIRECTORIES) {
        let _ = tokio::fs::remove_dir_all(old_dir).await;
    }
}

#[allow(clippy::too_many_arguments)]
fn mineru_sample_failed(
    started: Instant,
    model_version: Option<String>,
    batch_id: Option<String>,
    task_state: Option<String>,
    trace_id: Option<String>,
    saved_input_path: Option<String>,
    saved_output_path: Option<String>,
    reused_cache: bool,
    code: &str,
    message: &str,
    details: Option<String>,
) -> MinerUSampleTestResult {
    MinerUSampleTestResult {
        status: ParserEngineTestStatus::Failed,
        file_name: MINERU_PROBE_FILE_NAME.into(),
        model_version,
        batch_id,
        task_state,
        trace_id,
        latency_ms: elapsed_millis(started),
        tested_at: Utc::now().to_rfc3339(),
        code: code.into(),
        message: message.into(),
        details,
        preview: None,
        saved_input_path,
        saved_output_path,
        reused_cache,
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

async fn read_response_bounded_with_progress<F>(
    response: reqwest::Response,
    limit: usize,
    label: &str,
    on_progress: &F,
) -> AppResult<Vec<u8>>
where
    F: Fn(MinerUSampleProgressEvent) + Send + Sync,
{
    let total = response.content_length();
    if total.is_some_and(|length| length > limit as u64) {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            format!("{label}超过大小上限"),
        ));
    }
    let mut bytes = Vec::with_capacity(limit.min(8 * 1024));
    let mut stream = response.bytes_stream();
    let mut last_emit = Instant::now();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AppErrorDto::new(
                "parser_engine.response_read_failed",
                format!("无法读取{label}"),
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(AppErrorDto::new(
                "parser_engine.response_too_large",
                format!("{label}超过大小上限"),
            ));
        }
        bytes.extend_from_slice(&chunk);
        if last_emit.elapsed() >= MINERU_PROGRESS_INTERVAL {
            let loaded = bytes.len() as u64;
            let percent = match total {
                Some(total) if total > 0 => {
                    80_u8.saturating_add(((loaded.saturating_mul(15)) / total).min(15) as u8)
                }
                _ => 88,
            };
            emit_progress(on_progress, MinerUSampleStage::Downloading, percent, "正在下载解析结果", Some(loaded), total, None, None, false);
            last_emit = Instant::now();
        }
    }
    let loaded = bytes.len() as u64;
    emit_progress(on_progress, MinerUSampleStage::Downloading, 95, "解析结果下载完成", Some(loaded), total.or(Some(loaded)), None, None, false);
    Ok(bytes)
}

async fn read_response_bounded_with_label(
    response: reqwest::Response,
    limit: usize,
    label: &str,
) -> AppResult<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            format!("{label}超过大小上限"),
        ));
    }
    let mut bytes = Vec::with_capacity(limit.min(8 * 1024));
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AppErrorDto::new(
                "parser_engine.response_read_failed",
                format!("无法读取{label}"),
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(AppErrorDto::new(
                "parser_engine.response_too_large",
                format!("{label}超过大小上限"),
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

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut raw = Vec::new();
        let mut buffer = [0_u8; 4096];
        let header_end = loop {
            let read = socket.read(&mut buffer).await.expect("read request");
            if read == 0 {
                panic!("unexpected EOF while reading HTTP headers");
            }
            raw.extend_from_slice(&buffer[..read]);
            if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8(raw[..header_end].to_vec()).expect("headers utf8");
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while raw.len() < header_end + content_length {
            let read = socket.read(&mut buffer).await.expect("read body");
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&buffer[..read]);
        }
        (headers, raw[header_end..header_end + content_length].to_vec())
    }

    async fn write_http_response(
        socket: &mut tokio::net::TcpStream,
        status: &str,
        content_type: &str,
        body: &[u8],
    ) {
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket
            .write_all(header.as_bytes())
            .await
            .expect("write header");
        socket.write_all(body).await.expect("write body");
    }

    fn make_test_zip(entry_name: &str, content: &str) -> Vec<u8> {
        use std::io::Write;
        let cursor = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(cursor);
        writer
            .start_file(entry_name, zip::write::SimpleFileOptions::default())
            .expect("start zip entry");
        writer
            .write_all(content.as_bytes())
            .expect("write zip entry");
        writer.finish().expect("finish zip").into_inner()
    }

    #[tokio::test]
    async fn mineru_api_test_probes_v4_endpoint_from_full_task_url() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with(&format!(
                "GET /api/v4/extract/task/{MINERU_V4_PROBE_TASK_ID} HTTP/1.1"
            )));
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains("authorization: bearer v4-token")
            );
            let body = r#"{"code":-60012,"msg":"找不到任务","trace_id":"trace-ok"}"#;
            write_http_response(&mut socket, "200 OK", "application/json", body.as_bytes()).await;
        });
        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-v4.sqlite3"),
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
                    api_base_url: format!("http://{address}/api/v4/extract/task"),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 5,
                },
                api_key_change: ParserSecretChange::Replace {
                    value: "v4-token".into(),
                },
            })
            .await
            .expect("test v4 API");
        assert_eq!(result.status, ParserEngineTestStatus::Healthy);
        assert_eq!(result.code, "parser_engine.mineru_api_healthy");
        assert!(result.details.as_deref().unwrap_or("").contains("trace-ok"));
        server.await.expect("server");
        persistence.close().await;
    }

    #[tokio::test]
    async fn mineru_api_test_reports_token_errors_and_missing_key_for_v4() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            for body in [
                r#"{"code":"A0202","msg":"Token error","trace_id":"t-1"}"#,
                r#"{"code":"A0211","msg":"Token expired","trace_id":"t-2"}"#,
            ] {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let _ = read_http_request(&mut socket).await;
                write_http_response(&mut socket, "200 OK", "application/json", body.as_bytes())
                    .await;
            }
        });
        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-v4-err.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .expect("service");
        let missing = service
            .test_mineru(TestMinerURequest {
                config: MinerUConfig {
                    mode: MinerUInvocationMode::Api,
                    executable_path: "mineru".into(),
                    api_base_url: format!("http://{address}/api/v4/extract/task"),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 5,
                },
                api_key_change: ParserSecretChange::Clear,
            })
            .await
            .expect("missing key");
        assert_eq!(missing.status, ParserEngineTestStatus::Failed);
        assert_eq!(missing.code, "parser_engine.api_key_missing");

        let invalid = service
            .test_mineru(TestMinerURequest {
                config: MinerUConfig {
                    mode: MinerUInvocationMode::Api,
                    executable_path: "mineru".into(),
                    api_base_url: format!("http://{address}/api/v4/extract/task"),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 5,
                },
                api_key_change: ParserSecretChange::Replace {
                    value: "bad".into(),
                },
            })
            .await
            .expect("invalid token");
        assert_eq!(invalid.code, "parser_engine.mineru_api_authentication_failed");
        assert!(invalid.message.contains("A0202"));

        let expired = service
            .test_mineru(TestMinerURequest {
                config: MinerUConfig {
                    mode: MinerUInvocationMode::Api,
                    executable_path: "mineru".into(),
                    api_base_url: format!("http://{address}/api/v4/extract/task"),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 5,
                },
                api_key_change: ParserSecretChange::Replace {
                    value: "expired".into(),
                },
            })
            .await
            .expect("expired token");
        assert_eq!(expired.code, "parser_engine.mineru_api_token_expired");
        assert!(expired.message.contains("A0211"));
        server.await.expect("server");
        persistence.close().await;
    }

    #[tokio::test]
    async fn mineru_api_test_falls_back_to_v1_health_for_legacy_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with(&format!(
                "GET /api/v4/extract/task/{MINERU_V4_PROBE_TASK_ID} HTTP/1.1"
            )));
            write_http_response(&mut socket, "404 Not Found", "text/plain", b"not found").await;

            let (mut socket, _) = listener.accept().await.expect("accept");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("GET /v1/health HTTP/1.1"));
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains("authorization: bearer test-key")
            );
            let body = r#"{"version":"4.0.0","tier":"standard","features":{"output_formats":["markdown"]}}"#;
            write_http_response(&mut socket, "200 OK", "application/json", body.as_bytes()).await;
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

    #[tokio::test]
    async fn mineru_api_sample_test_runs_full_v4_upload_poll_and_zip_extract() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let zip_bytes = make_test_zip("full.md", "# MinerU API Probe\n\nParsed OK.");
        let server = tokio::spawn(async move {
            // 1. POST /api/v4/file-urls/batch
            let (mut socket, _) = listener.accept().await.expect("accept batch");
            let (headers, body) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("POST /api/v4/file-urls/batch HTTP/1.1"));
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains("authorization: bearer v4-token")
            );
            let req_json: Value = serde_json::from_slice(&body).expect("batch body");
            assert_eq!(req_json["model_version"], "vlm");
            assert_eq!(req_json["files"][0]["name"], MINERU_PROBE_FILE_NAME);
            let data_id = req_json["files"][0]["data_id"]
                .as_str()
                .expect("data_id")
                .to_owned();
            let batch_resp = format!(
                r#"{{"code":0,"msg":"ok","trace_id":"t-batch","data":{{"batch_id":"b-123","file_urls":["http://{address}/oss/upload.pdf?sig=abc"]}}}}"#
            );
            write_http_response(
                &mut socket,
                "200 OK",
                "application/json",
                batch_resp.as_bytes(),
            )
            .await;

            // 2. PUT signed upload URL (MUST NOT contain Content-Type or Authorization!)
            let (mut socket, _) = listener.accept().await.expect("accept put");
            let (headers, body) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("PUT /oss/upload.pdf?sig=abc HTTP/1.1"));
            let lower = headers.to_ascii_lowercase();
            assert!(
                !lower.contains("content-type:"),
                "PUT upload must omit Content-Type: {headers}"
            );
            assert!(
                !lower.contains("authorization:"),
                "PUT upload must omit Authorization: {headers}"
            );
            assert!(body.starts_with(b"%PDF-1.4"));
            write_http_response(&mut socket, "200 OK", "text/plain", b"").await;

            // 3. First poll: running
            let (mut socket, _) = listener.accept().await.expect("accept poll 1");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("GET /api/v4/extract-results/batch/b-123 HTTP/1.1"));
            let running = format!(
                r#"{{"code":0,"msg":"ok","trace_id":"t-poll-1","data":{{"batch_id":"b-123","extract_result":[{{"file_name":"{MINERU_PROBE_FILE_NAME}","data_id":"{data_id}","state":"running","err_msg":"","extract_progress":{{"extracted_pages":0,"total_pages":1}}}}]}}}}"#
            );
            write_http_response(&mut socket, "200 OK", "application/json", running.as_bytes())
                .await;

            // 4. Second poll: done
            let (mut socket, _) = listener.accept().await.expect("accept poll 2");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("GET /api/v4/extract-results/batch/b-123 HTTP/1.1"));
            let done = format!(
                r#"{{"code":0,"msg":"ok","trace_id":"t-poll-2","data":{{"batch_id":"b-123","extract_result":[{{"file_name":"{MINERU_PROBE_FILE_NAME}","data_id":"{data_id}","state":"done","err_msg":"","full_zip_url":"http://{address}/cdn/result.zip"}}]}}}}"#
            );
            write_http_response(&mut socket, "200 OK", "application/json", done.as_bytes()).await;

            // 5. GET full_zip_url (MUST NOT contain Authorization!)
            let (mut socket, _) = listener.accept().await.expect("accept zip");
            let (headers, _) = read_http_request(&mut socket).await;
            assert!(headers.starts_with("GET /cdn/result.zip HTTP/1.1"));
            assert!(!headers.to_ascii_lowercase().contains("authorization:"));
            write_http_response(&mut socket, "200 OK", "application/zip", &zip_bytes).await;
        });

        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-sample-v4.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .expect("service");
        let events = parking_lot::Mutex::new(Vec::<MinerUSampleStage>::new());
        let request = TestMinerUSampleRequest {
            config: MinerUConfig {
                mode: MinerUInvocationMode::Api,
                executable_path: "mineru".into(),
                api_base_url: format!("http://{address}/api/v4/extract/task"),
                tier: MinerUTier::Standard,
                timeout_seconds: 15,
            },
            api_key_change: ParserSecretChange::Replace {
                value: "v4-token".into(),
            },
            prefer_cache: true,
        };
        let result = service
            .test_mineru_sample(request.clone(), &CancellationToken::new(), |event| {
                events.lock().push(event.stage);
            })
            .await
            .expect("sample test");
        assert_eq!(result.status, ParserEngineTestStatus::Healthy);
        assert_eq!(result.model_version.as_deref(), Some("vlm"));
        assert_eq!(result.batch_id.as_deref(), Some("b-123"));
        assert_eq!(result.task_state.as_deref(), Some("done"));
        assert_eq!(result.trace_id.as_deref(), Some("t-poll-2"));
        assert!(!result.reused_cache);
        assert!(result.saved_input_path.is_some());
        assert!(result.saved_output_path.is_some());
        assert!(Path::new(result.saved_output_path.as_deref().unwrap()).is_file());
        assert!(
            result
                .preview
                .as_deref()
                .unwrap_or("")
                .contains("Parsed OK.")
        );
        let stages = events.lock().clone();
        for required in [
            MinerUSampleStage::Preparing,
            MinerUSampleStage::RequestingUpload,
            MinerUSampleStage::Uploading,
            MinerUSampleStage::Parsing,
            MinerUSampleStage::Downloading,
            MinerUSampleStage::Extracting,
            MinerUSampleStage::Done,
        ] {
            assert!(stages.contains(&required), "missing stage {required:?} in {stages:?}");
        }
        server.await.expect("server");

        // Second call with prefer_cache=true reuses saved result without hitting server.
        let cached = service
            .test_mineru_sample(request, &CancellationToken::new(), |_| {})
            .await
            .expect("cached sample test");
        assert_eq!(cached.status, ParserEngineTestStatus::Healthy);
        assert!(cached.reused_cache);
        assert_eq!(cached.batch_id.as_deref(), Some("b-123"));
        assert!(cached.preview.as_deref().unwrap_or("").contains("Parsed OK."));
        persistence.close().await;
    }

    #[tokio::test]
    async fn mineru_api_sample_test_reports_missing_key_and_failed_task() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept batch");
            let (_, body) = read_http_request(&mut socket).await;
            let req_json: Value = serde_json::from_slice(&body).expect("batch body");
            assert_eq!(req_json["model_version"], "pipeline");
            let batch_resp = format!(
                r#"{{"code":0,"msg":"ok","data":{{"batch_id":"b-fail","file_urls":["http://{address}/oss/u.pdf"]}}}}"#
            );
            write_http_response(
                &mut socket,
                "200 OK",
                "application/json",
                batch_resp.as_bytes(),
            )
            .await;

            let (mut socket, _) = listener.accept().await.expect("accept put");
            let _ = read_http_request(&mut socket).await;
            write_http_response(&mut socket, "200 OK", "text/plain", b"").await;

            let (mut socket, _) = listener.accept().await.expect("accept poll");
            let _ = read_http_request(&mut socket).await;
            let failed = r#"{"code":0,"msg":"ok","data":{"batch_id":"b-fail","extract_result":[{"file_name":"mineru-probe.pdf","state":"failed","err_msg":"parse failed"}]}}"#;
            write_http_response(&mut socket, "200 OK", "application/json", failed.as_bytes()).await;
        });

        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-sample-fail.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let service = ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            directory.path(),
            Arc::new(Semaphore::new(1)),
        )
        .expect("service");
        let missing = service
            .test_mineru_sample(
                TestMinerUSampleRequest {
                    config: MinerUConfig {
                        mode: MinerUInvocationMode::Api,
                        executable_path: "mineru".into(),
                        api_base_url: format!("http://{address}/api/v4"),
                        tier: MinerUTier::Basic,
                        timeout_seconds: 10,
                    },
                    api_key_change: ParserSecretChange::Clear,
                    prefer_cache: false,
                },
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("missing key");
        assert_eq!(missing.status, ParserEngineTestStatus::Failed);
        assert_eq!(missing.code, "parser_engine.api_key_missing");

        let failed = service
            .test_mineru_sample(
                TestMinerUSampleRequest {
                    config: MinerUConfig {
                        mode: MinerUInvocationMode::Api,
                        executable_path: "mineru".into(),
                        api_base_url: format!("http://{address}/api/v4"),
                        tier: MinerUTier::Basic,
                        timeout_seconds: 10,
                    },
                    api_key_change: ParserSecretChange::Replace {
                        value: "v4-token".into(),
                    },
                    prefer_cache: false,
                },
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("failed task");
        assert_eq!(failed.status, ParserEngineTestStatus::Failed);
        assert_eq!(failed.code, "parser_engine.mineru_sample_parse_failed");
        assert_eq!(failed.task_state.as_deref(), Some("failed"));
        assert_eq!(failed.details.as_deref(), Some("parse failed"));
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
