//! Bounded private Deep Agents sidecar. Ordinary chat never enters this module.
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::service::AiStreamUsage;
use crate::infrastructure::ai_agent_repository::{AgentJournal, StorageRequest};
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;

// Includes worst-case JSON escaping of a 10 MiB result plus protocol metadata.
const MAX_PROTOCOL_FRAME_BYTES: usize = 64 * 1024 * 1024;
const MAX_PROTOCOL_BYTES: usize = 64 * 1024 * 1024;
use crate::error::{AppErrorDto, AppResult, ResultExt};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct AgentTodo {
    pub content: String,
    pub status: TodoStatus,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

impl AgentTodo {
    pub(crate) fn validated(value: serde_json::Value) -> Option<Vec<Self>> {
        let items: Vec<Self> = serde_json::from_value(value).ok()?;
        (items.len() <= 64
            && items
                .iter()
                .all(|item| !item.content.trim().is_empty() && item.content.len() <= 1024)
            && items.iter().map(|item| item.content.len()).sum::<usize>() <= 16384)
            .then_some(items)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub status: AgentToolStatus,
    pub output: Option<String>,
    /// Position in the accumulated text, matching JavaScript String indices.
    pub text_offset_utf16: Option<usize>,
    /// Wall-clock start used for the live duration shown by the WebView.
    pub started_at_ms: Option<u64>,
    /// Final observed duration; kept in the existing persisted tool-call JSON.
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentToolStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentAction {
    Pause,
    Resume,
    Terminate,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlAgentRequest {
    pub conversation_id: String,
    pub task_id: String,
    pub action: AgentAction,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum AgentEvent {
    Storage {
        id: uuid::Uuid,
        request: StorageRequest,
    },
    TodoSnapshot {
        todos: serde_json::Value,
    },
    TextSnapshot {
        text: String,
    },
    Diagnostic {
        stage: DiagnosticStage,
        outcome: DiagnosticOutcome,
        step: u32,
        elapsed_ms: u64,
        error_code: Option<String>,
        exception_kind: String,
        http_status: Option<u16>,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        tool_name: Option<String>,
    },
    ModelTracePart {
        part: u32,
        last: bool,
        text: String,
    },
    ModelTrace {
        step: u32,
        field: TraceField,
        content: serde_json::Value,
    },
    SandboxRequest {
        #[serde(rename = "callId")]
        call_id: String,
        id: uuid::Uuid,
        name: String,
        arguments: serde_json::Value,
    },
    McpRequest {
        #[serde(rename = "callId", default)]
        call_id: String,
        id: String,
        name: String,
        arguments: serde_json::Value,
    },
    Delta {
        text: String,
    },
    Activity,
    State {
        paused: bool,
    },
    Tool {
        step: Option<u32>,
        call: AgentToolCall,
    },
    Done {
        input_tokens: u32,
        output_tokens: u32,
    },
    Error {
        code: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TraceField {
    Inputs,
    Outputs,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticStage {
    Runtime,
    Model,
    Tool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticOutcome {
    Started,
    Completed,
    Failed,
}

fn diagnostic_exception_kind(value: &str) -> &'static str {
    // Do not trust even the private child to supply arbitrary log text.
    const KINDS: &[&str] = &[
        "none",
        "AgentFailure",
        "TimeoutError",
        "APITimeoutError",
        "APIConnectionError",
        "BadRequestError",
        "AuthenticationError",
        "PermissionDeniedError",
        "RateLimitError",
        "InternalServerError",
        "ValidationError",
        "ValueError",
        "TypeError",
        "KeyError",
        "MemoryError",
        "GraphRecursionError",
        "ToolException",
    ];
    KINDS
        .iter()
        .copied()
        .find(|kind| *kind == value)
        .unwrap_or("unknown")
}

pub(crate) enum AgentTools<'a> {
    External(Option<&'a crate::modules::mcp_plugins::AgentMcpSession>),
    Project(Arc<super::projects::ProjectRun>),
}

impl AgentTools<'_> {
    pub(super) fn definitions(&self) -> &[crate::modules::mcp_plugins::AgentMcpTool] {
        match self {
            Self::External(session) => session.map(|s| s.tools()).unwrap_or_default(),
            Self::Project(_) => &[],
        }
    }

    async fn call(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> AppResult<crate::modules::mcp_plugins::McpToolReply> {
        match self {
            Self::External(Some(session)) => session.call(name, arguments).await,
            _ => Err(AppErrorDto::new(
                "ai.agent_tool_not_allowed",
                "本轮未选择该 MCP 工具",
            )),
        }
    }
}

async fn runtime_command(
    scope: Option<(&std::path::Path, &std::path::Path)>,
) -> AppResult<tokio::process::Command> {
    let directory = if cfg!(debug_assertions) {
        if cfg!(windows) {
            option_env!("TOOLBOX_AGENT_DEV_DIR").map_or_else(
                || {
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("binaries/tools-desktop-agent-ts")
                },
                PathBuf::from,
            )
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../agent-runtime/dist")
        }
    } else {
        std::env::current_exe()
            .app_error("ai.agent_runtime_missing", "无法定位 Agent 运行时")?
            .parent()
            .ok_or_else(|| AppErrorDto::new("ai.agent_runtime_missing", "无法定位 Agent 运行时"))?
            .join("tools-desktop-agent-ts")
    };
    command_from_directory(directory, scope).await
}

async fn command_from_directory(
    directory: PathBuf,
    scope: Option<(&std::path::Path, &std::path::Path)>,
) -> AppResult<tokio::process::Command> {
    let entry = directory.join("runtime.mjs");
    if !tokio::fs::metadata(&entry)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err(AppErrorDto::new(
            "ai.agent_runtime_missing",
            "Agent 运行时缺失，请重新准备桌面开发环境或修复安装",
        ));
    }
    let mut command = tokio::process::Command::new(directory.join(if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }));
    command.args(["--max-old-space-size=224", "--v8-pool-size=2"]);
    if scope.is_some() {
        // Project writes are brokered by Rust. The worker gets read access to
        // its shipped runtime and no filesystem write permission.
        command
            .arg("--permission")
            .arg(format!("--allow-fs-read={}", directory.display()));
    }
    command.arg(entry);
    // Only the Windows test binary can select the fixed, separately prepared comparison artifact.
    #[cfg(all(test, windows))]
    if scope.is_none()
        && std::env::var_os("TOOLS_DESKTOP_TEST_PYTHON_BASELINE").as_deref()
            == Some(std::ffi::OsStr::new("1"))
    {
        command = tokio::process::Command::new(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("binaries/agent-python-baseline/tools-desktop-agent.exe"),
        );
    }
    // Rust exports scrubbed task/step records. SDK auto-tracing here would send raw messages.
    command.env_clear();
    if let Some((project, temp)) = scope {
        command.current_dir(project);
        for key in ["TEMP", "TMP", "TMPDIR"] {
            command.env(key, temp);
        }
    }
    for key in [
        "SystemRoot",
        "WINDIR",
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
    command
        .env("UV_THREADPOOL_SIZE", "2")
        .env("NODE_USE_ENV_PROXY", "1")
        .env("NODE_DISABLE_COMPILE_CACHE", "1")
        .env("LANGSMITH_TRACING", "false")
        .env("LANGCHAIN_TRACING_V2", "false")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    Ok(command)
}

pub(crate) struct RuntimeWorker {
    child: tokio::process::Child,
    #[cfg(windows)]
    _job: crate::infrastructure::process_job::ProcessJob,
}

impl RuntimeWorker {
    pub(super) async fn spawn(
        scope: Option<(&std::path::Path, &std::path::Path)>,
        warm: bool,
        slots: Arc<Semaphore>,
    ) -> AppResult<Self> {
        let mut command = runtime_command(scope).await?;
        if warm {
            command.arg("--prewarm-project");
        }
        #[cfg(windows)]
        let permit = if warm {
            slots.try_acquire_owned().ok()
        } else {
            slots.acquire_owned().await.ok()
        }
        .ok_or_else(|| AppErrorDto::new("ai.agent_busy", "Agent 运行资源暂不可用").retryable())?;
        #[cfg(not(windows))]
        let _ = slots;
        let child = command.spawn().app_error(
            "ai.agent_runtime_missing",
            "Agent 运行时启动失败，请重新准备桌面开发环境或修复安装",
        )?;
        #[cfg(windows)]
        let mut child = child;
        #[cfg(windows)]
        let job = {
            let pid = child.id();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                crate::infrastructure::process_job::ProcessJob::attach_with_budget(
                    pid,
                    Some(512 * 1024 * 1024),
                )
            })
            .await;
            match result {
                Ok(Ok(job)) => job,
                _ => {
                    let _ = child.kill().await;
                    return Err(AppErrorDto::new(
                        "ai.agent_runtime_failed",
                        "无法限制 Agent 进程资源",
                    ));
                }
            }
        };
        tracing::info!(target: "ai_agent::diagnostics", pid = child.id(), warm, "Agent runtime spawned");
        Ok(Self {
            child,
            #[cfg(windows)]
            _job: job,
        })
    }

    pub(super) async fn prepare(
        &mut self,
        assembly: &super::project_startup::ProjectAssembly,
    ) -> bool {
        let Some(input) = self.child.stdin.as_mut() else {
            return false;
        };
        let mut setup = serde_json::json!({
            "context": assembly.prompt, "timezone": assembly.timezone, "mcpTools": [], "writable": assembly.writable,
        })
        .to_string();
        setup.push('\n');
        if input.write_all(setup.as_bytes()).await.is_err() {
            return false;
        }
        const ACK: &[u8] = b"{\"prepared\":true}\n";
        let mut bytes = [0; ACK.len()];
        let Some(stdout) = self.child.stdout.as_mut() else {
            return false;
        };
        stdout.read_exact(&mut bytes).await.is_ok() && bytes == ACK
    }

    pub(super) fn live(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) async fn stop(&mut self) -> AppResult<()> {
        let _ = self.child.start_kill();
        tokio::time::timeout(Duration::from_secs(2), self.child.wait())
            .await
            .map_err(|_| AppErrorDto::new("ai.agent_cleanup_timeout", "Agent 运行时退出超时"))?
            .app_error("ai.agent_cleanup_failed", "Agent 运行时回收失败")?;
        Ok(())
    }
}

pub(crate) struct RuntimeLaunch<'a> {
    pub journal: Option<(&'a AgentJournal, &'a parking_lot::Mutex<Vec<AgentToolCall>>)>,
    pub blocking_slots: Arc<Semaphore>,
    pub tools: AgentTools<'a>,
    pub prepared: Option<RuntimeWorker>,
}

pub(crate) async fn stream<F, E>(
    mut configuration: Zeroizing<String>,
    cancellation: &CancellationToken,
    mut control: watch::Receiver<bool>,
    launch: RuntimeLaunch<'_>,
    mut on_delta: F,
    mut on_event: E,
) -> AppResult<(String, AiStreamUsage)>
where
    F: FnMut(&str) -> AppResult<()> + Send,
    E: FnMut(AgentEvent) -> AppResult<()> + Send,
{
    let RuntimeLaunch {
        journal,
        blocking_slots,
        tools,
        prepared,
    } = launch;
    let calls = journal.map(|(_, calls)| calls);
    let journal = journal.map(|(store, _)| store);
    let deadline = match journal {
        Some(journal) => journal.remaining_time().await,
        None => Ok(Duration::from_secs(600)),
    };
    let started = std::time::Instant::now();
    tracing::info!(target: "ai_agent::diagnostics", "Agent runtime starting");
    if cancellation.is_cancelled() {
        if let Some(mut worker) = prepared {
            worker.stop().await?;
        }
        return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
    }
    let mut worker = match prepared {
        Some(worker) => worker,
        None => {
            let scope = match &tools {
                AgentTools::Project(run) => Some((run.directory(), run.temp_directory())),
                AgentTools::External(_) => None,
            };
            RuntimeWorker::spawn(scope, false, blocking_slots.clone()).await?
        }
    };
    let mut sandbox = super::sandbox::Sandbox::default();
    let mut active_tool: Option<(String, String, Option<String>)> = None;
    let mut backend_requests = 0;
    let child = &mut worker.child;
    let work = async {
        let deadline = deadline?;
        let deadline = tokio::time::Instant::now() + deadline;
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| AppErrorDto::new("ai.agent_runtime_failed", "Agent 输入通道不可用"))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| AppErrorDto::new("ai.agent_runtime_failed", "Agent 输出通道不可用"))?;
        configuration.push('\n');
        input
            .write_all(configuration.as_bytes())
            .await
            .app_error("ai.agent_runtime_failed", "无法启动 Agent")?;
        configuration.clear();
        if *control.borrow_and_update() {
            input
                .write_all(b"{\"paused\":true}\n")
                .await
                .app_error("ai.agent_runtime_failed", "无法暂停 Agent")?;
        }
        let mut reader = BufReader::new(output);
        let mut text = String::new();
        let mut bytes = 0_usize;
        let mut diagnostics = 0_u32;
        let mut model_trace_frames = 0_u32;
        let mut trace_parts = String::new();
        let mut next_trace_part = 0_u32;
        let mut mcp_request_ids = std::collections::HashSet::new();
        let mut idle = tokio::time::Instant::now() + Duration::from_secs(90);
        let mut line = Vec::new();
        loop {
            // take() bounds allocation even if a broken runtime never sends a newline.
            let remaining = MAX_PROTOCOL_FRAME_BYTES.saturating_sub(line.len());
            let mut bounded = (&mut reader).take(remaining as u64);
            let read = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消")),
                _ = tokio::time::sleep_until(deadline) => return Err(AppErrorDto::new("ai.agent_timeout","Agent 已达到 10 分钟总时限")),
                changed = control.changed() => {
                    if changed.is_err() { return Err(AppErrorDto::new("ai.cancelled", "Agent 控制通道已关闭")); }
                    let paused = *control.borrow_and_update();
                    input.write_all(if paused { b"{\"paused\":true}\n" } else { b"{\"paused\":false}\n" }).await
                        .app_error("ai.agent_runtime_failed", "无法控制 Agent")?;
                    idle = tokio::time::Instant::now() + Duration::from_secs(90);
                    continue;
                }
                _ = tokio::time::sleep_until(idle), if !*control.borrow() => {
                    tracing::warn!(target: "ai_agent::diagnostics", timeout_kind = "protocol_idle",
                        limit_seconds = 90, "Agent timed out");
                    return Err(AppErrorDto::new("ai.agent_timeout", "Agent 响应超时"));
                }
                result = bounded.read_until(b'\n', &mut line) => result.app_error("ai.agent_runtime_failed", "Agent 流读取失败")?,
            };
            let frame_bytes = line.len();
            if read == 0 || line.last() != Some(&b'\n') {
                tracing::warn!(target: "ai_agent::diagnostics", eof = read == 0,
                    frame_bytes = line.len(), total_bytes = bytes,
                    "Agent protocol ended or exceeded budget before completion");
                return Err(AppErrorDto::new(
                    if read == 0 && journal.is_some() {
                        "ai.agent_process_lost"
                    } else {
                        "ai.agent_incomplete_response"
                    },
                    "Agent 响应未完整结束",
                ));
            }
            idle = tokio::time::Instant::now() + Duration::from_secs(90);
            let event: AgentEvent = serde_json::from_slice(&line)
                .app_error("ai.agent_protocol_error", "Agent 流格式无效")?;
            line.clear();
            let event = if let AgentEvent::ModelTracePart { part, last, text } = event {
                // The serialized trace of a 64 MiB input can expand when a provider re-encodes messages.
                if part != next_trace_part
                    || part >= 64
                    || trace_parts.len() + text.len() > 2 * MAX_PROTOCOL_FRAME_BYTES
                {
                    return Err(AppErrorDto::new(
                        "ai.agent_protocol_error",
                        "模型追踪分段无效",
                    ));
                }
                trace_parts.push_str(&text);
                next_trace_part += 1;
                if !last {
                    continue;
                }
                let reassembled = serde_json::from_str(&trace_parts)
                    .app_error("ai.agent_protocol_error", "模型追踪分段格式无效")?;
                trace_parts = String::new();
                next_trace_part = 0;
                if !matches!(reassembled, AgentEvent::ModelTrace { .. }) {
                    return Err(AppErrorDto::new(
                        "ai.agent_protocol_error",
                        "模型追踪分段类型无效",
                    ));
                }
                reassembled
            } else {
                event
            };
            if matches!(event, AgentEvent::ModelTrace { .. }) {
                model_trace_frames += 1;
                if model_trace_frames > 32 {
                    return Err(AppErrorDto::new(
                        "ai.agent_protocol_error",
                        "模型追踪帧超过上限",
                    ));
                }
            } else {
                bytes += frame_bytes;
                if bytes > MAX_PROTOCOL_BYTES {
                    return Err(AppErrorDto::new(
                        "ai.agent_incomplete_response",
                        "Agent 协议数据超过上限",
                    ));
                }
            }
            match event {
                AgentEvent::Storage { id, request } => {
                    let store = journal.ok_or_else(|| {
                        AppErrorDto::new("ai.agent_protocol_error", "本轮无检查点存储")
                    })?;
                    let committed = store.storage(request).await?;
                    if let Some(todos) = committed.todos {
                        on_event(AgentEvent::TodoSnapshot {
                            todos: serde_json::json!(todos),
                        })?;
                    }
                    let mut response = serde_json::to_vec(
                        &serde_json::json!({"storageResult":{"id":id,"value":committed.reply}}),
                    )
                    .app_error("ai.agent_protocol_error", "无法编码检查点回执")?;
                    if response.len() >= MAX_PROTOCOL_FRAME_BYTES {
                        return Err(AppErrorDto::new(
                            "ai.agent_checkpoint_invalid",
                            "检查点超过上限",
                        ));
                    }
                    response.push(b'\n');
                    input
                        .write_all(&response)
                        .await
                        .app_error("ai.agent_process_lost", "检查点已提交，Agent 已断开")?;
                }
                AgentEvent::TodoSnapshot { todos } => {
                    if journal.is_none()
                        && let Some(items) = AgentTodo::validated(todos)
                    {
                        on_event(AgentEvent::TodoSnapshot {
                            todos: serde_json::json!(items),
                        })?;
                    }
                }
                AgentEvent::TextSnapshot { text: snapshot } => {
                    if snapshot.len() > 2 * 1024 * 1024 {
                        return Err(AppErrorDto::new(
                            "ai.response_too_large",
                            "模型回复超过上限",
                        ));
                    }
                    text.clone_from(&snapshot);
                    on_event(AgentEvent::TextSnapshot { text: snapshot })?;
                }
                AgentEvent::Diagnostic {
                    stage,
                    outcome,
                    step,
                    elapsed_ms,
                    error_code,
                    exception_kind,
                    http_status,
                    input_tokens,
                    output_tokens,
                    tool_name,
                } => {
                    diagnostics += 1;
                    if diagnostics > 128 {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "Agent 诊断记录超过上限",
                        ));
                    }
                    let code = error_code.as_deref().map(runtime_error);
                    tracing::info!(target: "ai_agent::diagnostics", ?stage, ?outcome, step,
                        elapsed_ms, error_code = code.as_ref().map(|error| error.code.as_str()),
                        exception_kind = diagnostic_exception_kind(&exception_kind),
                        http_status = http_status.filter(|status| (100..=599).contains(status)),
                        "Agent runtime step");
                    let tool_name = tool_name.filter(|name| {
                        name == "current_datetime"
                            || name == "write_todos"
                            || super::sandbox::native(name)
                            || tools.definitions().iter().any(|tool| tool.name == *name)
                    });
                    on_event(AgentEvent::Diagnostic {
                        stage,
                        outcome,
                        step,
                        elapsed_ms,
                        error_code: code.map(|e| e.code),
                        exception_kind: diagnostic_exception_kind(&exception_kind).into(),
                        http_status,
                        input_tokens,
                        output_tokens,
                        tool_name,
                    })?;
                }
                AgentEvent::SandboxRequest {
                    call_id,
                    id,
                    name,
                    arguments,
                } => {
                    backend_requests += 1;
                    if backend_requests > 128
                        || !active_tool
                            .as_ref()
                            .is_some_and(|(current, tool, _)| current == &call_id && tool == &name)
                    {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "文件沙盒请求不属于正在执行的工具",
                        ));
                    }
                    let scope = super::sandbox::Scope {
                        project: match &tools {
                            AgentTools::Project(project) => Some(project),
                            _ => None,
                        },
                        store: journal.ok_or_else(|| {
                            AppErrorDto::new("ai.agent_checkpoint_invalid", "文件沙盒需要任务存储")
                        })?,
                        slots: blocking_slots.clone(),
                        cancellation,
                    };
                    let (output, is_error) = match async {
                        if let Some((_, _, Some(path))) = &active_tool {
                            sandbox.materialize(&scope, path).await?;
                        }
                        sandbox.call(&scope, &name, &call_id, arguments).await
                    }
                    .await
                    {
                        Ok(v) => (v.to_string(), false),
                        Err(e) => (format!("{}: {}", e.code, e.message), true),
                    };
                    let mut response=serde_json::json!({"sandboxResult":{"id":id,"output":output,"isError":is_error}}).to_string();
                    response.push('\n');
                    input
                        .write_all(response.as_bytes())
                        .await
                        .app_error("ai.agent_process_lost", "文件沙盒回执发送失败")?;
                }
                AgentEvent::McpRequest {
                    call_id,
                    id,
                    name,
                    arguments,
                } => {
                    if !tools
                        .definitions()
                        .iter()
                        .any(|definition| definition.name == name)
                        || id.is_empty()
                        || id.len() > 64
                        || name.len() > 64
                        || mcp_request_ids.len() >= 32
                        || !mcp_request_ids.insert(id.clone())
                    {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "MCP 工具请求无效或重复",
                        ));
                    }
                    let call_started = std::time::Instant::now();
                    tracing::info!(target: "ai_agent::diagnostics", tool = ?name,
                        call_index = mcp_request_ids.len(), "Agent MCP call started");
                    let cached = if let Some(store) = journal {
                        store.begin_operation(&call_id, &name, &arguments).await?
                    } else {
                        None
                    };
                    let (output, is_error) = if let Some(receipt) = cached {
                        receipt
                    } else {
                        let reply = tokio::time::timeout(
                            Duration::from_secs(9),
                            tools.call(&name, arguments),
                        )
                        .await
                        .unwrap_or_else(|_| {
                            Err(AppErrorDto::new(
                                "mcp_plugin.tool_timeout",
                                "MCP 工具调用超时",
                            ))
                        });
                        tracing::info!(target: "ai_agent::diagnostics", tool = ?name,
                        call_index = mcp_request_ids.len(), elapsed_ms = call_started.elapsed().as_millis() as u64,
                        is_error = reply.as_ref().map(|value| value.is_error).unwrap_or(true),
                        error_code = reply.as_ref().err().map(|error| error.code.as_str()),
                        "Agent MCP call finished");
                        let (output, is_error) = match reply {
                            Ok(reply) => (reply.output, reply.is_error),
                            Err(error) => (format!("{}: {}", error.code, error.message), true),
                        };
                        if let Some(store) = journal {
                            store.finish_operation(&call_id, &output, is_error).await?;
                        }
                        (output, is_error)
                    };
                    let mut response = serde_json::to_vec(&serde_json::json!({
                        "mcpResult": { "id": id, "output": output, "isError": is_error },
                    }))
                    .app_error("ai.agent_protocol_error", "无法编码 MCP 工具结果")?;
                    response.push(b'\n');
                    input
                        .write_all(&response)
                        .await
                        .app_error("ai.agent_process_lost", "工具回执已保存，Agent 已断开")?;
                }
                AgentEvent::Tool { ref call, .. }
                    if call.id.len() > 128
                        || call.name.len() > 64
                        || call.arguments.len() > 16 * 1024
                        || call
                            .output
                            .as_ref()
                            .is_some_and(|output| output.len() > MAX_TOOL_RESULT_BYTES) =>
                {
                    return Err(AppErrorDto::new(
                        "ai.agent_protocol_error",
                        "工具记录超出上限",
                    ));
                }
                event @ AgentEvent::Tool { .. } => {
                    if let AgentEvent::Tool { call, .. } = &event {
                        active_tool = if matches!(call.status, AgentToolStatus::Running) {
                            Some((
                                call.id.clone(),
                                call.name.clone(),
                                serde_json::from_str::<serde_json::Value>(&call.arguments)
                                    .ok()
                                    .and_then(|args| args["file_path"].as_str().map(str::to_owned)),
                            ))
                        } else {
                            None
                        };
                    }
                    on_event(event)?;
                    if let (Some(store), Some(calls)) = (journal, calls) {
                        let snapshot = serde_json::to_string(&*calls.lock())
                            .app_error("ai.chat_write_failed", "无法编码工具记录")?;
                        store.persist_tools(snapshot, &text).await?;
                    }
                }
                AgentEvent::Delta { text: delta } => {
                    if text.len() + delta.len() > 2 * 1024 * 1024 {
                        return Err(AppErrorDto::new(
                            "ai.response_too_large",
                            "模型回复超过上限",
                        ));
                    }
                    on_delta(&delta)?;
                    text.push_str(&delta);
                }
                AgentEvent::Done {
                    input_tokens,
                    output_tokens,
                } => {
                    if text.is_empty() {
                        return Err(AppErrorDto::new(
                            "ai.agent_empty_response",
                            "Agent 未返回文本",
                        ));
                    }
                    return Ok((
                        text,
                        AiStreamUsage {
                            input_tokens: Some(input_tokens),
                            output_tokens: Some(output_tokens),
                        },
                    ));
                }
                AgentEvent::Error { code } => return Err(runtime_error(&code)),
                event => on_event(event)?,
            }
        }
    };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消")),
        result = tokio::time::timeout(Duration::from_secs(600), work) => result.unwrap_or_else(|_| {
            tracing::warn!(target: "ai_agent::diagnostics", timeout_kind = "runtime_total",
                limit_seconds = 600, "Agent timed out");
            Err(AppErrorDto::new("ai.agent_timeout", "Agent 已达到 10 分钟总时限"))
        }),
    };
    tracing::info!(target: "ai_agent::diagnostics", elapsed_ms = started.elapsed().as_millis() as u64,
        error_code = result.as_ref().err().map(|error| error.code.as_str()),
        request_id = result.as_ref().err().map(|error| error.request_id.as_str()),
        "Agent runtime execution finished");
    let shell_cleanup = sandbox.close().await;
    worker.stop().await?;
    shell_cleanup?;
    result
}

fn runtime_error(code: &str) -> AppErrorDto {
    let (code, message) = match code {
        "ai.agent_checkpoint_missing" => ("ai.agent_checkpoint_missing", "缺少本轮已提交的检查点"),
        "ai.agent_checkpoint_invalid" => ("ai.agent_checkpoint_invalid", "检查点格式或版本不兼容"),
        "ai.authentication_failed" => ("ai.authentication_failed", "模型鉴权失败，请检查 API Key"),
        "ai.rate_limited" => ("ai.rate_limited", "模型请求频率受限"),
        "ai.provider_unavailable" => ("ai.provider_unavailable", "模型服务暂不可用"),
        "ai.network_failed" => ("ai.network_failed", "无法连接模型服务"),
        "ai.request_rejected" => (
            "ai.request_rejected",
            "模型拒绝了 Agent 请求，请检查协议与参数",
        ),
        "ai.response_too_large" => ("ai.response_too_large", "Agent 回复超过大小上限"),
        "ai.agent_timeout" => ("ai.agent_timeout", "Agent 响应超时"),
        "ai.context_length_exceeded" => (
            "ai.context_length_exceeded",
            "Agent 工具与当前消息超过上下文窗口",
        ),
        "ai.agent_tool_limit" | "ai.agent_step_limit" => {
            ("ai.agent_step_limit", "Agent 已达到执行步数上限")
        }
        "ai.agent_incomplete_response" => (
            "ai.agent_incomplete_response",
            "模型响应被截断，请调整输出参数后重试",
        ),
        "ai.agent_tool_not_allowed" => ("ai.agent_tool_not_allowed", "Agent 请求了未注册的工具"),
        "ai.agent_protocol_error" => ("ai.agent_protocol_error", "Agent 内部通信格式无效"),
        "ai.agent_tool_arguments_invalid" => (
            "ai.agent_tool_arguments_invalid",
            "Agent 工具参数无效或超过上限",
        ),
        "ai.agent_tool_result_invalid" => {
            ("ai.agent_tool_result_invalid", "Agent 工具结果格式无效")
        }
        "ai.agent_tool_result_too_large" => (
            "ai.agent_tool_result_too_large",
            "Agent 工具结果超过 10 MiB 上限",
        ),
        "ai.agent_empty_response" => ("ai.agent_empty_response", "Agent 未返回文本"),
        _ => (
            "ai.agent_generation_failed",
            "Agent 生成失败，请检查模型协议、工具调用能力和参数",
        ),
    };
    let error = AppErrorDto::new(code, message);
    if matches!(
        code,
        "ai.agent_timeout" | "ai.rate_limited" | "ai.provider_unavailable" | "ai.network_failed"
    ) {
        error.retryable()
    } else {
        error
    }
}

#[cfg(test)]
mod runtime_path_tests {
    use super::AgentEvent;

    #[tokio::test]
    async fn missing_agent_resources_report_repairable_installation_error() {
        let directory = tempfile::tempdir().expect("isolated directory");
        let error = super::command_from_directory(directory.path().to_owned(), None)
            .await
            .expect_err("missing runtime");
        assert_eq!(error.code, "ai.agent_runtime_missing");
        assert!(error.message.contains("修复安装"));
    }

    #[test]
    fn diagnostics_accept_only_known_stages_and_safe_error_metadata() {
        let raw = r#"{"type":"diagnostic","stage":"model","outcome":"failed","step":2,"elapsed_ms":60000,"error_code":"ai.agent_timeout","exception_kind":"APITimeoutError","http_status":null}"#;
        assert!(matches!(
            serde_json::from_str::<AgentEvent>(raw),
            Ok(AgentEvent::Diagnostic { step: 2, .. })
        ));
        assert!(serde_json::from_str::<AgentEvent>(&raw.replace("model", "SECRET")).is_err());
        assert_eq!(
            super::diagnostic_exception_kind("Bearer SECRET\nforged"),
            "unknown"
        );
        assert_eq!(
            super::diagnostic_exception_kind("APITimeoutError"),
            "APITimeoutError"
        );
        assert_eq!(
            super::runtime_error("SECRET").code,
            "ai.agent_generation_failed"
        );
        for code in [
            "ai.agent_tool_arguments_invalid",
            "ai.agent_tool_result_invalid",
            "ai.agent_tool_result_too_large",
            "ai.agent_protocol_error",
            "ai.agent_empty_response",
        ] {
            assert_eq!(super::runtime_error(code).code, code);
        }
    }

    #[test]
    fn accepts_legacy_tool_events_without_a_text_offset() {
        let event: AgentEvent = serde_json::from_str(
            r#"{"type":"tool","call":{"id":"one","name":"current_datetime","arguments":"{}","status":"completed","output":"result"}}"#,
        )
        .expect("legacy event");
        let AgentEvent::Tool { call, .. } = event else {
            panic!("tool event expected");
        };
        assert_eq!(call.text_offset_utf16, None);
        assert_eq!(call.started_at_ms, None);
        assert_eq!(call.duration_ms, None);
    }
}
