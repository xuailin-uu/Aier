//! Bounded private Deep Agents sidecar. Ordinary chat never enters this module.
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::agent_questions::{AgentQuestion, AgentQuestionAnswer, QuestionSession};
use super::service::AiStreamUsage;
use crate::infrastructure::ai_agent_repository::{AgentJournal, StorageRequest};
use crate::modules::mcp_plugins::{MAX_TOOL_ARGUMENT_BYTES, MAX_TOOL_RESULT_BYTES};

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
    pub(super) fn settle(todos: &mut [Self]) {
        for todo in todos {
            if todo.status == TodoStatus::InProgress {
                todo.status = TodoStatus::Pending;
            }
        }
    }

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

pub const OUTPUT_PAGE_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentOutputRef {
    pub conversation_id: String,
    pub message_id: String,
    pub call_id: String,
    pub started_at_ms: Option<u64>,
    pub pages: u32,
    #[serde(default)]
    pub is_json: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentChangeSummary {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    pub uncounted: u32,
    /// Missing on historical receipts whose totals still included images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_count: Option<u32>,
    /// Older receipts also counted files in the task workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_only: Option<bool>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentArtifacts {
    pub summary: AgentChangeSummary,
    pub images: Vec<String>,
    pub files: Vec<String>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentDiffKind {
    Created,
    Modified,
    Deleted,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentDiffFile {
    pub path: String,
    pub kind: AgentDiffKind,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentDiffPage {
    pub items: Vec<AgentDiffFile>,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentDiffText {
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentMcpToolName {
    pub service_name: String,
    pub tool_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentToolCall {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeReceipt>,
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub status: AgentToolStatus,
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub mcp_tool: Option<AgentMcpToolName>,
    /// Host-side task call that owns this child tool, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub parent_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub output_ref: Option<AgentOutputRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub change_summary: Option<AgentChangeSummary>,
    /// Position in the accumulated text, matching JavaScript String indices.
    pub text_offset_utf16: Option<usize>,
    /// Wall-clock start used for the live duration shown by the WebView.
    pub started_at_ms: Option<u64>,
    /// Final observed duration; kept in the existing persisted tool-call JSON.
    pub duration_ms: Option<u64>,
}

impl AgentToolCall {
    pub(super) fn activity(name: &str, status: AgentToolStatus) -> Self {
        Self {
            knowledge: None,
            id: format!("activity:{}", uuid::Uuid::new_v4()),
            name: name.into(),
            arguments: "{}".into(),
            status,
            output: None,
            mcp_tool: None,
            parent_call_id: None,
            change_summary: None,
            output_ref: None,
            text_offset_utf16: None,
            started_at_ms: None,
            duration_ms: None,
        }
    }

    pub(crate) fn project_output(&mut self, conversation: &str, message: &str) {
        let Some(raw) = &self.output else { return };
        if raw.len() <= OUTPUT_PAGE_BYTES {
            return;
        }
        self.output_ref = Some(AgentOutputRef {
            conversation_id: conversation.into(),
            message_id: message.into(),
            call_id: self.id.clone(),
            started_at_ms: self.started_at_ms,
            is_json: matches!(raw.trim_start().as_bytes().first(), Some(b'{' | b'['))
                && serde_json::from_str::<serde::de::IgnoredAny>(raw).is_ok(),
            pages: raw.len().div_ceil(OUTPUT_PAGE_BYTES) as u32,
        });
        self.output = match self.name.as_str() {
            "execute" | "run_script" | "edit_file" | "write_file" | "mcp__task_bash"
                if self.status == AgentToolStatus::Completed =>
            {
                download_artifacts(raw)
            }
            _ => None,
        };
    }
}

// Retain only the fields the download controls consume; the full shell receipt stays pageable.
fn download_artifacts(raw: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value["exitCode"].as_i64() != Some(0) || !value.get("error")?.is_null() {
        return None;
    }
    let files: Vec<_> = value["artifacts"]
        .as_array()?
        .iter()
        .take(16)
        .filter_map(|file| {
            let path = file["path"].as_str()?;
            let text = file["text"].as_str()?;
            let role = file["role"].as_str()?;
            (!path.is_empty()
                && path.len() <= 4096
                && text.encode_utf16().count() <= 32768
                && matches!(role, "script" | "deliverable"))
            .then(|| serde_json::json!({ "path":path, "text":text, "role":role }))
        })
        .collect();
    let action = value["fileAction"]
        .as_str()
        .filter(|action| matches!(*action, "create" | "modify"));
    if files.is_empty() && action.is_none() {
        return None;
    }
    let mut receipt = serde_json::json!({"exitCode":0,"error":null,"artifacts":files});
    if let Some(action) = action {
        receipt["fileAction"] = action.into();
    }
    Some(receipt.to_string())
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
    Steer {
        id: String,
        content: String,
    },
    AnswerQuestion {
        id: String,
        index: usize,
        answer: AgentQuestionAnswer,
    },
    SkipQuestions {
        id: String,
    },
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
    #[serde(rename = "oauthAccess")]
    OAuthAccess {
        id: uuid::Uuid,
        key: String,
    },
    InputChunk {
        id: uuid::Uuid,
        key: String,
        offset: usize,
    },
    QuestionRequest {
        id: uuid::Uuid,
        #[serde(rename = "callId")]
        call_id: String,
        questions: Vec<AgentQuestion>,
    },
    #[serde(skip)]
    QuestionPanel(Option<Arc<QuestionSession>>),
    Storage {
        id: uuid::Uuid,
        request: StorageRequest,
    },
    ContextCompressed {
        messages: u32,
    },
    ContextUsage {
        context: LastRequestContext,
    },
    TodoSnapshot {
        todos: serde_json::Value,
    },
    #[serde(skip)]
    ReplySurfaceSnapshot {
        reply_surfaces: Vec<super::agent_reply_ui::AgentReplySurface>,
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
        output_policy: Option<OutputPolicy>,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        tool_name: Option<String>,
        queue_ms: Option<u64>,
        parent_call_id: Option<String>,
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
    Reasoning {
        text: String,
    },
    SshPreparation {
        active: bool,
    },
    Activity,
    GeneratedImage {
        id: String,
        data: String,
        #[serde(rename = "requestId", default)]
        request_id: Option<uuid::Uuid>,
    },
    TeamRead {
        proof: String,
        #[serde(rename = "startedAtMs")]
        started_at_ms: i64,
    },
    ModelCall {
        report: super::call_log::ModelCallReport,
    },
    ProviderActivity {
        id: String,
        name: String,
        status: AgentToolStatus,
        #[serde(default)]
        search: super::chat_activity::SearchDetails,
    },
    Reconnecting {
        attempt: u8,
    },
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
        #[serde(default)]
        budget: Vec<BudgetLimit>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetDimension {
    ModelCalls,
    ToolDispatches,
    InputTokens,
    OutputTokens,
    WallClock,
}

#[derive(Debug, Deserialize)]
pub struct BudgetLimit {
    dimension: BudgetDimension,
    used: u64,
    limit: u64,
}

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct LastRequestContext {
    pub(super) breakdown: super::chat::ContextTokenBreakdown,
    #[serde(rename = "contextLimit")]
    pub(super) context_limit: Option<u32>,
    pub(super) input: Option<u32>,
    pub(super) output: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TraceField {
    Inputs,
    Outputs,
}

// Do not log free-form provider strings, partial text or tool arguments.
#[derive(Deserialize)]
pub(crate) struct OutputPolicy {
    limit: Option<u64>,
    source: LimitSource,
    reason: Option<OutputReason>,
    recovery: Option<OutputRecovery>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LimitSource {
    ProviderDefault,
    Request,
    ProtocolDefault,
    Summary,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OutputReason {
    Length,
    MissingEnd,
    Incomplete,
    ContentFilter,
    Interrupted,
    Completed,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OutputRecovery {
    ContinueText,
    RebuildTool,
    RetryStep,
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

// The parent and up to 50 delegated models can overlap. A completed sibling or a provider event
// must not shorten the other model's wait. The worker owns the hard deadline.
#[derive(Default)]
struct ProtocolWait {
    model_timeout: Option<Duration>,
    models: HashSet<u32>,
    retrying: u8,
}

impl ProtocolWait {
    fn model(&mut self, step: u32, outcome: &DiagnosticOutcome) -> AppResult<()> {
        if matches!(outcome, DiagnosticOutcome::Started) {
            if self.models.len() >= 51 || !self.models.insert(step) {
                return Err(AppErrorDto::new(
                    "ai.agent_protocol_error",
                    "模型调用序号无效",
                ));
            }
        } else {
            self.models.remove(&step);
        }
        Ok(())
    }

    fn reconnect(&mut self, attempt: u8) {
        match attempt {
            1 => self.retrying = self.retrying.saturating_add(1),
            0 => self.retrying = self.retrying.saturating_sub(1),
            _ => {}
        }
    }

    fn window(&self) -> Duration {
        if self.models.is_empty() && self.retrying == 0 {
            // The longest background operation can use the dependency deadline plus delivery time.
            Duration::from_secs(555)
        } else {
            self.model_timeout
                .unwrap_or(super::service::AGENT_MODEL_TIMEOUT)
                + Duration::from_secs(15)
        }
    }
}

fn decode_worker_event(
    line: &[u8],
    journaled: bool,
    received_bytes: usize,
) -> AppResult<AgentEvent> {
    if !line.ends_with(b"\n") {
        tracing::warn!(target: "ai_agent::diagnostics", eof = line.is_empty(),
            frame_bytes = line.len(), total_bytes = received_bytes,
            "Agent protocol ended before completion");
        let code = if journaled {
            "ai.agent_process_lost"
        } else {
            "ai.agent_incomplete_response"
        };
        return Err(AppErrorDto::new(code, "Agent 响应未完整结束"));
    }
    serde_json::from_slice(line).app_error("ai.agent_protocol_error", "Agent 流格式无效")
}

fn diagnostic_exception_kind(value: &str) -> &'static str {
    // Do not trust even the private child to supply arbitrary log text.
    const KINDS: &[&str] = &[
        "none",
        "AgentFailure",
        "TimeoutError",
        "APITimeoutError",
        "APIConnectionTimeoutError",
        "ContextOverflowError",
        "FetchError",
        "SyntaxError",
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

pub(super) fn runtime_directory() -> AppResult<PathBuf> {
    Ok(if cfg!(debug_assertions) {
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
    })
}

async fn runtime_command(
    scope: Option<(&std::path::Path, &std::path::Path)>,
) -> AppResult<tokio::process::Command> {
    command_from_directory(runtime_directory()?, scope).await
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
            "context": assembly.prompt, "timezone": assembly.timezone, "mcpTools": [], "mcpManagement": assembly.writable, "writable": assembly.writable,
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
    pub(super) network_slot: Option<tokio::sync::SemaphorePermit<'a>>,
    pub(super) originals: Vec<super::task_shell::TaskOriginal>,
    pub input_files: HashMap<String, &'a str>,
    pub grants: HashMap<String, (String, super::domain::OAuthService)>,
    pub ai: Option<&'a super::AiService>,
    pub(crate) chat: (
        &'a super::chat::AiChatService,
        &'a super::chat::ActiveChatTask,
    ),
    pub(super) call_targets: Vec<super::analytics::NewModelCallLog>,
    pub(crate) image_model: Option<&'a super::domain::AiModel>,
    pub user_message: &'a str,
    pub command_permission: super::chat::AgentCommandPermission,
    pub skills: Option<super::skills::Launch<'a>>,
    pub journal: Option<(&'a AgentJournal, &'a parking_lot::Mutex<Vec<AgentToolCall>>)>,
    pub blocking_slots: Arc<Semaphore>,
    pub project: Option<Arc<super::projects::ProjectRun>>,
    pub remote_project: Option<crate::modules::terminal_connections::RemoteProjectBinding>,
    pub(crate) memory: Option<&'a super::agent_memory::Memory>,
    pub mcp_manager: Option<crate::modules::mcp_plugins::AgentMcpManager>,
    pub mcp_session: Option<&'a crate::modules::mcp_plugins::AgentMcpSession>,
    pub prepared: Option<RuntimeWorker>,
    pub security_review: bool,
    pub plan_mode: bool,
    pub desktop_web_search: Option<&'a crate::modules::web_search::WebSearchService>,
    pub delegation_web_search: Option<&'a crate::modules::web_search::WebSearchService>,
}

#[cfg(all(test, windows))]
impl<'a> RuntimeLaunch<'a> {
    pub(crate) fn mcp_fixture(
        chat: (&'a super::chat::AiChatService, &'a super::chat::ActiveChatTask),
        blocking_slots: Arc<Semaphore>,
        mcp_session: &'a crate::modules::mcp_plugins::AgentMcpSession,
    ) -> Self {
        Self {
            network_slot: None,
            originals: Vec::new(),
            input_files: HashMap::new(),
            grants: HashMap::new(),
            ai: None,
            chat,
            image_model: None,
            call_targets: Vec::new(),
            user_message: "",
            command_permission: Default::default(),
            journal: None,
            skills: None,
            blocking_slots,
            project: None,
            remote_project: None,
            memory: None,
            mcp_manager: None,
            mcp_session: Some(mcp_session),
            prepared: None,
            security_review: false,
            plan_mode: false,
            desktop_web_search: None,
            delegation_web_search: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
enum ReviewFileRequest {
    List {
        directory: String,
        offset: usize,
        after: Option<String>,
    },
    Read {
        path: String,
        #[serde(rename = "startLine")]
        start_line: usize,
        #[serde(rename = "byteOffset")]
        byte_offset: Option<u64>,
    },
}

fn review_tool(name: &str) -> bool {
    matches!(name, "list_project_files" | "read_project_file")
}

fn mcp_tool_name(
    call: &AgentToolCall,
    session: &crate::modules::mcp_plugins::AgentMcpSession,
) -> Option<AgentMcpToolName> {
    let arguments;
    let target = if call.name == "selected_mcp" {
        arguments = serde_json::from_str::<serde_json::Value>(&call.arguments).ok()?;
        arguments.get("request")?.get("target")?.as_str()?
    } else {
        &call.name
    };
    let (service_name, tool_name) = session.tool_names(target)?;
    Some(AgentMcpToolName {
        service_name: service_name.into(),
        tool_name: tool_name.into(),
    })
}

fn parallel_read(name: &str) -> bool {
    review_tool(name)
        || matches!(
            name,
            "ls" | "read_file" | "glob" | "grep" | "read_evidence" | "search_web"
        )
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum SubagentRole {
    ContextReader,
    Researcher,
    Verifier,
    GeneralPurpose,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubagentAssignment {
    subagent_type: SubagentRole,
    description: String,
    name: Option<String>,
    summary: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum BranchScope {
    #[default]
    Main,
    Reader(SubagentRole),
    Fork,
}

impl BranchScope {
    fn inherits_tools(self) -> bool {
        !matches!(self, Self::Reader(_))
    }

    fn allows_child(self, name: &str, search: (bool, bool)) -> bool {
        match self {
            Self::Main => false,
            Self::Reader(role) => {
                matches!(
                    name,
                    "ls" | "glob" | "grep" | "read_file" | "read_evidence" | "skills"
                ) || (name == "search_web" && search.1 && role == SubagentRole::Researcher)
            }
            // A fork can use root capabilities, but can't publish into the parent,
            // start an unrelated job or act as the coordinator.
            Self::Fork => {
                !matches!(name, "task" | "background_task" | "render_ui")
                    && !coordination_tool(name)
                    && (name != "search_web" || search.0)
            }
        }
    }
}

fn coordination_tool(name: &str) -> bool {
    matches!(
        name,
        "spawn_agent"
            | "followup_task"
            | "send_message"
            | "interrupt_agent"
            | "list_agents"
            | "wait_agent"
    )
}

fn delegation_id(id: &str) -> bool {
    id.strip_prefix("subagent:")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

struct BranchRun {
    run_id: String,
    generation: u64,
    cancel: CancellationToken,
    scope: BranchScope,
    resources: Option<Box<ForkResources>>,
}

struct ForkResources {
    skills: Option<super::skills::Session>,
    sandbox: super::sandbox::Sandbox,
    #[cfg(windows)]
    shell_route: ShellRoute,
    repair_probes: super::agent_repair::Probes,
}

impl ForkResources {
    async fn close(&mut self) -> AppResult<()> {
        let jobs = match self.skills.as_mut() {
            Some(session) => session.close().await,
            None => Ok(()),
        };
        self.sandbox.close().await?;
        jobs
    }
}

struct ActiveCall {
    knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeReceipt>,
    scope: BranchScope,
    name: String,
    parent: Option<String>,
    subagent_role: Option<SubagentRole>,
    path: Option<String>,
    requests: usize,
    changes: Option<AgentChangeSummary>,
}

// The wait only determines when the model gets a handle. The command keeps its own deadline.
const COMMAND_BACKGROUND_YIELD: Duration = Duration::from_secs(10);

struct PromotedCommand {
    handle: String,
    call: String,
    name: String,
    arguments: serde_json::Value,
    token: CancellationToken,
    deadline: tokio::time::Instant,
    waiters: Vec<uuid::Uuid>,
    join: tokio::task::JoinHandle<(super::sandbox::Sandbox, AppResult<serde_json::Value>)>,
}

#[cfg(any(windows, test))]
#[derive(Default)]
enum ShellRoute {
    #[default]
    Wsl,
    Retry { call: String, command: String },
    GitBash(String),
    Native(String),
}

#[cfg(any(windows, test))]
impl ShellRoute {
    fn observe_wsl(&mut self, id: &str, args: &serde_json::Value, unavailable: bool) {
        let Some(command) = args["command"].as_str().filter(|_| unavailable) else {
            *self = Self::Wsl;
            return;
        };
        if let Self::Retry { call, command: previous } = self {
            if call == id {
                return;
            }
            if previous == command || args["retryOf"].as_str() == Some(call.as_str()) {
                *self = Self::GitBash(id.to_owned());
                return;
            }
        }
        *self = Self::Retry { call: id.to_owned(), command: command.to_owned() };
    }

    fn permits(&self, args: &serde_json::Value) -> bool {
        let id = args["fallbackOf"].as_str();
        match self {
            Self::GitBash(call) => args["runtime"] == "git-bash" && id == Some(call.as_str()),
            Self::Native(call) => matches!(
                args["runtime"].as_str(),
                Some("windows-cmd" | "windows-powershell" | "windows-pwsh")
            ) && id == Some(call.as_str()),
            _ => false,
        }
    }
}

#[cfg(windows)]
fn bash_unavailable(result: &AppResult<serde_json::Value>) -> bool {
    match result {
        Ok(value) => match value["error"].as_str() {
            Some(code) => value["notStarted"] == true && super::sandbox::wsl_unavailable(code),
            None => matches!(value["exitCode"].as_i64(), Some(126 | 127)),
        },
        Err(error) => super::sandbox::wsl_unavailable(error.code.as_str()),
    }
}

fn invalid_tool_order() -> AppErrorDto {
    AppErrorDto::new("ai.agent_protocol_error", "工具并发顺序无效")
}

fn child_error(error: AppErrorDto, scope: BranchScope, parent: &CancellationToken) -> AppErrorDto {
    if scope != BranchScope::Main && error.code == "ai.cancelled" && !parent.is_cancelled() {
        AppErrorDto::new("ai.agent_cancelled", "子智能体执行已中断")
    } else {
        error
    }
}

async fn claim_scope(journal: Option<&AgentJournal>, parent: &str) -> AppResult<BranchScope> {
    if !delegation_id(parent) {
        return Err(invalid_tool_order());
    }
    let (role, fork) = journal
        .ok_or_else(invalid_tool_order)?
        .subagent_lease(parent)
        .await?
        .ok_or_else(invalid_tool_order)?;
    let role = serde_json::from_value(serde_json::Value::String(role))
        .map_err(|_| invalid_tool_order())?;
    Ok(if fork {
        BranchScope::Fork
    } else {
        BranchScope::Reader(role)
    })
}

fn begin_tool(
    tools: &mut HashMap<String, ActiveCall>,
    call: &AgentToolCall,
    allow_delegation: bool,
    search: (bool, bool),
    limits: (u32, u32),
    lease: Option<BranchScope>,
) -> AppResult<()> {
    let parent = call.parent_call_id.as_deref();
    let subagent = call.name == "task";
    let control = coordination_tool(&call.name);
    let child_id = call.id.strip_prefix("context-reader:");
    let scope = match parent {
        Some(parent) => tools
            .get(parent)
            .and_then(|tool| tool.subagent_role)
            .map(BranchScope::Reader)
            .or(lease)
            .ok_or_else(invalid_tool_order)?,
        None => BranchScope::Main,
    };
    let valid = if subagent || control {
        let creates = subagent || matches!(call.name.as_str(), "spawn_agent" | "followup_task");
        allow_delegation
            && parent.is_none()
            && if creates {
                limits.1 != 0 && delegation_id(&call.id)
            } else {
                !call.id.trim().is_empty()
                    && child_id.is_none()
                    && !call.id.starts_with("subagent:")
            }
    } else if parent.is_some() {
        child_id.is_some_and(|id| uuid::Uuid::try_parse(id).is_ok())
            && scope.allows_child(&call.name, search)
    } else {
        child_id.is_none()
            && !call.id.starts_with("subagent:")
            && (call.name != "search_web" || search.0)
            && !tools.values().any(|tool| tool.subagent_role.is_some())
    };
    // A coordinator may be waiting on a branch whose next read still needs a slot.
    // Real I/O stays subject to the existing shared limits.
    let mut peers = tools.values().filter(|tool| {
        if control {
            coordination_tool(&tool.name)
        } else if subagent {
            tool.parent.is_none()
        } else {
            tool.subagent_role.is_none() && !coordination_tool(&tool.name)
        }
    });
    let auxiliary = |name: &str| matches!(name, "read_evidence" | "search_web");
    if !valid
        || (auxiliary(&call.name) && peers.clone().filter(|t| auxiliary(&t.name)).count() >= 2)
        || tools.contains_key(&call.id)
        || peers.clone().count() >= (if subagent { limits.1 } else { limits.0 }) as usize
        || peers.any(|tool| {
            if subagent {
                tool.subagent_role.is_none()
            } else {
                !parallel_read(&tool.name) || !parallel_read(&call.name)
            }
        })
    {
        return Err(invalid_tool_order());
    }
    let subagent_role = if subagent {
        let invalid_assignment =
            || AppErrorDto::new("ai.agent_tool_arguments_invalid", "子智能体委派参数无效");
        let assignment: SubagentAssignment =
            serde_json::from_str(&call.arguments).map_err(|_| invalid_assignment())?;
        if assignment.description.len() > 6000 {
            return Err(AppErrorDto::new(
                "ai.agent_tool_arguments_too_large",
                "子智能体任务说明超过 6000 字节",
            ));
        }
        if assignment.description.trim().is_empty()
            || assignment.name.is_some() != assignment.summary.is_some()
            || assignment.name.is_some_and(|name| name.trim().is_empty())
            || assignment
                .summary
                .is_some_and(|summary| summary.trim().is_empty())
        {
            return Err(invalid_assignment());
        }
        Some(assignment.subagent_type)
    } else {
        None
    };
    let path = serde_json::from_str::<serde_json::Value>(&call.arguments)
        .ok()
        .and_then(|args| {
            let path = match call.name.as_str() {
                "read_file" | "write_file" | "edit_file" => {
                    args["file_path"].as_str().or(args["path"].as_str())
                }
                _ => args["file_path"].as_str(),
            };
            path.map(str::to_owned)
        });
    tools.insert(
        call.id.clone(),
        ActiveCall {
            knowledge: None,
            scope,
            name: call.name.clone(),
            parent: call.parent_call_id.clone(),
            subagent_role,
            path,
            requests: 0,
            changes: None,
        },
    );
    Ok(())
}

fn finish_tool(tools: &mut HashMap<String, ActiveCall>, call: &mut AgentToolCall) -> AppResult<()> {
    if (coordination_tool(&call.name)
        || call.parent_call_id.is_some()
        || call.id.starts_with("context-reader:")
        || call.id.starts_with("subagent:"))
        && (!tools
            .get(&call.id)
            .is_some_and(|tool| tool.name == call.name && tool.parent == call.parent_call_id)
            || (call.name == "task"
                && tools
                    .values()
                    .any(|tool| tool.parent.as_deref() == Some(call.id.as_str()))))
    {
        return Err(invalid_tool_order());
    }
    call.change_summary = tools.remove(&call.id).and_then(|tool| tool.changes);
    Ok(())
}

fn plan_tool(name: &str) -> bool {
    matches!(
        name,
        "ls" | "read_file"
            | "glob"
            | "grep"
            | "read_evidence"
            | "read_thread_reference"
            | "extract_archive"
            | "ask_user_question"
    )
}

async fn send_sandbox_reply(
    input: &mut tokio::process::ChildStdin,
    id: uuid::Uuid,
    result: AppResult<serde_json::Value>,
) -> AppResult<()> {
    let (output, is_error) = match result {
        Ok(serde_json::Value::String(text)) => (text, false),
        Ok(value) => (value.to_string(), false),
        Err(e)
            if matches!(
                e.code.as_str(),
                "ai.cancelled"
                    | "app.shutting_down"
                    | "ai.agent_task_mismatch"
                    | "ai.agent_storage_limit"
                    | "ai.chat_write_failed"
            ) =>
        {
            return Err(e);
        }
        Err(e) => (format!("{}: {}", e.code, e.message), true),
    };
    let (output, is_error) = if output.len() > MAX_TOOL_RESULT_BYTES {
        (
            "ai.agent_tool_result_too_large: Narrow the query or read smaller ranges.".into(),
            true,
        )
    } else {
        (output, is_error)
    };
    let mut frame =
        serde_json::json!({"sandboxResult":{"id":id,"output":output,"isError":is_error}})
            .to_string();
    frame.push('\n');
    input
        .write_all(frame.as_bytes())
        .await
        .app_error("ai.agent_process_lost", "文件沙盒回执发送失败")
}

// Keep large persisted replies out of the worker's 224 MiB heap. This is a
// routing threshold only. The journal retains the full confirmed receipt.
pub(super) async fn archive_large_mcp_reply(
    store: &AgentJournal,
    slots: Arc<Semaphore>,
    call: &str,
    output: String,
) -> AppResult<String> {
    let content = super::projects::blocking(slots, move || {
        let mut value = serde_json::Value::String(output);
        super::agent_trace::redact_credentials(&mut value, 0);
        match value {
            serde_json::Value::String(text) => Ok(text),
            _ => Err(invalid_tool_order()),
        }
    })
    .await?;
    store
        .storage(StorageRequest::PutEvidence {
            call: call.to_owned(),
            content,
        })
        .await?;
    let args = serde_json::json!({"source": store.task, "call": call, "offset": 0, "limit": 2048});
    Ok(format!(
        "Full MCP result saved. Read pages with read_evidence {args}"
    ))
}

async fn send_storage_reply(
    input: &mut tokio::process::ChildStdin,
    receipt: serde_json::Value,
) -> AppResult<()> {
    let mut response = serde_json::to_vec(&serde_json::json!({"storageResult":receipt}))
        .app_error("ai.agent_protocol_error", "无法编码宿主存储回执")?;
    response.push(b'\n');
    input
        .write_all(&response)
        .await
        .app_error("ai.agent_process_lost", "宿主存储回执发送前 Agent 已断开")
}

async fn review_files(
    scope: &super::sandbox::Scope<'_>,
    name: &str,
    arguments: serde_json::Value,
) -> AppResult<serde_json::Value> {
    let invalid = || {
        AppErrorDto::new(
            "ai.agent_tool_arguments_invalid",
            "代码安全审查工具参数无效",
        )
    };
    let request = serde_json::from_value(arguments).map_err(|_| invalid())?;
    let project = scope.project.cloned().ok_or_else(|| {
        AppErrorDto::new(
            "ai.security_review_project_required",
            "当前会话未绑定操作目录",
        )
    })?;
    let cancellation = scope.cancellation.clone();
    let list = name == "list_project_files";
    let read = name == "read_project_file";
    super::projects::blocking(scope.slots.clone(), move || {
        if cancellation.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
        }
        match request {
            ReviewFileRequest::List { directory, offset, after } if list => {
                project.review_directory(&directory, offset, after.as_deref(), &cancellation)
            }
            ReviewFileRequest::Read { path, start_line, byte_offset } if read => {
                project.review_file(&path, start_line, byte_offset, &cancellation)
            }
            _ => Err(invalid()),
        }
    })
    .await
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
        mut network_slot,
        originals,
        input_files,
        grants,
        ai,
        chat,
        image_model,
        call_targets,
        user_message,
        command_permission,
        journal,
        skills: skill_launch,
        blocking_slots,
        project,
        remote_project,
        memory,
        mcp_session,
        mut mcp_manager,
        prepared,
        security_review,
        plan_mode,
        desktop_web_search,
        delegation_web_search,
    } = launch;
    let params = chat.1.agent_settings.host_parameters()?;
    let page_review = chat
        .1
        .team_run
        .as_ref()
        .and_then(|t| t.page_review.as_ref());
    if page_review.is_some()
        && (!plan_mode || security_review || remote_project.is_some() || project.is_none())
    {
        return Err(invalid_tool_order());
    }
    let render_ui = chat.1.agent_settings.render_ui_enabled && !security_review && !plan_mode;
    let image_chat = image_model.map(|model| (chat.0, chat.1, model));
    let calls = journal.map(|(_, calls)| calls);
    let journal = journal.map(|(store, _)| store);
    let started = std::time::Instant::now();
    let execution_id = uuid::Uuid::new_v4();
    tracing::info!(target: "ai_agent::diagnostics", %execution_id, "Agent runtime starting");
    if cancellation.is_cancelled() {
        if let Some(mut worker) = prepared {
            worker.stop().await?;
        }
        return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
    }
    let mut worker = match prepared {
        Some(worker) => worker,
        None => {
            let scope = project
                .as_ref()
                .map(|run| (run.directory(), run.temp_directory()));
            RuntimeWorker::spawn(scope, false, blocking_slots.clone()).await?
        }
    };
    let mut sandbox = super::sandbox::Sandbox::default();
    #[cfg(windows)]
    let mut shell_route = ShellRoute::default();
    let environment = chat.1.agent_settings.shell_environment();
    let full_access = command_permission == super::chat::AgentCommandPermission::FullAccess
        && !security_review && !plan_mode && remote_project.is_none();
    if let Some(team) = &chat.1.team_run
        && project.is_some()
        && remote_project.is_none()
    {
        sandbox.offer_team_candidates(team.candidate_runs.clone());
        if !plan_mode && !security_review {
            sandbox.stage_team_project();
        }
    }
    sandbox.set_drive_access(full_access);
    sandbox.set_originals(originals);
    sandbox.set_environment(environment.clone());
    sandbox.set_command_timeouts(params);
    let mut skill_session: Option<super::skills::Session> = None;
    let mut branch_runs = HashMap::<String, BranchRun>::new();
    #[cfg(all(test, windows))]
    if let (Some(project), Some(store)) = (&project, journal)
        && let Some(trial) = super::t08_faults::Trial::at(project.directory())
    {
        trial
            .seed(
                &mut sandbox,
                &super::sandbox::Scope {
                    project: Some(project),
                    store,
                    slots: blocking_slots.clone(),
                    cancellation,
                },
            )
            .await?;
    }
    let mut pending_team_read = None;
    let mut provider_calls = super::chat_activity::ProviderCalls::default();
    let mut last_context = None;
    let mut reported_memory =
        calls.is_some_and(|calls| calls.lock().iter().any(|call| call.name == "read_memory"));
    let mut repair_probes = super::agent_repair::Probes::default();
    let mut active_tools = HashMap::<String, ActiveCall>::new();
    let mut completed_evidence = HashSet::new();
    let mut reads = tokio::task::JoinSet::new();
    // The frame reader may be waiting for a checkpoint transaction while a
    // background read owns the only connection. Poll them independently.
    let mut evidence_reads = tokio::task::JoinSet::new();
    let mut branch_waits = tokio::task::JoinSet::new();
    let mut jobs = tokio::task::JoinSet::new();
    let mut running_jobs = HashMap::<String, CancellationToken>::new();
    let mut promoted = None::<PromotedCommand>;
    let mut generation = None;
    let mut question_calls = if chat.1.resume && params.max_question_batches != 0 {
        match journal {
            Some(store) => store.clarification_calls().await?.into_iter().collect::<HashSet<_>>(),
            None => HashSet::new(),
        }
    } else {
        HashSet::new()
    };
    let child = &mut worker.child;
    let managing = std::sync::atomic::AtomicBool::new(false);
    let work = async {
        if let Some(store) = journal
            && chat.1.resume
        {
            sandbox.restore_saved(store, blocking_slots.clone()).await?;
        }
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
            .app_error("ai.agent_process_lost", "Agent 在启动时断开")?;
        configuration.clear();
        if *control.borrow_and_update() {
            input
                .write_all(b"{\"paused\":true}\n")
                .await
                .app_error("ai.agent_process_lost", "Agent 在暂停前断开")?;
        }
        let mut reader = BufReader::new(output);
        // On resume, seed local text from the persisted message so tool events emitted before
        // TextSnapshot cannot overwrite saved reply content with an empty string.
        let mut text = if chat.1.resume {
            chat.1.text.lock().clone()
        } else {
            String::new()
        };
        let mut received_bytes = 0_usize;
        let mut trace_parts = String::new();
        let mut next_trace_part = 0_u32;
        let mut failed_step: Option<AppErrorDto> = None;
        let mut limited_step = None;
        let mut mcp_request_ids = std::collections::HashSet::new();
        let mut wait = ProtocolWait {
            model_timeout: Some(Duration::from_secs(params.model_timeout_s.into())),
            ..Default::default()
        };
        let mut idle_window = wait.window();
        let mut idle = tokio::time::Instant::now() + idle_window;
        let mut line = Vec::new();
        loop {
            let waiting_until = promoted.as_ref().map_or(idle, |command| idle.max(command.deadline));
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消")),
                changed = control.changed() => {
                    if changed.is_err() { return Err(AppErrorDto::new("ai.cancelled", "Agent 控制通道已关闭")); }
                    let paused = *control.borrow_and_update();
                    input.write_all(if paused { b"{\"paused\":true}\n" } else { b"{\"paused\":false}\n" }).await
                         .app_error("ai.agent_process_lost", "Agent 控制通道已断开")?;
                    idle = tokio::time::Instant::now() + idle_window;
                    continue;
                }
                _ = tokio::time::sleep_until(waiting_until), if !*control.borrow() => {
                    tracing::warn!(target: "ai_agent::diagnostics", timeout_kind = "protocol_idle",
                        limit_seconds = idle_window.as_secs(), "Agent timed out");
                    return Err(AppErrorDto::new("ai.agent_process_lost", "Agent 运行时长时间无响应"));
                }
                finished = async {
                    match &mut promoted {
                        Some(command) => (&mut command.join).await,
                        None => std::future::pending().await,
                    }
                } => {
                    let command = promoted.take().ok_or_else(invalid_tool_order)?;
                    let (returned, result) = finished.map_err(|_| invalid_tool_order())?;
                    sandbox = returned;
                    #[cfg(windows)]
                    if command.name == "execute" {
                        shell_route.observe_wsl(&command.call, &command.arguments, bash_unavailable(&result));
                    }
                    if command.name == "execute" && memory.is_some() && let Ok(value) = &result {
                        repair_probes.observe(&command.call, &command.arguments, value);
                    }
                    let store = journal.ok_or_else(invalid_tool_order)?;
                    if let Ok(value) = &result
                        && let Some(summary) = value.pointer("/receipt/changeSummary")
                        && let Ok(summary) = serde_json::from_value(summary.clone())
                    {
                        // A diff opens on its original mutation receipt, not the later collect call.
                        if let Some(active) = active_tools.get_mut(&command.call) {
                            active.changes = Some(summary);
                        } else if let Some(calls) = calls {
                            let original = calls.lock().iter().find(|call| call.id == command.call).cloned();
                            if let Some(mut original) = original {
                                original.change_summary = Some(summary);
                                on_event(AgentEvent::Tool { call: original, step: None })?;
                                let snapshot = serde_json::to_string(&*calls.lock())
                                    .app_error("ai.chat_write_failed", "无法编码工具记录")?;
                                store.persist_tools(snapshot, &text).await?;
                            }
                        }
                    }
                    let context = super::background::Context {
                        store, epoch: generation.ok_or_else(invalid_tool_order)?, params,
                        user: user_message, search: delegation_web_search, project: project.as_ref(),
                        write_allowed: false,
                    };
                    let value = context.finish_host_command(&command.handle, result).await?;
                    for id in command.waiters {
                        send_storage_reply(&mut input, serde_json::json!({"id":id,"value":value})).await?;
                    }
                    idle = tokio::time::Instant::now() + idle_window;
                    continue;
                }
                Some(joined) = branch_waits.join_next(), if !branch_waits.is_empty() => {
                    let reply = joined.map_err(|_| invalid_tool_order())?;
                    send_storage_reply(&mut input, reply).await?;
                    idle = tokio::time::Instant::now() + idle_window;
                    continue;
                }
                Some(joined) = jobs.join_next(), if !jobs.is_empty()=>{
                    let (key,reply)=joined.map_err(|_|invalid_tool_order())?;
                    running_jobs.remove(&key);
                    send_storage_reply(&mut input,reply).await?;
                    continue;
                }
                Some(joined) = evidence_reads.join_next(), if !evidence_reads.is_empty() => {
                    let reply=joined.map_err(|_|invalid_tool_order())?;
                    send_storage_reply(&mut input, reply).await?;
                    continue;
                }
                Some(joined) = reads.join_next(), if !reads.is_empty() => {
                    let (id, result) = joined.map_err(|_| invalid_tool_order())?;
                    send_sandbox_reply(&mut input, id, result).await?;
                    continue;
                }
                result = reader.read_until(b'\n', &mut line) => result.app_error("ai.agent_process_lost", "Agent 输出通道已断开")?,
            };
            received_bytes = received_bytes.saturating_add(line.len());
            let event = decode_worker_event(&line, journal.is_some(), received_bytes)?;
            idle = tokio::time::Instant::now() + idle_window;
            line.clear();
            let event = if let AgentEvent::ModelTracePart { part, last, text } = event {
                if part == 0 {
                    trace_parts.clear();
                    next_trace_part = 0;
                }
                if part != next_trace_part {
                    trace_parts.clear();
                    next_trace_part = 0;
                    tracing::warn!(target: "ai_agent::diagnostics", "Discarded invalid model trace segment");
                    continue;
                }
                trace_parts.push_str(&text);
                next_trace_part += 1;
                if !last {
                    continue;
                }
                let reassembled = serde_json::from_str(&trace_parts);
                trace_parts = String::new();
                next_trace_part = 0;
                let Ok(event @ AgentEvent::ModelTrace { .. }) = reassembled else {
                    tracing::warn!(target: "ai_agent::diagnostics", "Discarded invalid reassembled model trace");
                    continue;
                };
                event
            } else {
                event
            };
            match event {
                AgentEvent::OAuthAccess { id, key } => {
                    let (provider, service) = grants.get(&key).ok_or_else(|| {
                        AppErrorDto::new("ai.oauth_invalid", "此授权不属于当前任务")
                    })?;
                    let token = ai
                        .ok_or_else(|| AppErrorDto::new("ai.oauth_invalid", "授权服务不可用"))?
                        .agent_access(provider, *service)
                        .await?;
                    send_storage_reply(
                        &mut input,
                        serde_json::json!({"id":id,"value":token.as_str()}),
                    )
                    .await?;
                }
                AgentEvent::InputChunk { id, key, offset } => {
                    // Only already-authorized data in this model turn is addressable.
                    let data = input_files
                        .get(&key)
                        .and_then(|file| file.get(offset..))
                        .filter(|tail| !tail.is_empty())
                        .ok_or_else(|| {
                            AppErrorDto::new("ai.attachment_not_found", "本轮附件引用已失效")
                        })?;
                    let chunk = &data[..data.len().min(1024 * 1024)];
                    send_storage_reply(&mut input, serde_json::json!({"id":id,"value":chunk}))
                        .await?;
                }
                AgentEvent::GeneratedImage {
                    id,
                    data,
                    request_id,
                } => {
                    let (chat, active, model) = image_chat.ok_or_else(|| {
                        AppErrorDto::new("ai.agent_tool_not_allowed", "本轮未启用生图工具")
                    })?;
                    if id.is_empty() || id.len() > 128 {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "生图结果标识无效",
                        ));
                    }
                    let saved = chat
                        .store_generated_image(
                            active,
                            super::service::AiImageGenerationResult {
                                model: model.clone(),
                                data_base64: data,
                            },
                            false,
                            Some(&id),
                        )
                        .await;
                    if let Some(request_id) = request_id {
                        let receipt = match saved {
                            Ok(_) => serde_json::json!({"id":request_id,"value":true}),
                            Err(error)
                                if !matches!(
                                    error.code.as_str(),
                                    "ai.cancelled" | "app.shutting_down"
                                ) =>
                            {
                                tracing::warn!(target: "ai_agent::diagnostics", error_code = %error.code,
                                    "Agent image was not saved");
                                serde_json::json!({"id":request_id,"error":"ai.agent_image_unavailable"})
                            }
                            Err(error) => return Err(error),
                        };
                        send_storage_reply(&mut input, receipt).await?;
                    } else {
                        saved?;
                    }
                }
                AgentEvent::TeamRead {
                    proof,
                    started_at_ms,
                } => {
                    if journal.is_some()
                        && !cancellation.is_cancelled()
                        && let Some(team) = &chat.1.team_run
                    {
                        let id = uuid::Uuid::new_v4().to_string();
                        if team.confirm_read(&proof, &id) {
                            pending_team_read = Some((started_at_ms, proof, id));
                        }
                    }
                }
                AgentEvent::ModelCall { report } => {
                    tracing::info!(target: "ai_agent::diagnostics", %execution_id, step = report.step,
                        first_token_ms = report.first_token_ms,
                        first_reasoning_ms = report.first_reasoning_ms,
                        first_tool_name_ms = report.first_tool_name_ms,
                        first_tool_args_ms = report.first_tool_args_ms,
                        duration_ms = report.duration_ms, "Agent model stream timing");
                    if let (Some(store), Some(target)) = (journal, call_targets.get(report.slot)) {
                        let read_id = pending_team_read
                            .take_if(|(start, proof, _)| report.confirms_team_read(*start, proof));
                        let mut call = target.agent_call(report);
                        if let Some((_, _, id)) = read_id {
                            call.id = id.clone();
                            call.request_id = Some(id);
                        }
                        call.agent_task_id = Some(store.task.clone());
                        if let Err(error) = chat.0.record_call(chat.1, call).await {
                            tracing::warn!(code = %error.code, "agent usage log unavailable");
                        }
                    }
                }
                AgentEvent::ProviderActivity {
                    id,
                    name,
                    status,
                    search,
                } => {
                    if let Some(call) = provider_calls.record(&id, &name, status, search) {
                        on_event(AgentEvent::Tool { call, step: None })?;
                    }
                }
                AgentEvent::Tool { ref call, .. }
                    if security_review && !review_tool(&call.name) =>
                {
                    return Err(AppErrorDto::new(
                        "ai.agent_tool_not_allowed",
                        "代码安全审查只开放项目目录和源码读取",
                    ));
                }
                AgentEvent::Tool { ref call, .. }
                    if plan_mode
                        && !plan_tool(&call.name)
                        && !(page_review.is_some()
                            && call.name == "web_preview"
                            && call.parent_call_id.is_none()) =>
                {
                    return Err(AppErrorDto::new(
                        "ai.agent_tool_not_allowed",
                        "计划模式只允许只读调查和澄清问题",
                    ));
                }
                AgentEvent::Tool { ref call, .. }
                    if call.name == "render_ui" && (!render_ui || call.parent_call_id.is_some()) =>
                {
                    return Err(invalid_tool_order());
                }
                AgentEvent::Storage { id, request } => {
                    let store = journal.ok_or_else(|| {
                        AppErrorDto::new("ai.agent_protocol_error", "本轮无检查点存储")
                    })?;
                    if let StorageRequest::Subagent {
                        ref action,
                        ref data,
                    } = request
                    {
                        if security_review || plan_mode || chat.0.is_team_host() {
                            return Err(invalid_tool_order());
                        }
                        let control_name = match action.as_str() {
                            "spawn" => Some("spawn_agent"),
                            "followup" => Some("followup_task"),
                            "send" => Some("send_message"),
                            "interrupt" => Some("interrupt_agent"),
                            _ => None,
                        };
                        if let Some(name) = control_name {
                            let key = data["operationId"]
                                .as_str()
                                .ok_or_else(invalid_tool_order)?;
                            let active = active_tools
                                .get_mut(key)
                                .filter(|c| c.name == name && c.parent.is_none() && c.requests == 0)
                                .ok_or_else(invalid_tool_order)?;
                            if matches!(action.as_str(), "spawn" | "followup")
                                && data["parentCallId"] != key
                            {
                                return Err(invalid_tool_order());
                            }
                            active.requests += 1;
                        }
                        let disabled = params.max_subagents == 0
                            && matches!(action.as_str(), "spawn" | "followup" | "claim");
                        // One subscriber per executing branch and one for the coordinator.
                        // Long-polling on the frame reader would starve the very settle
                        // or interrupt request needed to wake it.
                        let subscribe = action == "wait";
                        let claim = if action == "claim" {
                            let parent = data["parentCallId"]
                                .as_str()
                                .filter(|s| delegation_id(s))
                                .ok_or_else(invalid_tool_order)?;
                            if !branch_runs.contains_key(parent)
                                && branch_runs.len() + running_jobs.len()
                                    >= params.max_parallel_subagents as usize
                            {
                                send_storage_reply(
                                    &mut input,
                                    serde_json::json!({"id":id,"value":{"error":"busy"}}),
                                )
                                .await?;
                                continue;
                            }
                            Some(parent.to_owned())
                        } else {
                            None
                        };
                        let settle = if action == "settle" {
                            let run = data["runId"].as_str().ok_or_else(invalid_tool_order)?;
                            // A branch cannot relinquish its scope while a tool still uses it.
                            if active_tools.values().any(|call| {
                                call.parent
                                    .as_ref()
                                    .and_then(|id| branch_runs.get(id))
                                    .is_some_and(|branch| branch.run_id == run)
                            }) {
                                return Err(invalid_tool_order());
                            }
                            // An interrupt is not terminal until its own shell and Skill jobs
                            // have exited. Check the lease before signalling a recycled run.
                            if data["state"] == "interrupted"
                                && let Some(branch) = branch_runs.values_mut().find(|branch| {
                                    branch.run_id == run && data["generation"] == branch.generation
                                })
                            {
                                branch.cancel.cancel();
                                if let Some(resources) = &mut branch.resources {
                                    managing.store(true, std::sync::atomic::Ordering::Release);
                                    let closed = resources.close().await;
                                    managing.store(false, std::sync::atomic::Ordering::Release);
                                    closed?;
                                    branch.resources = None;
                                }
                            }
                            Some(run.to_owned())
                        } else {
                            None
                        };
                        let cancellation_targets = if subscribe {
                            branch_runs
                                .values()
                                .map(|run| (run.run_id.clone(), run.cancel.clone()))
                                .collect::<HashMap<_, _>>()
                        } else {
                            HashMap::new()
                        };
                        let store = store.clone();
                        let exchange = async move {
                            let value = if disabled {
                                serde_json::json!({"error":"ai.agent_tool_not_allowed"})
                            } else {
                                match store.storage(request).await {
                                    Ok(commit) => commit.reply,
                                    Err(error) => serde_json::json!({"error":error.code}),
                                }
                            };
                            if let Some(items) = value["items"].as_array() {
                                for item in items {
                                    if item["state"] == "cancelling"
                                        && let Some(token) = item["runId"]
                                            .as_str()
                                            .and_then(|run| cancellation_targets.get(run))
                                    {
                                        token.cancel();
                                    }
                                }
                            }
                            serde_json::json!({"id":id,"value":value})
                        };
                        if subscribe {
                            if branch_waits.len() > params.max_parallel_subagents as usize {
                                send_storage_reply(&mut input, serde_json::json!({"id":id,"value":{"error":"ai.agent_tool_busy"}})).await?;
                            } else {
                                branch_waits.spawn(exchange);
                            }
                        } else {
                            let mut reply = exchange.await;
                            let value = &mut reply["value"];
                            if let Some(parent) = claim
                                && value["state"] == "running"
                            {
                                let run_id =
                                    value["runId"].as_str().ok_or_else(invalid_tool_order)?;
                                let generation = value["generation"]
                                    .as_u64()
                                    .ok_or_else(invalid_tool_order)?;
                                let role = serde_json::from_value(value["role"].clone())
                                    .map_err(|_| invalid_tool_order())?;
                                let scope = if value["context"]["mode"] == "fork" {
                                    BranchScope::Fork
                                } else {
                                    BranchScope::Reader(role)
                                };
                                let entry =
                                    branch_runs.entry(parent).or_insert_with(|| BranchRun {
                                        run_id: run_id.to_owned(),
                                        generation,
                                        scope,
                                        cancel: cancellation.child_token(),
                                        resources: (scope == BranchScope::Fork).then(|| {
                                            Box::new(ForkResources {
                                                skills: None,
                                                sandbox: sandbox.fork(),
                                                #[cfg(windows)]
                                                shell_route: ShellRoute::default(),
                                                repair_probes: super::agent_repair::Probes::default(
                                                ),
                                            })
                                        }),
                                    });
                                if entry.run_id != run_id
                                    || entry.scope != scope
                                    || entry.generation != generation
                                {
                                    return Err(invalid_tool_order());
                                }
                                if let Some(resources) = &mut entry.resources
                                    && let Some(session) = skill_session.as_ref()
                                    && resources.skills.is_none()
                                {
                                    let scope = super::sandbox::Scope {
                                        project: project.as_ref(),
                                        store: journal.ok_or_else(invalid_tool_order)?,
                                        slots: blocking_slots.clone(),
                                        cancellation: &entry.cancel,
                                    };
                                    match session.fork(&scope, value).await {
                                        Ok((fork, activations)) => {
                                            resources.skills = Some(fork);
                                            value["branchActivations"] = activations;
                                        }
                                        Err(_) => {
                                            value["branchSkillError"] =
                                                serde_json::json!("ai.agent_skill_start_failed");
                                        }
                                    }
                                }
                            }
                            if let Some(run) = settle
                                && matches!(
                                    value["state"].as_str(),
                                    Some("succeeded" | "failed" | "interrupted")
                                )
                                && let Some(parent) = branch_runs
                                    .iter()
                                    .find(|(_, f)| f.run_id == run)
                                    .map(|(id, _)| id.clone())
                                && let Some(mut branch) = branch_runs.remove(&parent)
                            {
                                branch.cancel.cancel();
                                if let Some(ref mut fork) = branch.resources {
                                    fork.close().await?;
                                }
                            }
                            send_storage_reply(&mut input, reply).await?;
                        }
                        continue;
                    }
                    if let StorageRequest::PublishSurface { call, surface } = request {
                        use super::agent_reply_ui::{AgentReplySurface, BasicSurface};
                        use sha2::{Digest, Sha256};

                        let result: AppResult<String> = async {
                            active_tools.get_mut(&call)
                                .filter(|tool| render_ui && tool.name == "render_ui"
                                    && tool.parent.is_none() && tool.requests == 0)
                                .ok_or_else(invalid_tool_order)?.requests += 1;
                            let surface_id = format!("view-{:x}", Sha256::digest(format!("{}
{call}", store.task)));
                            let surface = BasicSurface::admit(surface, surface_id.clone())?;
                            let (text, text_offset_utf16, tool_count) = chat.1.reply_surface_position();
                            let reply_surfaces = store.persist_reply_surface(
                                AgentReplySurface { surface, text_offset_utf16, tool_count },
                                &text,
                            ).await?;
                            on_event(AgentEvent::ReplySurfaceSnapshot { reply_surfaces })?;
                            Ok(surface_id)
                        }.await;
                        let value = match result {
                            Ok(surface_id) => serde_json::json!({ "surfaceId": surface_id }),
                            Err(error) => serde_json::json!({ "code": error.code, "message": error.message }),
                        };
                        send_storage_reply(&mut input, serde_json::json!({"id": id, "value": value})).await?;
                        continue;
                    }
                    if let StorageRequest::Background {
                        action,
                        active,
                        handle,
                        data,
                    } = request
                    {
                        if security_review || plan_mode || params.max_subagents == 0 {
                            return Err(invalid_tool_order());
                        }
                        let parent = active.as_deref().unwrap_or_default();
                        if matches!(action.as_str(), "start" | "collect" | "cancel") {
                            let call = active_tools
                                .get_mut(parent)
                                .filter(|c| {
                                    c.name == "background_task"
                                        && c.parent.is_none()
                                        && c.requests == 0
                                })
                                .ok_or_else(invalid_tool_order)?;
                            call.requests += 1;
                        }
                        let epoch = match generation {
                            Some(g) => g,
                            None => {
                                let g = store.generation().await?;
                                generation = Some(g);
                                g
                            }
                        };
                        let write_allowed = command_permission == super::chat::AgentCommandPermission::FullAccess;
                        let context = super::background::Context {
                            store,
                            epoch,
                            params,
                            user: user_message,
                            search: delegation_web_search,
                            project: project.as_ref(),
                            write_allowed,
                        };
                        let key = handle.unwrap_or_default();
                        if action == "awaitCommand" || action == "cancel"
                            && promoted.as_ref().is_some_and(|command| command.handle == key)
                        {
                            if let Some(command) = promoted.as_mut().filter(|command| command.handle == key) {
                                if action == "cancel" {
                                    command.token.cancel();
                                }
                                // One internal await and one model cancellation can own replies.
                                if command.waiters.len() >= 2 {
                                    send_storage_reply(&mut input, serde_json::json!({"id":id,"error":"ai.agent_tool_busy"})).await?;
                                } else {
                                    command.waiters.push(id);
                                }
                            } else {
                                let result = match store.job(&key).await {
                                    Ok(job) => context.recover_host_command(&key, job).await,
                                    Err(error) => Err(error),
                                };
                                let reply = match result {
                                    Ok(value) => serde_json::json!({"id":id,"value":value}),
                                    Err(error) => serde_json::json!({"id":id,"error":error.code}),
                                };
                                send_storage_reply(&mut input, reply).await?;
                            }
                            continue;
                        }
                        if action == "execute" {
                            if running_jobs.contains_key(&key)
                                || running_jobs.len() + branch_runs.len()
                                    >= params.max_parallel_subagents as usize
                            {
                                return Err(invalid_tool_order());
                            }
                            let token = cancellation.child_token();
                            running_jobs.insert(key.clone(), token.clone());
                            idle_window = idle_window.max(Duration::from_secs(
                                u64::from(params.dependency_timeout_s).max(360) + 15,
                            ));
                            let slots = blocking_slots.clone();
                            let owner = store.clone();
                            let user = user_message.to_owned();
                            let search = delegation_web_search.cloned();
                            let job_project = project.clone();
                            jobs.spawn(async move {
                                let context = super::background::Context {
                                    store: &owner,
                                    epoch,
                                    params,
                                    user: &user,
                                    search: search.as_ref(),
                                    project: job_project.as_ref(),
                                    write_allowed,
                                };
                                let reply = match context.execute(&key, token, slots, data).await {
                                    Ok(value) => serde_json::json!({"id":id,"value":super::background::public_job(value)}),
                                    Err(error) => {
                                        serde_json::json!({"id":id,"error":error.code})
                                    }
                                };
                                (key, reply)
                            });
                            continue;
                        }
                        if action == "cancel"
                            && let Some(token) = running_jobs.get(&key)
                        {
                            token.cancel();
                        }
                        let result = if action == "report" {
                            if promoted.is_some() && store.job(&key).await?.pointer("/spec/verify").is_some_and(|verify| verify.is_string()) {
                                Err(AppErrorDto::new("ai.task_writeback_conflict", "后台命令仍持有项目快照，请先收取命令再发布文件"))
                            } else {
                                context.report(&key, data, &mut sandbox, blocking_slots.clone(), cancellation).await
                            }
                        } else {
                            context.action(&action, parent, &key, data).await
                        };
                        let reply = match result {
                            Ok(value) => serde_json::json!({"id":id,"value":super::background::public_job(value)}),
                            Err(error) => serde_json::json!({"id":id,"error":error.code}),
                        };
                        send_storage_reply(&mut input, reply).await?;
                        continue;
                    }
                    if let StorageRequest::ReadEvidence {
                        target: Some(_),
                        active,
                        ..
                    } = &request
                    {
                        let tool = active
                            .as_ref()
                            .and_then(|key| active_tools.get_mut(key))
                            .filter(|tool| tool.name == "read_evidence" && tool.requests == 0)
                            .ok_or_else(invalid_tool_order)?;
                        tool.requests += 1;
                        if evidence_reads.len() >= params.max_parallel_reads.min(2) as usize {
                            return Err(invalid_tool_order());
                        }
                        let store = store.clone();
                        evidence_reads.spawn(async move {
                            match store.storage(request).await {
                                Ok(c) => serde_json::json!({"id":id,"value":c.reply}),
                                Err(e) => serde_json::json!({"id":id,"error":e.code}),
                            }
                        });
                        continue;
                    }
                    let optional_error = match &request {
                        StorageRequest::PutEvidence { .. }
                        | StorageRequest::ReadEvidence { .. } => {
                            Some("ai.agent_evidence_unavailable")
                        }
                        StorageRequest::MemorySnapshot | StorageRequest::MemoryRead { .. } | StorageRequest::MemorySearch { .. } => {
                            Some("ai.agent_memory_unavailable")
                        }
                        _ => None,
                    };
                    let saved: AppResult<_> = async {
                    let mut archive = None;
                    let request = match request {
                        StorageRequest::PutEvidence { call, .. } => {
                            let unavailable = || {
                                AppErrorDto::new(
                                    "ai.agent_protocol_error",
                                    "证据不属于刚完成的工具",
                                )
                            };
                            if !completed_evidence.remove(&call) {
                                return Err(unavailable());
                            }
                            let (name, output) = calls
                                .and_then(|calls| {
                                    let calls = calls.lock();
                                    let item = calls.iter().find(|c| c.id == call)?;
                                    Some((item.name.clone(), item.output.clone()?))
                                })
                                .ok_or_else(unavailable)?;
                            let content =
                                super::projects::blocking(blocking_slots.clone(), move || {
                                    let text = if name == "read_file"
                                        && let Ok(blocks) =
                                            serde_json::from_str::<Vec<serde_json::Value>>(&output)
                                    {
                                        blocks
                                            .iter()
                                            .map(|b| {
                                                b["text"].as_str().filter(|_| b["type"] == "text")
                                            })
                                            .collect::<Option<Vec<_>>>()
                                            .ok_or_else(unavailable)?
                                            .join("\n")
                                    } else {
                                        output
                                    };
                                    let mut value = serde_json::Value::String(text);
                                    super::agent_trace::redact_credentials(&mut value, 0);
                                    match value {
                                        serde_json::Value::String(s) => Ok(s),
                                        _ => Err(unavailable()),
                                    }
                                })
                                .await?;
                            archive = Some((call.clone(), content.clone()));
                            StorageRequest::PutEvidence { call, content }
                        }
                        StorageRequest::ReadEvidence { .. }
                            if !active_tools
                                .values()
                                .any(|call| call.name == "read_evidence") =>
                        {
                            return Err(AppErrorDto::new(
                                "ai.agent_protocol_error",
                                "分页请求不属于当前工具",
                            ));
                        }
                        other => other,
                    };
                    let committed = if matches!(request, StorageRequest::MemorySnapshot | StorageRequest::DirectoryRules
                        | StorageRequest::MemoryRead { .. } | StorageRequest::MemorySearch { .. }) {
                        store.verify_owner(true).await?;
                        let memory = memory.cloned().ok_or_else(|| {
                            AppErrorDto::new("ai.agent_protocol_error", "本轮无记忆范围")
                        })?;
                        let view = if matches!(request, StorageRequest::DirectoryRules) {
                            let (_, rules) = super::projects::blocking(blocking_slots.clone(), move || {
                                Ok(memory.snapshot_with_rules(false))
                            }).await?;
                            serde_json::Value::String(rules)
                        } else {
                            let (scope, enabled) = chat.0.agent_memory_scope(chat.1).await?;
                            let files = chat.0.memory_files();
                            match request {
                                StorageRequest::MemorySearch { query, offset } => {
                                    if !enabled || query.trim().is_empty() || query.len() > 4096 {
                                        return Err(super::memory::invalid());
                                    }
                                    let entries = files.search(&scope, &query);
                                    let matches: Vec<_> = entries.iter().skip(offset).take(12).map(|entry| {
                                        serde_json::json!({"path":format!("/memory/{}.md", entry.id), "line":1,
                                            "text":format!("{} · {}",entry.category.name(),entry.topic)})
                                    }).collect();
                                    let next = offset.saturating_add(matches.len());
                                    serde_json::json!({"matches":matches,"truncated":next<entries.len(),"nextPath":(next<entries.len()).then(|| format!("/memory/{next}"))})
                                }
                                StorageRequest::MemoryRead { id } => serde_json::json!(
                                    if enabled { files.detail(&scope, &id) } else { None }),
                                _ => {
                                    let snapshot = files.snapshot(&scope, enabled);
                                    if !snapshot.text.is_empty() && !reported_memory {
                                        reported_memory = true;
                                        on_event(AgentEvent::Tool {
                                            step: None,
                                            call: AgentToolCall::activity("read_memory", AgentToolStatus::Completed),
                                        })?;
                                    }
                                    serde_json::json!(snapshot)
                                }
                            }
                        };
                        crate::infrastructure::ai_agent_repository::StorageCommit { reply: view, todos: None }
                    } else {
                        store.storage(request).await?
                    };
                    if let Some((call, content)) = archive {
                        let dir = store.archive_directory()?;
                        let task = store.task.clone();
                        super::projects::blocking(blocking_slots.clone(), move || {
                            crate::infrastructure::ai_agent_repository::context_files::evidence_file(&dir,&task,&call,content).map(drop)
                        }).await?;
                    }
                    Ok(committed)
                    }.await;
                    let reply = match saved {
                        Ok(committed) => {
                            if let Some(todos) = committed.todos {
                                on_event(AgentEvent::TodoSnapshot {
                                    todos: serde_json::json!(todos),
                                })?;
                            }
                            serde_json::json!({"id":id,"value":committed.reply})
                        }
                        Err(error)
                            if optional_error.is_some()
                                && !matches!(
                                    error.code.as_str(),
                                    "ai.cancelled"
                                        | "app.shutting_down"
                                        | "ai.agent_task_mismatch"
                                        | "ai.agent_protocol_error"
                                ) =>
                        {
                            tracing::warn!(target: "ai_agent::diagnostics", error_code = %error.code,
                                "Optional Agent context storage unavailable");
                            serde_json::json!({"id":id,"error":optional_error})
                        }
                        Err(error) => return Err(error),
                    };
                    send_storage_reply(&mut input, reply).await?;
                }
                AgentEvent::Reconnecting { attempt } if attempt > 5 => {
                    return Err(AppErrorDto::new(
                        "ai.agent_protocol_error",
                        "重连次数超出上限",
                    ));
                }
                AgentEvent::Reconnecting { attempt } => {
                    wait.reconnect(attempt);
                    idle_window = wait.window();
                    idle = tokio::time::Instant::now() + idle_window;
                    on_event(AgentEvent::Reconnecting { attempt })?;
                }
                event @ AgentEvent::ContextCompressed { .. } => on_event(event)?,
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
                    output_policy,
                    input_tokens,
                    output_tokens,
                    tool_name,
                    queue_ms,
                    parent_call_id,
                } => {
                    let http_status = http_status.filter(|status| (100..=599).contains(status));
                    let exception_kind = diagnostic_exception_kind(&exception_kind);
                    let mut code = error_code
                        .as_deref()
                        .map(|code| step_error(code, &stage, step, http_status, exception_kind));
                    if matches!(stage, DiagnosticStage::Model) && parent_call_id.is_none() {
                        if matches!(outcome, DiagnosticOutcome::Failed) {
                            if let Some(previous) = limited_step.take()
                                && http_status == Some(400)
                                && let Some(error) = code.as_mut()
                            {
                                error.message = format!(
                                    "第 {previous} 次调用遇到限流（HTTP 429）。重试后{}",
                                    error.message
                                );
                            }
                            if http_status == Some(429) {
                                limited_step = Some(step);
                            }
                        } else if matches!(outcome, DiagnosticOutcome::Completed) {
                            limited_step = None;
                        }
                    }
                    match outcome {
                        DiagnosticOutcome::Failed
                            if failed_step.is_none()
                                || !matches!(stage, DiagnosticStage::Runtime) =>
                        {
                            failed_step.clone_from(&code);
                        }
                        DiagnosticOutcome::Started | DiagnosticOutcome::Completed => {
                            failed_step = None
                        }
                        _ => {}
                    }
                    let parent = parent_call_id.as_deref().filter(|v| {
                        v.strip_prefix("subagent:").is_some_and(|s| {
                            s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    });
                    tracing::info!(target: "ai_agent::diagnostics", ?stage, ?outcome, step,
                        %execution_id, relative_ms=started.elapsed().as_millis() as u64, queue_ms, parent,
                        elapsed_ms, error_code = code.as_ref().map(|error| error.code.as_str()),
                        exception_kind, http_status, input_tokens, output_tokens,
                        output_limit = output_policy.as_ref().and_then(|p| p.limit),
                        output_source = ?output_policy.as_ref().map(|p| &p.source),
                        output_reason = ?output_policy.as_ref().and_then(|p| p.reason.as_ref()),
                        output_recovery = ?output_policy.as_ref().and_then(|p| p.recovery.as_ref()),
                        "Agent runtime step");
                    let summary = matches!(stage, DiagnosticStage::Model)
                        && tool_name.as_deref() == Some("context_summary");
                    if matches!(stage, DiagnosticStage::Model) {
                        wait.model(step, &outcome)?;
                        idle_window = wait.window();
                        idle = tokio::time::Instant::now() + idle_window;
                    }
                    if let Some(store) = journal
                        && matches!(stage, DiagnosticStage::Model)
                        && !matches!(outcome, DiagnosticOutcome::Started)
                    {
                        store
                            .model_usage(
                                step,
                                summary,
                                matches!(outcome, DiagnosticOutcome::Completed),
                                input_tokens,
                                output_tokens,
                            )
                            .await?;
                    }
                    let tool_name = tool_name.filter(|name| {
                        summary
                            || name == "task"
                            || coordination_tool(name) && !security_review && !plan_mode
                            || name == "background_task"
                                && params.max_subagents > 0
                                && !plan_mode
                                && !security_review
                            || name == "ask_user_question"
                            || name == "manage_mcp" && mcp_manager.is_some()
                            || name == "current_datetime"
                            || name == "create_scheduled_task"
                            || name == "read_evidence"
                            || name == "read_thread_reference" && !security_review
                            || name == "knowledge_search" && chat.1.knowledge.is_some()
                            || name == "search_web" && (desktop_web_search.is_some() || delegation_web_search.is_some())
                            || name == "extract_archive" && !security_review
                            || name == "render_ui" && render_ui
                            || name == "skills" && skill_launch.is_some()
                            || name == "project_git"
                                && project.is_some()
                                && !plan_mode
                                && !security_review
                            || name == "write_todos"
                            || super::sandbox::native(name)
                            || security_review && review_tool(name)
                            || mcp_session
                                .is_some_and(|s| s.tools().iter().any(|tool| tool.name == *name))
                    });
                    on_event(AgentEvent::Diagnostic {
                        stage,
                        outcome,
                        step,
                        elapsed_ms,
                        error_code: code.map(|e| e.code),
                        exception_kind: exception_kind.into(),
                        http_status,
                        output_policy,
                        input_tokens,
                        output_tokens,
                        tool_name,
                        queue_ms,
                        parent_call_id,
                    })?;
                }
                AgentEvent::QuestionRequest {
                    id,
                    call_id,
                    questions,
                } => {
                    if security_review
                        || !active_tools
                            .get(&call_id)
                            .is_some_and(|call| call.name == "ask_user_question")
                    {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "提问不属于当前工具调用",
                        ));
                    }
                    let question_cancel = active_tools
                        .get(&call_id)
                        .and_then(|call| call.parent.as_ref())
                        .and_then(|parent| branch_runs.get(parent))
                        .map_or(cancellation, |run| &run.cancel);
                    use sha2::{Digest, Sha256};
                    let operation = format!("clarification-{:x}", Sha256::digest(call_id.as_bytes()));
                    let (output, is_error) = if params.max_question_batches != 0
                        && question_calls.len() >= params.max_question_batches as usize
                        && !question_calls.contains(&operation)
                    {
                        (
                            "Question budget reached. Continue using available information."
                                .to_string(),
                            true,
                        )
                    } else {
                        let wait = match params.question_timeout_s {
                            0 if chat.1.scheduled.is_some() => Some(Duration::from_secs(360)),
                            0 => None,
                            seconds => Some(Duration::from_secs(seconds.into())),
                        };
                        let question_data = serde_json::json!({ "questions": &questions });
                        match QuestionSession::with_timeout(id.to_string(), questions, wait) {
                            Ok(session) => {
                                let saved = if let Some(store) = journal {
                                    match store.begin_operation(&operation, "sandbox.clarification", &question_data).await {
                                        Ok(value) => value,
                                        // Showing the same unanswered question again has no external side effect.
                                        Err(error) if error.code == "ai.agent_operation_uncertain" => None,
                                        Err(error) => return Err(error),
                                    }
                                } else {
                                    None
                                };
                                if params.max_question_batches != 0 {
                                    question_calls.insert(operation.clone());
                                }
                                if let Some(receipt) = saved {
                                    receipt
                                } else {
                                    let session = Arc::new(if let Some(store) = journal {
                                        session.restore_clarification(store, &operation).await?
                                    } else {
                                        session
                                    });
                                    let visible = session.snapshot().is_some();
                                    let parked = visible && ai.is_some() && active_tools.len() == 1
                                        && running_jobs.is_empty() && reads.is_empty()
                                        && network_slot.take().is_some();
                                    if visible {
                                        on_event(AgentEvent::QuestionPanel(Some(session.clone())))?;
                                    }
                                    let answers = tokio::select! {
                                        biased;
                                        _ = question_cancel.cancelled() => None,
                                        answers = session.result() => Some(answers),
                                    };
                                    on_event(AgentEvent::QuestionPanel(None))?;
                                    let response = match answers {
                                        Some(answers) => (answers.to_string(), false),
                                        None if !cancellation.is_cancelled() => {
                                            ("ai.agent_cancelled".to_owned(), true)
                                        }
                                        None => {
                                            return Err(AppErrorDto::new(
                                                "ai.cancelled",
                                                "AI 请求已取消",
                                            ));
                                        }
                                    };
                                    if let Some(store) = journal {
                                        store
                                            .finish_operation(&operation, &response.0, response.1)
                                            .await?;
                                    }
                                    if parked && let Some(service) = ai {
                                        network_slot = Some(service.acquire_agent_slot(cancellation, params.slot_timeout_s).await?);
                                    }
                                    response
                                }
                            }
                            Err(error) => (
                                format!(
                                    "{}: {}。请使用当前提问工具的字段重新组织必要的问题",
                                    error.code, error.message
                                ),
                                true,
                            ),
                        }
                    };
                    let mut response = serde_json::json!({"questionResult": {"id":id,"output":output,"isError":is_error}}).to_string();
                    response.push('\n');
                    input
                        .write_all(response.as_bytes())
                        .await
                        .app_error("ai.agent_process_lost", "无法发送提问结果")?;
                    idle = tokio::time::Instant::now() + idle_window;
                }
                AgentEvent::SandboxRequest {
                    call_id,
                    id,
                    name,
                    mut arguments,
                } => {
                    if name == "skills" && call_id == "@skills" {
                        let launch = skill_launch
                            .as_ref()
                            .filter(|_| !security_review && !plan_mode)
                            .ok_or_else(|| {
                                AppErrorDto::new(
                                    "ai.agent_tool_not_allowed",
                                    "当前模式无法加载 Skill",
                                )
                            })?;
                        if arguments != serde_json::json!({"action":"startup"})
                            || skill_session.is_some()
                        {
                            return Err(AppErrorDto::new(
                                "ai.agent_protocol_error",
                                "Skill 初始化请求无效",
                            ));
                        }
                        let store = journal.ok_or_else(|| {
                            AppErrorDto::new("ai.agent_checkpoint_invalid", "Skill 需要任务存储")
                        })?;
                        let scope = super::sandbox::Scope {
                            project: project.as_ref(),
                            store,
                            slots: blocking_slots.clone(),
                            cancellation,
                        };
                        let mut available = [
                            "ls",
                            "read_file",
                            "glob",
                            "grep",
                            "skills",
                            "current_datetime",
                            "read_evidence",
                            "ask_user_question",
                            "write_todos",
                        ]
                        .into_iter()
                        .map(str::to_owned)
                        .collect::<std::collections::BTreeSet<_>>();
                        if project.as_ref().is_none_or(|project| project.writable()) {
                            available.extend(
                                ["write_file", "edit_file", "execute", "run_script"]
                                    .into_iter()
                                    .map(str::to_owned),
                            );
                            if project.is_some() {
                                available.insert("project_edit".into());
                            }
                        }
                        if mcp_manager.is_some() {
                            available.insert("manage_mcp".into());
                        }
                        if let Some(mcp) = mcp_session {
                            available.extend(mcp.tools().iter().map(|tool| tool.name.clone()));
                        }
                        let result = super::skills::Session::start(
                            &scope,
                            launch.user_message,
                            launch.resume,
                            params.max_active_skills as usize,
                            launch.allowed_ids.clone(),
                            available,
                        )
                        .await;
                        let result = result.and_then(|(session, value)| {
                            if !launch.resume
                                && let Some(skill_id) = value["explicit"]["id"].as_str()
                            {
                                let mut call =
                                    AgentToolCall::activity("skills", AgentToolStatus::Completed);
                                call.arguments = serde_json::json!({
                                    "request": {"action": "activate", "id": skill_id}
                                })
                                .to_string();
                                on_event(AgentEvent::Tool { call, step: None })?;
                            }
                            skill_session = Some(session);
                            Ok(value)
                        });
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    let active = active_tools
                        .get_mut(&call_id)
                        .filter(|call| call.name == name);
                    let Some(active) = active else {
                        return Err(AppErrorDto::new(
                            "ai.agent_protocol_error",
                            "文件沙盒请求不属于正在执行的工具",
                        ));
                    };
                    let branch = active
                        .parent
                        .as_ref()
                        .and_then(|parent| branch_runs.get_mut(parent));
                    let (mut fork, branch_cancel) = if let Some(branch) = branch {
                        let parent = active.parent.as_ref().ok_or_else(invalid_tool_order)?;
                        if branch.cancel.is_cancelled()
                            || claim_scope(journal, parent).await.ok() != Some(active.scope)
                        {
                            send_sandbox_reply(
                                &mut input,
                                id,
                                Err(AppErrorDto::new(
                                    "ai.agent_cancelled",
                                    "子智能体已停止或授权已失效",
                                )),
                            )
                            .await?;
                            continue;
                        }
                        (branch.resources.as_deref_mut(), branch.cancel.clone())
                    } else {
                        (None, cancellation.clone())
                    };
                    if active.requests >= 128 {
                        send_sandbox_reply(
                            &mut input,
                            id,
                            Err(AppErrorDto::new(
                                "ai.agent_tool_request_limit",
                                "该工具已达到宿主请求次数上限，请缩小操作范围或继续独立步骤",
                            )),
                        )
                        .await?;
                        continue;
                    }
                    active.requests += 1;
                    if name == "lookup_mcp" {
                        let result = active
                            .scope
                            .inherits_tools()
                            .then_some(())
                            .and_then(|_| arguments.as_object().filter(|args| args.len() == 1))
                            .and_then(|args| args.get("tool"))
                            .and_then(serde_json::Value::as_str);
                        let result = match (result, mcp_session) {
                            (Some(alias), Some(session)) => session.tool_schema(alias).await,
                            _ => Err(AppErrorDto::new(
                                "mcp_plugin.tool_not_allowed",
                                "本轮未授权读取该 MCP 工具定义",
                            )),
                        };
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    if name == "extract_archive" {
                        if security_review || !active.scope.inherits_tools() || active.requests != 1
                        {
                            return Err(invalid_tool_order());
                        }
                        let result = chat.0.extract_archive(chat.1, arguments).await;
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    if name == "read_thread_reference" {
                        let result = if security_review
                            || !active.scope.inherits_tools()
                            || active.requests != 1
                        {
                            Err(invalid_tool_order())
                        } else {
                            chat.0.read_thread_reference(chat.1, arguments).await
                        };
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    if plan_mode
                        && !(page_review.is_some()
                            && name == "web_preview"
                            && arguments["operation"] == "check")
                        && !(parallel_read(&name)
                            && matches!(arguments["operation"].as_str(), Some("run" | "download")))
                    {
                        send_sandbox_reply(
                            &mut input,
                            id,
                            Err(AppErrorDto::new(
                                "ai.agent_tool_not_allowed",
                                "计划模式只开放项目目录的只读文件工具",
                            )),
                        )
                        .await?;
                        continue;
                    }
                    if name == "web_preview" {
                        let result = if security_review
                            || !active.scope.inherits_tools()
                            || active.requests != 1
                            || journal.is_none()
                        {
                            Err(invalid_tool_order())
                        } else if arguments["operation"] == "check" {
                            if promoted.is_some() || fork.is_some() && sandbox.has_candidates() {
                                Err(AppErrorDto::new(
                                    "ai.agent_tool_busy",
                                    "工作快照尚未就绪，请先收取后台任务或完成父任务的验证",
                                ))
                            } else {
                                let scope = super::sandbox::Scope {
                                    project: project.as_ref(),
                                    store: journal.ok_or_else(invalid_tool_order)?,
                                    slots: blocking_slots.clone(),
                                    cancellation: &branch_cancel,
                                };
                                let target = fork
                                    .as_deref_mut()
                                    .map(|f| &mut f.sandbox)
                                    .unwrap_or(&mut sandbox);
                                managing.store(true, std::sync::atomic::Ordering::Release);
                                let reply = Box::pin(target.check_page(
                                    &scope,
                                    &call_id,
                                    arguments,
                                    page_review,
                                ))
                                .await;
                                managing.store(false, std::sync::atomic::Ordering::Release);
                                idle = tokio::time::Instant::now() + idle_window;
                                reply
                                    .map_err(|error| child_error(error, active.scope, cancellation))
                            }
                        } else {
                            match serde_json::from_value(arguments) {
                                Ok(super::web_preview::PreviewRequest::Open { .. }) if sandbox.is_staging() => {
                                    Err(AppErrorDto::new(
                                        "ai.web_preview_file_invalid", "请先验证并写回项目文件，再打开网页预览",
                                    ))
                                }
                                Ok(request) => chat.0.web_preview(chat.1, project.as_ref(), request).await,
                                Err(_) => Err(AppErrorDto::new(
                                    "ai.agent_tool_arguments_invalid", "网页预览参数无效",
                                )),
                            }
                        };
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    if name == "create_scheduled_task" {
                        let result = if security_review
                            || plan_mode
                            || !active.scope.inherits_tools()
                            || active.requests != 1
                        {
                            Err(AppErrorDto::new(
                                "ai.agent_tool_not_allowed",
                                "当前工具无权创建定时任务",
                            ))
                        } else {
                            chat.0
                                .schedule_tool(
                                    ai.ok_or_else(invalid_tool_order)?,
                                    chat.1,
                                    &call_id,
                                    arguments,
                                )
                                .await
                        };
                        send_sandbox_reply(&mut input, id, result).await?;
                        continue;
                    }
                    if name == "knowledge_search" {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Lookup { query: String }
                        if active.scope != BranchScope::Main || active.requests != 1
                            || chat.1.knowledge.is_none() || security_review || plan_mode
                        {
                            return Err(invalid_tool_order());
                        }
                        let Ok(Lookup { query }) = serde_json::from_value(arguments) else {
                            send_sandbox_reply(&mut input, id, Err(AppErrorDto::new(
                                "ai.agent_tool_arguments_invalid", "知识库检索只接收查询文本",
                            ))).await?;
                            continue;
                        };
                        if query.trim().is_empty() {
                            send_sandbox_reply(&mut input, id, Err(AppErrorDto::new(
                                "ai.agent_tool_arguments_invalid", "检索内容不能为空",
                            ))).await?;
                            continue;
                        }
                        let (mut receipt, mut output) = chat.0.knowledge_tool(chat.1, query.trim()).await?;
                        if output.as_ref().is_ok_and(|text| text.len() > MAX_TOOL_RESULT_BYTES) {
                            let error = AppErrorDto::new("ai.agent_tool_result_too_large",
                                "检索结果超过工具传输预算，请缩小检索范围");
                            receipt.warnings.push(error.message.clone());
                            receipt.evidence_count = Some(0);
                            for hit in &mut receipt.hits { hit.citation = None; }
                            output = Err(error);
                        }
                        active.knowledge = Some(receipt);
                        send_sandbox_reply(&mut input, id, output.map(serde_json::Value::String)).await?;
                        continue;
                    }
                    if name == "search_web" {
                        let main = active.scope.inherits_tools();
                        let search = if active.name != "search_web" || active.requests != 1
                            || security_review || plan_mode
                        {
                            None
                        } else if main {
                            desktop_web_search
                        } else {
                            delegation_web_search
                        };
                        let Some(search) = search.cloned() else {
                            send_sandbox_reply(
                                &mut input,
                                id,
                                Err(AppErrorDto::new(
                                    "ai.agent_tool_not_allowed",
                                    "本轮未授权联网搜索",
                                )),
                            )
                            .await?;
                            continue;
                        };
                        if reads.len() >= params.max_parallel_reads as usize {
                            return Err(invalid_tool_order());
                        }
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Query {
                            query: String,
                            start: Option<u32>,
                        }
                        let Some(Query { query, start }) =
                            serde_json::from_value(arguments)
                                .ok()
                                .filter(|input: &Query| {
                                    !input.query.trim().is_empty()
                                        && input.query.chars().count() <= 400
                                        && (!main || input.start.is_none())
                                })
                        else {
                            send_sandbox_reply(
                                &mut input,
                                id,
                                Err(AppErrorDto::new(
                                    "ai.agent_tool_arguments_invalid",
                                    "搜索内容无效",
                                )),
                            )
                            .await?;
                            continue;
                        };
                        if main {
                            reads.spawn(async move {
                                let result = search.search_with_sources(&query).await
                                    .and_then(|output| serde_json::to_value(output).map_err(|_| {
                                        AppErrorDto::new("web_search.invalid_result", "无法读取联网搜索结果")
                                    }));
                                (id, result)
                            });
                            continue;
                        }
                        let journal = journal.cloned();
                        reads.spawn(async move {
                            let result = match tokio::time::timeout(Duration::from_secs(params.search_timeout_s.into()), search.research_page(&query, params.search_results, params.search_timeout_s, start)).await {
                                Ok(Ok((results, next))) => {
                                    let page_size = params.search_results as usize;
                                    let page_full = results.len() >= page_size;
                                    let budget = params.search_snippet_chars as usize;
                                    let previews = results.iter().take(page_size).map(|item| {
                                        let end = item.snippet.char_indices().nth(budget)
                                            .map_or(item.snippet.len(), |(end, _)| end);
                                        serde_json::json!({
                                            "url":item.url, "title":item.title, "publishedAt":item.published_at,
                                            "snippet":&item.snippet[..end], "snippetTruncated":end < item.snippet.len(),
                                        })
                                    }).collect::<Vec<_>>();
                                    let mut reference = None;
                                    if (results.len() > previews.len() || previews.iter().any(|item| item["snippetTruncated"] == true))
                                        && let Some(store) = journal
                                    {
                                        let mut evidence = serde_json::json!(results);
                                        super::agent_trace::redact_credentials(&mut evidence, 0);
                                        let call = format!("search-{}", uuid::Uuid::new_v4());
                                        if store.storage(StorageRequest::PutEvidence {
                                            call: call.clone(), content: evidence.to_string(),
                                        }).await.is_ok() {
                                            reference = Some(serde_json::json!({"source":store.task,"call":call,"offset":0,"limit":2048}));
                                        }
                                    }
                                    Ok(serde_json::json!({
                                        "results": previews, "providerPageFull": page_full, "nextStart": next,
                                        "read_evidence": reference,
                                        "coverage": if next.is_some() {
                                            "Continue with the same query and start=nextStart. Read evidence for withheld rows on this page."
                                        } else if page_full {
                                            "This is one provider result page. Refine or split the query for additional coverage."
                                        } else {
                                            "The provider may omit sources beyond the returned results."
                                        },
                                    }))
                                }
                                Ok(Err(error)) => Err(error),
                                Err(_) => Err(AppErrorDto::new("ai.agent_timeout", "调研搜索超时")),
                            };
                            (id, result)
                        });
                        continue;
                    }
                    if remote_project.is_some()
                        && matches!(
                            name.as_str(),
                            "execute" | "run_script" | "write_file" | "edit_file"
                                | "ls" | "glob" | "grep" | "read_file" | "read_batch"
                        )
                    {
                        send_sandbox_reply(&mut input, id, Err(AppErrorDto::new(
                            "ai.agent_tool_not_allowed", "远程项目的命令和文件操作需通过 ssh_bash",
                        ))).await?;
                        continue;
                    }
                    if name == "ssh_bash" {
                        let result = if security_review
                            || plan_mode
                            || !active.scope.inherits_tools()
                            || active.requests != 1
                        {
                            Err(invalid_tool_order())
                        } else if let (Some(binding), Some(store)) = (&remote_project, journal) {
                            let _publication = chat.0.team_effect(chat.1, false).await?;
                            managing.store(true, std::sync::atomic::Ordering::Release);
                            let result = Box::pin(super::ssh_project::dispatch(
                                chat.0.terminal_connections()?,
                                binding,
                                store,
                                &call_id,
                                arguments,
                                command_permission,
                                params.project_command_timeout_s,
                                &branch_cancel,
                                &mut on_event,
                            ))
                            .await;
                            managing.store(false, std::sync::atomic::Ordering::Release);
                            idle = tokio::time::Instant::now() + idle_window;
                            result
                        } else {
                            Err(AppErrorDto::new("ai.agent_tool_not_allowed", "本轮没有授权的远程项目"))
                        };
                        send_sandbox_reply(
                            &mut input,
                            id,
                            result.map_err(|error| child_error(error, active.scope, cancellation)),
                        )
                        .await?;
                        continue;
                    }
                    let scope = super::sandbox::Scope {
                        project: project.as_ref(),
                        store: journal.ok_or_else(|| {
                            AppErrorDto::new("ai.agent_checkpoint_invalid", "文件沙盒需要任务存储")
                        })?,
                        slots: blocking_slots.clone(),
                        cancellation,
                    };
                    if fork.is_some() && sandbox.has_candidates() {
                        send_sandbox_reply(
                            &mut input,
                            id,
                            Err(AppErrorDto::new(
                                "ai.task_writeback_conflict",
                                "父任务有未确认的候选修改，请先完成验证或处理冲突",
                            )),
                        )
                        .await?;
                        continue;
                    }
                    if name == "read_batch" || parallel_read(&name) {
                        let batch = name == "read_batch";
                        if batch
                            && (!active.scope.inherits_tools()
                                || security_review
                                || plan_mode
                                || active.requests != 1)
                        {
                            return Err(invalid_tool_order());
                        }
                        if reads.len() >= params.max_parallel_reads as usize {
                            return Err(AppErrorDto::new(
                                "ai.agent_protocol_error",
                                "只读并发超过上限",
                            ));
                        }
                        let sandbox = fork
                            .as_deref_mut()
                            .map(|f| &mut f.sandbox)
                            .unwrap_or(&mut sandbox);
                        let context_only = matches!(
                            arguments["operation"].as_str(),
                            Some("contextRead" | "contextGrep")
                        );
                        let view = if batch {
                            sandbox.read_view(&scope, None).await
                        } else if security_review || context_only {
                            Ok(super::sandbox::Sandbox::default())
                        } else {
                            let path = active.path.as_deref().filter(|path| {
                                promoted.is_none() || path.starts_with("/upfiles/") || path.starts_with("/inputs/images/") || path.starts_with("/screenshots/")
                            });
                            sandbox.read_view(&scope, path).await
                        };
                        let access = active.scope;
                        let project = scope.project.cloned();
                        let store = scope.store.clone();
                        let slots = scope.slots;
                        let parent = cancellation.clone();
                        reads.spawn(async move {
                            let scope = super::sandbox::Scope {
                                project: project.as_ref(),
                                store: &store,
                                slots,
                                cancellation: &branch_cancel,
                            };
                            let result = match view {
                                Err(error) => Err(error),
                                Ok(view) if batch => {
                                    view.batch(
                                        &scope,
                                        arguments,
                                        params.max_parallel_reads as usize,
                                    )
                                    .await
                                }
                                Ok(_) if security_review => {
                                    review_files(&scope, &name, arguments).await
                                }
                                Ok(mut view) => view.call(&scope, &name, &call_id, arguments).await,
                            };
                            (
                                id,
                                result.map_err(|error| child_error(error, access, &parent)),
                            )
                        });
                        continue;
                    }
                    if let Some(command) = &promoted {
                        send_sandbox_reply(&mut input, id, Err(AppErrorDto::new(
                            "ai.agent_tool_busy",
                            format!("后台命令仍持有工作快照，请先收取 {} 或推进独立步骤", command.handle),
                        ))).await?;
                        continue;
                    }
                    let auto_background = arguments.as_object_mut().and_then(|map| map.remove("autoBackground"))
                        .is_some_and(|value| value == true)
                        && matches!(name.as_str(), "execute" | "run_script")
                        && arguments["operation"] == "run"
                        && active.parent.is_none() && !security_review && !plan_mode
                        && params.max_subagents != 0 && !sandbox.is_staging();
                    let fresh;
                    let scope = if scope.store.has_team_priors()
                        && matches!(name.as_str(), "execute" | "run_script" | "project_edit")
                    {
                        managing.store(true, std::sync::atomic::Ordering::Release);
                        let decision = Box::pin(super::sandbox::team_command_retry(
                            scope.store, &name, &call_id, &arguments, &branch_cancel, &mut on_event,
                        )).await;
                        managing.store(false, std::sync::atomic::Ordering::Release);
                        idle = tokio::time::Instant::now() + idle_window;
                        match decision {
                            Ok(Some(journal)) => {
                                fresh = journal;
                                super::sandbox::Scope { store: &fresh, ..scope }
                            }
                            Ok(None) => scope,
                            Err(error) => {
                                send_sandbox_reply(&mut input, id, Err(error)).await?;
                                continue;
                            }
                        }
                    } else {
                        scope
                    };
                    #[cfg(windows)]
                    let attempted_bash = name == "execute" && arguments["operation"] == "run";
                    if auto_background {
                        if let Some(job) = scope.store.host_command_job(&call_id).await? {
                            send_sandbox_reply(&mut input, id, Ok(serde_json::json!({
                                "backgroundHandle":job["handle"],"timeoutMs":job["spec"]["timeoutMs"],
                            }))).await?;
                            continue;
                        }
                        let timeout_ms = match super::sandbox::command_timeout(
                            arguments["timeoutMs"].as_u64(),
                            u64::from(if project.is_some() { params.project_command_timeout_s }
                                else { params.sandbox_command_timeout_s }) * 1000,
                        ) {
                            Ok(timeout) => timeout,
                            Err(error) => {
                                send_sandbox_reply(&mut input, id, Err(error)).await?;
                                continue;
                            }
                        };
                        if let Some(path) = &active.path {
                            sandbox.materialize(&scope, path).await?;
                        }
                        sandbox.initialize(&scope).await?;
                        let mut owner = std::mem::take(&mut sandbox);
                        let command_yield = Arc::new(super::sandbox::CommandYield::default());
                        owner.set_command_yield(Some(command_yield.clone()));
                        let store = scope.store.clone();
                        let job_project = project.clone();
                        let slots = blocking_slots.clone();
                        let token = cancellation.child_token();
                        let running_token = token.clone();
                        let command_call = call_id.clone();
                        let command_name = name.clone();
                        let command_args = arguments.clone();
                        let mut run = Box::pin(async move {
                            let scope = super::sandbox::Scope {
                                project: job_project.as_ref(), store: &store, slots, cancellation: &running_token,
                            };
                            let result = tokio::select! {
                                biased;
                                _ = running_token.cancelled() => {
                                    owner.close().await.and(Err(AppErrorDto::new("ai.cancelled", "后台命令已取消")))
                                },
                                result = owner.call(&scope, &command_name, &command_call, command_args) => result,
                            };
                            owner.set_command_yield(None);
                            (owner, result)
                        });
                        managing.store(true, std::sync::atomic::Ordering::Release);
                        let immediate = if arguments["commandClass"] == "long" {
                            None
                        } else {
                            tokio::time::timeout(COMMAND_BACKGROUND_YIELD, &mut run).await.ok()
                        };
                        let registration = if immediate.is_none() && command_yield.to_background() {
                            let registered = async {
                                let epoch = scope.store.generation().await?;
                                let job = scope.store.register_job(&call_id, &serde_json::json!({
                                    "kind":"hostCommand","call":call_id,"timeoutMs":timeout_ms,
                                }), params.max_subagents, epoch).await?;
                                let handle = job["handle"].as_str().ok_or_else(invalid_tool_order)?.to_owned();
                                Ok::<_, AppErrorDto>((epoch, handle, job["state"] == "accepted"))
                            }.await;
                            match registered {
                                Ok(value) => Some(value),
                                Err(error) => {
                                    // The process may already be running. Do not drop or restart it.
                                    tracing::warn!(code = %error.code, "Unable to register a background command; keeping its original wait");
                                    command_yield.keep_foreground();
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        let Some((epoch, handle, accepted)) = registration else {
                            let (returned, result) = match immediate {
                                Some(result) => result,
                                None => run.await,
                            };
                            sandbox = returned;
                            managing.store(false, std::sync::atomic::Ordering::Release);
                            #[cfg(windows)]
                            if attempted_bash {
                                shell_route.observe_wsl(&call_id, &arguments, bash_unavailable(&result));
                            }
                            if let Ok(value) = &result {
                                if name == "execute" && memory.is_some() {
                                    repair_probes.observe(&call_id, &arguments, value);
                                }
                                active.changes = value.pointer("/receipt/changeSummary")
                                    .and_then(|summary| serde_json::from_value(summary.clone()).ok());
                            }
                            send_sandbox_reply(&mut input, id, result).await?;
                            continue;
                        };
                        generation = Some(epoch);
                        if accepted {
                            promoted = Some(PromotedCommand {
                                handle: handle.clone(), call: call_id, name, arguments, token,
                                deadline: tokio::time::Instant::now() + Duration::from_millis(timeout_ms + 35_000),
                                waiters: Vec::new(), join: tokio::spawn(run),
                            });
                        } else {
                            // The single command lane cannot legitimately create
                            // a second job with the same tool call identity.
                            token.cancel();
                            let (returned, _) = run.await;
                            sandbox = returned;
                        }
                        managing.store(false, std::sync::atomic::Ordering::Release);
                        send_sandbox_reply(&mut input, id, Ok(serde_json::json!({
                            "backgroundHandle":handle,"timeoutMs":timeout_ms,
                        }))).await?;
                        continue;
                    }
                    #[cfg(windows)]
                    let mut shell_route = &mut shell_route;
                    let scope = super::sandbox::Scope {
                        cancellation: &branch_cancel,
                        ..scope
                    };
                    let (sandbox, skill_session, repair_probes) = match fork {
                        Some(branch) => {
                            #[cfg(windows)]
                            {
                                shell_route = &mut branch.shell_route;
                            }
                            (
                                &mut branch.sandbox,
                                &mut branch.skills,
                                &mut branch.repair_probes,
                            )
                        }
                        None => (&mut sandbox, &mut skill_session, &mut repair_probes),
                    };
                    let result = async {
                        if name == "skills" {
                            let launch = skill_launch
                                .as_ref()
                                .filter(|_| !security_review && !plan_mode)
                                .ok_or_else(|| {
                                    AppErrorDto::new(
                                        "ai.agent_tool_not_allowed",
                                        "当前模式无法使用 Skill",
                                    )
                                })?;
                            let session = skill_session.as_mut().ok_or_else(|| {
                                AppErrorDto::new(
                                    "ai.agent_protocol_error",
                                    "Skill 注册表尚未初始化",
                                )
                            })?;
                            // Foreground scripts are owned by the task shell. On cancellation
                            // the outer loop drops the exchange and closes its stdin immediately.
                            // CLI operations and background job collection own their cleanup.
                            let owns_cleanup = arguments["action"] != "run";
                            managing.store(owns_cleanup, std::sync::atomic::Ordering::Release);
                            let result = Box::pin(session.dispatch(
                                &scope,
                                launch,
                                sandbox,
                                &call_id,
                                std::mem::take(&mut arguments),
                                &mut on_event,
                            ))
                            .await;
                            managing.store(false, std::sync::atomic::Ordering::Release);
                            idle = tokio::time::Instant::now() + idle_window;
                            return result;
                        }
                        if name == "project_git" {
                            if security_review || plan_mode {
                                return Err(AppErrorDto::new(
                                    "ai.agent_tool_not_allowed",
                                    "当前模式无法运行项目 Git",
                                ));
                            }
                            managing.store(true, std::sync::atomic::Ordering::Release);
                            let result = Box::pin(super::project_git::dispatch(
                                &scope,
                                &call_id,
                                std::mem::take(&mut arguments),
                                sandbox.is_staging(),
                                command_permission,
                                &mut on_event,
                            ))
                            .await;
                            managing.store(false, std::sync::atomic::Ordering::Release);
                            idle = tokio::time::Instant::now() + idle_window;
                            return result;
                        }
                        #[cfg(windows)]
                        if name == "execute" && arguments["operation"] == "runWindows" {
                            if !shell_route.permits(&arguments)
                                && !super::windows_command::explicit_command(&arguments, user_message)
                            {
                                return Err(AppErrorDto::new(
                                    "ai.agent_tool_not_allowed",
                                    "请先使用 WSL，同一步骤连续两次无法执行后使用 Git Bash，Git Bash 不可用时再使用 PowerShell 或 CMD",
                                ));
                            }
                            if sandbox.is_staging() {
                                return Err(AppErrorDto::new(
                                    "ai.agent_tool_not_allowed",
                                    "项目变更待验证时，请先完成或取消验证，再运行 Windows 命令",
                                ));
                            }
                            let _publication = chat.0.team_effect(chat.1, false).await?;
                            managing.store(true, std::sync::atomic::Ordering::Release);
                            let result = Box::pin(super::windows_command::dispatch(
                                &scope,
                                (&environment, params.windows_command_timeout_s, chat.0.agent_scratch()),
                                &call_id,
                                &arguments,
                                user_message,
                                command_permission,
                                &mut on_event,
                            ))
                            .await;
                            *shell_route = if arguments["runtime"] == "git-bash" && match &result {
                                Ok(value) => matches!(value["exitCode"].as_i64(), Some(126 | 127)),
                                Err(error) => error.code == "ai.windows_shell_unavailable",
                            } {
                                ShellRoute::Native(call_id.clone())
                            } else {
                                ShellRoute::Wsl
                            };
                            managing.store(false, std::sync::atomic::Ordering::Release);
                            idle = tokio::time::Instant::now() + idle_window;
                            return result;
                        }
                        if name == "remember_repair" {
                            scope.store.verify_owner(true).await?;
                            let memory = memory.cloned().ok_or_else(|| {
                                AppErrorDto::new("ai.agent_memory_unavailable", "本轮无法写入记忆")
                            })?;
                            let repair =
                                repair_probes.verified(arguments.clone(), &scope.store.task)?;
                            let token = cancellation.clone();
                            let message =
                                super::projects::blocking(scope.slots.clone(), move || {
                                    memory.save_repair(repair, &token)
                                })
                                .await?;
                            return Ok::<_, AppErrorDto>(serde_json::Value::String(message));
                        }
                        if let Some(path) = &active.path {
                            sandbox.materialize(&scope, path).await?;
                        }
                        #[cfg(all(test, windows))]
                        if let Some(project) = &project
                            && let Some(trial) = super::t08_faults::Trial::at(project.directory())
                            && trial.replay_postcommit(&name, &arguments)
                        {
                            let initial = Box::pin(sandbox.call(&scope, &name, &call_id, arguments.clone())).await?;
                            for _ in 0..2 {
                                let repeated = Box::pin(sandbox.call(&scope, &name, &call_id, arguments.clone())).await?;
                                assert_eq!(initial, repeated);
                            }
                            trial.replayed(&call_id);
                            return Ok(initial);
                        }
                        let result = Box::pin(sandbox.call(&scope, &name, &call_id, arguments.clone())).await?;
                        if name == "execute" && memory.is_some() {
                            repair_probes.observe(&call_id, &arguments, &result);
                        }
                        Ok(result)
                    }
                    .await;
                    #[cfg(windows)]
                    if attempted_bash {
                        shell_route.observe_wsl(&call_id, &arguments, bash_unavailable(&result));
                    }
                    if let Ok(value) = &result
                        && let Some(summary) = value.pointer("/receipt/changeSummary")
                    {
                        active.changes = serde_json::from_value(summary.clone()).ok();
                    }
                    let result =
                        result.map_err(|error| child_error(error, active.scope, cancellation));
                    send_sandbox_reply(&mut input, id, result).await?;
                }
                AgentEvent::McpRequest {
                    call_id,
                    id,
                    name,
                    arguments,
                } => {
                    let management = name == "manage_mcp";
                    let source = active_tools.get(&call_id);
                    let operation_cancel = source
                        .and_then(|call| call.parent.as_ref())
                        .and_then(|parent| branch_runs.get(parent))
                        .map_or(cancellation, |run| &run.cancel);
                    let scoped = if call_id.starts_with("context-reader:") {
                        if let Some(call) = source
                            && let Some(parent) = &call.parent
                        {
                            call.scope == BranchScope::Fork
                                && (call.name == name || call.name == "selected_mcp")
                                && matches!(
                                    claim_scope(journal, parent).await,
                                    Ok(BranchScope::Fork)
                                )
                        } else {
                            false
                        }
                    } else {
                        source.is_none_or(|call| call.parent.is_none())
                    };
                    let allowed = if !scoped {
                        false
                    } else if management {
                        mcp_manager.is_some()
                            && !security_review
                            && journal.is_some()
                            && active_tools
                                .get(&call_id)
                                .is_some_and(|call| call.name == name)
                    } else {
                        mcp_session.is_some_and(|session| {
                            session.tools().iter().any(|tool| tool.name == name)
                        })
                    };
                    if id.is_empty()
                        || id.len() > 64
                        || name.len() > 64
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
                    let cached = if !allowed {
                        Err(AppErrorDto::new(
                            "mcp_plugin.tool_not_allowed",
                            "本轮未授权该 MCP 工具",
                        ))
                    } else if let Some(store) = journal {
                        store.begin_mcp_operation(&call_id, &name, &arguments).await
                    } else {
                        Ok(None)
                    };
                    let (output, is_error) = match cached {
                        Ok(Some(receipt)) => receipt,
                        Err(error) if error.code == "ai.agent_operation_uncertain" => (
                            format!(
                                "{}: {}。先通过只读查询核对目标状态，再继续能独立完成的步骤",
                                error.code, error.message
                            ),
                            true,
                        ),
                        Err(error)
                            if matches!(
                                error.code.as_str(),
                                "mcp_plugin.tool_not_allowed" | "ai.agent_tool_arguments_too_large"
                            ) =>
                        {
                            (format!("{}: {}", error.code, error.message), true)
                        }
                        Err(error) => return Err(error),
                        Ok(None) => {
                            let reply = if management {
                                let manager = mcp_manager.as_mut().ok_or_else(|| {
                                    AppErrorDto::new(
                                        "ai.agent_tool_not_allowed",
                                        "本轮无法管理 MCP",
                                    )
                                })?;
                                managing.store(true, std::sync::atomic::Ordering::Release);
                                let reply = async {
                                    if let Some((plugin_id, name)) =
                                        manager.connection_consent(&arguments).await?
                                    {
                                        if !super::agent_questions::approve_operation(
                                            command_permission,
                                            operation_cancel,
                                            &mut on_event,
                                            || QuestionSession::mcp_connection(&name),
                                        )
                                        .await?
                                        {
                                            return Err(AppErrorDto::new(
                                                "mcp_plugin.tool_not_allowed",
                                                "本次连接未获用户授权",
                                            ));
                                        }
                                        manager.approve_connection(plugin_id);
                                    }
                                    if let Some((title, details)) =
                                        manager.github_write(&arguments).await?
                                        && !super::project_git::confirm(
                                            command_permission,
                                            title,
                                            details,
                                            operation_cancel,
                                            &mut on_event,
                                        )
                                        .await?
                                    {
                                        return Err(AppErrorDto::new(
                                            "ai.project_git_declined",
                                            "本次 GitHub 写入未获确认",
                                        ));
                                    }
                                    let _publication = chat.0.team_effect(chat.1, true).await?;
                                    manager.call(arguments, operation_cancel).await
                                }
                                .await;
                                managing.store(false, std::sync::atomic::Ordering::Release);
                                if cancellation.is_cancelled() {
                                    return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
                                }
                                idle = tokio::time::Instant::now() + idle_window;
                                reply
                            } else {
                                let session = mcp_session.ok_or_else(|| {
                                    AppErrorDto::new(
                                        "ai.agent_tool_not_allowed",
                                        "本轮未选择 MCP 服务",
                                    )
                                })?;
                                let confirmation = session.github_write(&name, &arguments).await;
                                if matches!(confirmation, Ok(Some(_))) {
                                    managing.store(true, std::sync::atomic::Ordering::Release);
                                }
                                let reply = async {
                                    if let Some((title, details)) = confirmation?
                                        && !super::project_git::confirm(
                                            command_permission,
                                            title,
                                            details,
                                            operation_cancel,
                                            &mut on_event,
                                        )
                                        .await?
                                    {
                                        return Err(AppErrorDto::new(
                                            "ai.project_git_declined",
                                            "本次 GitHub 写入未获确认",
                                        ));
                                    }
                                    let _publication = chat.0.team_effect(chat.1, true).await?;
                                    session.call(&name, arguments).await
                                }
                                .await;
                                managing.store(false, std::sync::atomic::Ordering::Release);
                                idle = tokio::time::Instant::now() + idle_window;
                                if cancellation.is_cancelled() {
                                    return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
                                }
                                reply
                            };
                            tracing::info!(target: "ai_agent::diagnostics", tool = ?name,
                        call_index = mcp_request_ids.len(), elapsed_ms = call_started.elapsed().as_millis() as u64,
                        is_error = reply.as_ref().map(|value| value.is_error).unwrap_or(true),
                        error_code = reply.as_ref().err().map(|error| error.code.as_str()),
                        "Agent MCP call finished");
                            let (output, is_error, confirmed) = match reply {
                                Ok(reply) => (reply.output, reply.is_error, true),
                                // Keep the operation intent without a receipt. Regeneration consults
                                // this same journal before it can dispatch another write.
                                Err(error)
                                    if matches!(
                                        error.code.as_str(),
                                        "mcp_plugin.connection_closed"
                                            | "mcp_plugin.tool_timeout"
                                            | "mcp_plugin.tool_call_failed"
                                            | "mcp_plugin.tool_result_invalid"
                                            | "mcp_plugin.tool_result_too_large"
                                    ) =>
                                {
                                    (
                                        format!(
                                            "ai.agent_operation_uncertain: {}。先只读核对已派发操作的实际结果，再继续能独立完成的步骤",
                                            error.message
                                        ),
                                        true,
                                        false,
                                    )
                                }
                                Err(error) => {
                                    (format!("{}: {}", error.code, error.message), true, true)
                                }
                            };
                            if confirmed && let Some(store) = journal {
                                store.finish_operation(&call_id, &output, is_error).await?;
                            }
                            (output, is_error)
                        }
                    };
                    let (output, is_error) = if let Some(store) = journal
                        && output.len() > 10 * 1024 * 1024
                        && output.len() <= MAX_TOOL_RESULT_BYTES
                    {
                        match archive_large_mcp_reply(store, blocking_slots.clone(), &call_id, output).await {
                            Ok(pointer) => (pointer, is_error),
                            Err(_) => ("ai.agent_evidence_unavailable: Large MCP result could not be archived. Verify the operation before retrying. Narrow read-only queries or paginate.".into(), true),
                        }
                    } else {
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
                        || call
                            .parent_call_id
                            .as_ref()
                            .is_some_and(|id| id.len() > 128)
                        || call.name.len() > 64
                        || call.arguments.len() > MAX_TOOL_ARGUMENT_BYTES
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
                mut event @ AgentEvent::Tool { .. } => {
                    if let AgentEvent::Tool { call, .. } = &mut event {
                        // Knowledge receipts are host-generated. Never trust a runtime projection.
                        call.knowledge = None;
                        if call.name == "knowledge_search" {
                            if chat.1.knowledge.is_none() || call.parent_call_id.is_some() {
                                return Err(AppErrorDto::new("ai.agent_tool_not_allowed", "本轮未授权知识库检索"));
                            }
                            call.output = None;
                            if call.status != AgentToolStatus::Running {
                                let lookup = active_tools.get_mut(&call.id)
                                    .filter(|tool| tool.name == call.name && tool.scope == BranchScope::Main)
                                    .ok_or_else(invalid_tool_order)?;
                                call.knowledge = lookup.knowledge.take();
                                if call.status == AgentToolStatus::Completed && call.knowledge.is_none() {
                                    return Err(invalid_tool_order());
                                }
                            }
                        }
                        call.output_ref = None;
                        call.change_summary = None;
                        call.mcp_tool =
                            mcp_session.and_then(|session| mcp_tool_name(call, session));
                        if call.status == AgentToolStatus::Running {
                            let lease = call
                                .parent_call_id
                                .as_ref()
                                .and_then(|parent| branch_runs.get(parent))
                                .map(|branch| branch.scope);
                            begin_tool(
                                &mut active_tools,
                                call,
                                !security_review && !plan_mode && journal.is_some(),
                                (desktop_web_search.is_some(), delegation_web_search.is_some()),
                                (
                                    params.max_parallel_reads,
                                    params.max_parallel_subagents.min(params.max_subagents),
                                ),
                                lease,
                            )?;
                        } else {
                            finish_tool(&mut active_tools, call)?;
                            if call.output.as_ref().is_some_and(|text| {
                                text.len() > params.evidence_threshold_bytes as usize
                            }) {
                                completed_evidence.insert(call.id.clone());
                            }
                        }
                    }
                    on_event(event)?;
                    if let (Some(store), Some(calls)) = (journal, calls) {
                        let snapshot = serde_json::to_string(&*calls.lock())
                            .app_error("ai.chat_write_failed", "无法编码工具记录")?;
                        store.persist_tools(snapshot, &text).await?;
                    }
                }
                AgentEvent::Delta { text: delta } => {
                    on_delta(&delta)?;
                    text.push_str(&delta);
                }
                AgentEvent::ContextUsage { context } => {
                    last_context = Some(context);
                    on_event(AgentEvent::ContextUsage { context })?;
                }
                AgentEvent::Done {
                    input_tokens,
                    output_tokens,
                } => {
                    if promoted.is_some()
                        || !running_jobs.is_empty()
                        || !branch_runs.is_empty()
                        || generation.is_some()
                            && !journal
                                .ok_or_else(invalid_tool_order)?
                                .open_jobs()
                                .await?
                                .is_empty()
                    {
                        return Err(AppErrorDto::new(
                            "ai.agent_background_pending",
                            "存在未收取的后台结果",
                        ));
                    }
                    let context = last_context;
                    if text.is_empty() {
                        return Err(AppErrorDto::new(
                            "ai.agent_empty_response",
                            "Agent 未返回文本",
                        ));
                    }
                    if active_tools.values().any(|tool| {
                        tool.subagent_role.is_some()
                            || tool.parent.is_some()
                            || coordination_tool(&tool.name)
                    }) {
                        return Err(invalid_tool_order());
                    }
                    // Chat's context indicator measures the most recent request. Billing uses the per-step journal.
                    let (input_tokens, output_tokens) = if let Some(current) = &context {
                        (current.input, current.output)
                    } else {
                        match journal {
                            Some(store) => match store.latest_context_usage().await {
                                Ok(usage) => usage,
                                Err(error) => {
                                    tracing::warn!(target: "ai_agent::diagnostics", error_code = %error.code,
                                        "Unable to read optional context usage");
                                    None
                                }
                            },
                            None => None,
                        }
                        .unwrap_or((Some(input_tokens), Some(output_tokens)))
                    };
                    return Ok((
                        text,
                        AiStreamUsage {
                            breakdown: context.map(|value| value.breakdown),
                            input_tokens,
                            output_tokens,
                        },
                    ));
                }
                AgentEvent::Error { code, budget } => {
                    if code == "ai.agent_checkpoint_timeout" && journal.is_some() {
                        return Err(AppErrorDto::new(
                            "ai.agent_process_lost",
                            "Agent 等待宿主回执超时",
                        ));
                    }
                    if code == "ai.agent_step_limit" && budget.len() <= 5 {
                        for item in budget.into_iter().filter(|item| item.used >= item.limit) {
                            tracing::info!(target: "ai_agent::diagnostics",
                                dimension = ?item.dimension, used = item.used, limit = item.limit,
                                "Agent budget exhausted");
                        }
                    }
                    return Err(failed_step
                        .filter(|error| error.code == code)
                        .unwrap_or_else(|| runtime_error(&code)));
                }
                event => on_event(event)?,
            }
        }
    };
    let result = {
        tokio::pin!(work);
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                // Host operations own process cleanup or installer rollback. Drain the
                // cancellation-aware operation before releasing its worker or dropping its future.
                if managing.load(std::sync::atomic::Ordering::Acquire) { let _ = work.await; }
                Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"))
            }
            result = &mut work => result,
        }
    };
    tracing::info!(target: "ai_agent::diagnostics", elapsed_ms = started.elapsed().as_millis() as u64,
        error_code = result.as_ref().err().map(|error| error.code.as_str()),
        request_id = result.as_ref().err().map(|error| error.request_id.as_str()),
        %execution_id, "Agent runtime execution finished");
    if let Some(command) = promoted {
        command.token.cancel();
        let (owner, _) = command.join.await.map_err(|_| invalid_tool_order())?;
        sandbox = owner;
    }
    branch_waits.shutdown().await;
    jobs.shutdown().await;
    evidence_reads.shutdown().await;
    reads.shutdown().await;
    let mut branch_cleanup = Ok(());
    for branch in branch_runs.into_values() {
        branch.cancel.cancel();
        if let Some(mut resource) = branch.resources {
            branch_cleanup = branch_cleanup.and(resource.close().await);
        }
    }
    let skill_cleanup = match skill_session.as_mut() {
        Some(session) => session.close().await,
        None => Ok(()),
    };
    let mcp_cleanup = match mcp_manager.as_mut() {
        Some(manager) => manager.close().await,
        None => Ok(()),
    };
    let shell_cleanup = sandbox.close().await;
    worker.stop().await?;
    shell_cleanup?;
    mcp_cleanup?;
    skill_cleanup?;
    branch_cleanup?;
    result
}

pub(super) fn step_error(
    code: &str,
    stage: &DiagnosticStage,
    step: u32,
    http_status: Option<u16>,
    exception_kind: &str,
) -> AppErrorDto {
    let mut error = runtime_error(code);
    let phase = match stage {
        DiagnosticStage::Model
            if matches!(
                code,
                "ai.agent_tool_arguments_invalid"
                    | "ai.agent_tool_arguments_too_large"
                    | "ai.agent_tool_batch_limit"
                    | "ai.agent_tool_not_allowed"
            ) =>
        {
            format!("第 {step} 次模型返回的工具请求未通过校验，未派发")
        }
        DiagnosticStage::Model => format!("第 {step} 次模型调用失败"),
        DiagnosticStage::Tool => format!("第 {step} 次工具调用失败"),
        DiagnosticStage::Runtime => "Agent 运行失败".into(),
    };
    let mut clues = Vec::new();
    if let Some(status) = http_status.filter(|status| (100..=599).contains(status)) {
        clues.push(format!("HTTP {status}"));
    }
    match diagnostic_exception_kind(exception_kind) {
        "unknown" | "none" | "AgentFailure" => {}
        kind => clues.push(kind.to_owned()),
    }
    error.message = format!("{phase}：{}", error.message);
    if !clues.is_empty() {
        error.message.push_str(&format!("（{}）", clues.join("，")));
    }
    error
}

pub(super) fn runtime_error(code: &str) -> AppErrorDto {
    let (code, message) = match code {
        "ai.cancelled" => ("ai.cancelled", "AI 请求已取消"),
        "ai.agent_checkpoint_missing" => ("ai.agent_checkpoint_missing", "缺少本轮已提交的检查点"),
        "ai.agent_checkpoint_invalid" => ("ai.agent_checkpoint_invalid", "检查点格式或版本不兼容"),
        "ai.agent_checkpoint_timeout" => ("ai.agent_checkpoint_timeout", "检查点存储暂未响应"),
        "ai.agent_skill_start_failed" => {
            ("ai.agent_skill_start_failed", "本轮未加载本地 Skill 注册表")
        }
        "ai.agent_memory_unavailable" => {
            ("ai.agent_memory_unavailable", "本轮暂时无法读取桌面记忆")
        }
        "ai.agent_image_unavailable" => (
            "ai.agent_image_unavailable",
            "部分生图结果未能验证或保存，可在回复中查看已保存的图片",
        ),
        "ai.agent_evidence_unavailable" => {
            ("ai.agent_evidence_unavailable", "工具证据存储暂不可用")
        }
        "ai.agent_operation_uncertain" => {
            ("ai.agent_operation_uncertain", "已派发的工具操作结果待核对")
        }
        "ai.authentication_failed" => ("ai.authentication_failed", "模型鉴权失败，请检查 API Key"),
        "ai.model_dns_failed" => ("ai.model_dns_failed", "无法通过 DNS 解析模型服务的地址"),
        "ai.image_payload_too_large" => (
            "ai.image_payload_too_large",
            "图片编码后超过模型接口的单图限制，请缩小当前或历史消息中的图片",
        ),
        "ai.unsupported_media" => (
            "ai.unsupported_media",
            "所选模型不接受请求中的文件或媒体格式",
        ),
        "ai.insufficient_quota" => ("ai.insufficient_quota", "模型服务账户的可用额度不足"),
        "ai.model_not_found" => ("ai.model_not_found", "模型不存在或当前账户无权使用"),
        "ai.content_filtered" => (
            "ai.content_filtered",
            "模型服务的内容过滤规则阻止了本次生成",
        ),
        "ai.unsupported_parameter" => (
            "ai.unsupported_parameter",
            "所选模型不支持请求中的参数或参数值",
        ),
        "ai.provider_stream_failed" => {
            ("ai.provider_stream_failed", "模型服务在响应流中报告了失败")
        }
        "ai.agent_invalid_request" => ("ai.agent_invalid_request", "Agent 请求的配置或参数无效"),
        "ai.agent_probe_unreachable" => (
            "ai.agent_probe_unreachable",
            "无法连接该链接，请检查网络或服务地址后重新生成",
        ),
        "ai.agent_command_network_interrupted" => (
            "ai.agent_command_network_interrupted",
            "命令因网络连接中断而停止，请核对已执行的操作后再继续",
        ),
        "ai.agent_todos_pending" => (
            "ai.agent_todos_pending",
            "仍有未完成的待办事项，已保留当前进度和回复",
        ),
        "ai.agent_no_new_evidence" => (
            "ai.agent_no_new_evidence",
            "重复读取未获得新证据，请补充文件位置或缩小查询范围",
        ),
        "ai.rate_limited" => ("ai.rate_limited", "模型请求频率受限"),
        "ai.provider_unavailable" => ("ai.provider_unavailable", "模型服务暂不可用"),
        "ai.network_failed" => ("ai.network_failed", "无法连接模型服务"),
        "ai.invalid_tool_schema" => ("ai.invalid_tool_schema", "供应商不接受本轮的工具参数定义"),
        "ai.unsupported_tools" => ("ai.unsupported_tools", "当前模型或路由不支持本轮工具调用"),
        "ai.missing_reasoning" => ("ai.missing_reasoning", "上游要求保留此前工具调用的推理信息"),
        "ai.request_rejected" => (
            "ai.request_rejected",
            "供应商未接受 Agent 请求，未返回可识别的具体原因",
        ),
        "ai.response_too_large" => ("ai.response_too_large", "Agent 回复超过大小上限"),
        "ai.attachment_total_limit" => (
            "ai.attachment_total_limit",
            "编码后请求超过 512 MB，请减少附件后重试",
        ),
        "ai.attachment_not_found" => (
            "ai.attachment_not_found",
            "本轮附件引用已失效，请重新添加附件",
        ),
        "ai.agent_timeout" => ("ai.agent_timeout", "Agent 响应超时"),
        "ai.agent_model_timeout" => (
            "ai.agent_model_timeout",
            "模型请求达到设定的超时时限，已保留确认的进度",
        ),
        "ai.context_compression_invalid_output" => (
            "ai.context_compression_invalid_output",
            "摘要格式不完整，原有摘要已保留",
        ),
        "ai.context_length_exceeded" => (
            "ai.context_length_exceeded",
            "Agent 工具与当前消息超过上下文窗口",
        ),
        "ai.agent_project_rules_exceed_context" => (
            "ai.agent_project_rules_exceed_context",
            "适用项目规则与当前任务无法同时放入模型上下文，请缩小任务范围或选择更大窗口",
        ),
        "ai.agent_tool_limit" => ("ai.agent_tool_limit", "Agent 注册的工具数量超过上限"),
        "ai.agent_tool_batch_limit" => (
            "ai.agent_tool_batch_limit",
            "单次模型响应的工具调用数超过当前配置上限",
        ),
        "ai.agent_step_limit" => ("ai.agent_step_limit", "Agent 已达到执行步数上限"),
        "ai.agent_missing_end" => (
            "ai.agent_missing_end",
            "模型流未返回结束标记，已保留收到的部分内容",
        ),
        "ai.agent_continuation_mismatch" => (
            "ai.agent_continuation_mismatch",
            "续写与已有正文无法可靠衔接，已保留未完成的内容",
        ),
        "ai.agent_output_limit" => (
            "ai.agent_output_limit",
            "模型达到单次输出上限，未能完成回复，请检查最大输出 Token 设置",
        ),
        "ai.agent_incomplete_response" => (
            "ai.agent_incomplete_response",
            "模型返回未完成的响应，未提供明确的截断原因",
        ),
        "ai.agent_tool_not_allowed" => ("ai.agent_tool_not_allowed", "Agent 请求了未注册的工具"),
        "ai.agent_frame_too_large" => (
            "ai.agent_frame_too_large",
            "Agent 单条内部通信消息超过大小上限",
        ),
        "ai.agent_protocol_error" => ("ai.agent_protocol_error", "Agent 内部通信格式无效"),
        "ai.agent_tool_arguments_invalid" => {
            ("ai.agent_tool_arguments_invalid", "Agent 工具参数无效")
        }
        "ai.agent_tool_arguments_too_large" => (
            "ai.agent_tool_arguments_too_large",
            "Agent 单次工具调用参数超过 2 MiB 上限",
        ),
        "ai.agent_tool_result_invalid" => {
            ("ai.agent_tool_result_invalid", "Agent 工具结果格式无效")
        }
        "ai.agent_tool_result_too_large" => (
            "ai.agent_tool_result_too_large",
            "Agent 工具结果超过 200 MiB 上限",
        ),
        "ai.agent_empty_response" => ("ai.agent_empty_response", "Agent 未返回文本"),
        "ai.agent_model_interrupted" => (
            "ai.agent_model_interrupted",
            "模型调用意外中断，供应商未返回可识别的原因",
        ),
        _ => (
            "ai.agent_runtime_interrupted",
            "运行时在提交结果前中断，具体原因未记录",
        ),
    };
    let error = AppErrorDto::new(code, message);
    if matches!(
        code,
        "ai.agent_timeout"
            | "ai.agent_model_timeout"
            | "ai.agent_incomplete_response"
            | "ai.agent_missing_end"
            | "ai.agent_model_interrupted"
            | "ai.agent_empty_response"
            | "ai.agent_continuation_mismatch"
            | "ai.rate_limited"
            | "ai.provider_unavailable"
            | "ai.model_dns_failed"
            | "ai.agent_probe_unreachable"
            | "ai.network_failed"
            | "ai.provider_stream_failed"
            | "ai.agent_checkpoint_timeout"
    ) {
        error.retryable()
    } else {
        error
    }
}

#[cfg(test)]
mod runtime_path_tests {
    use super::{AgentEvent, AgentToolCall, AgentToolStatus, HashMap, finish_tool};

    #[test]
    fn windows_receipt_gate_enforces_bash_order() {
        use super::ShellRoute;
        use serde_json::json;
        let mut route = ShellRoute::default();
        let wsl = json!({"command":"date"});
        let git = json!({"runtime":"git-bash","fallbackOf":"b"});
        let native = json!({"runtime":"windows-powershell","fallbackOf":"g"});
        assert!(!route.permits(&native));
        assert!(!route.permits(&git));
        route.observe_wsl("a", &wsl, true);
        route.observe_wsl("a", &wsl, true);
        assert!(!route.permits(&json!({"runtime":"git-bash","fallbackOf":"a"})));
        route.observe_wsl("b", &json!({"command":"ls"}), true);
        assert!(!route.permits(&git));
        route.observe_wsl("ok", &wsl, false);
        route.observe_wsl("a", &wsl, true);
        route.observe_wsl("b", &json!({"command":"date -R","retryOf":"a"}), true);
        assert!(route.permits(&git));
        assert!(!route.permits(&json!({"runtime":"windows-cmd","fallbackOf":"b"})));
        assert!(!route.permits(&native));
        route = ShellRoute::Native("g".into());
        assert!(route.permits(&native));
        assert!(!route.permits(&git));
        route.observe_wsl("ok", &wsl, false);
        assert!(!route.permits(&native));
    }

    #[test]
    fn worker_eof_distinguishes_journaled_disconnects_from_model_errors() {
        let decode =
            |line: &[u8], journaled| super::decode_worker_event(line, journaled, line.len());
        for line in [
            b"".as_slice(),
            br#"{"type":"delta","text":"partial"#,
            br#"{"type":"activity"}"#,
        ] {
            assert!(matches!(decode(line, true), Err(e) if e.code == "ai.agent_process_lost"));
            assert!(
                matches!(decode(line, false), Err(e) if e.code == "ai.agent_incomplete_response")
            );
        }
        assert!(
            matches!(decode(b"invalid\n", true), Err(e) if e.code == "ai.agent_protocol_error")
        );
        let error = b"{\"type\":\"error\",\"code\":\"ai.agent_incomplete_response\"}\n";
        assert!(
            matches!(decode(error, true), Ok(AgentEvent::Error { code, .. }) if code == "ai.agent_incomplete_response")
        );
    }

    #[test]
    fn accepts_fifty_concurrent_children_and_their_parent() {
        let mut wait = super::ProtocolWait::default();
        for step in 1..=51 {
            wait.model(step, &super::DiagnosticOutcome::Started)
                .unwrap();
        }
        assert!(wait.model(52, &super::DiagnosticOutcome::Started).is_err());
        for step in 1..=51 {
            wait.model(step, &super::DiagnosticOutcome::Completed)
                .unwrap();
        }
        assert!(wait.models.is_empty());
    }

    #[test]
    fn model_wait_survives_parallel_completion_and_retry_after() {
        use super::{DiagnosticOutcome::*, Duration, ProtocolWait};
        let mut wait = ProtocolWait::default();
        assert_eq!(super::super::service::AGENT_MODEL_TIMEOUT.as_secs(), 7200);
        assert_eq!(wait.window(), Duration::from_secs(555));
        wait.model(24, &Started).unwrap();
        wait.model(25, &Started).unwrap();
        assert_eq!(wait.window(), Duration::from_secs(7215));
        wait.model(24, &Completed).unwrap();
        assert_eq!(wait.window(), Duration::from_secs(7215));
        wait.model(25, &Failed).unwrap();
        assert_eq!(wait.window(), Duration::from_secs(555));
        wait.reconnect(1);
        assert_eq!(wait.window(), Duration::from_secs(7215));
        wait.reconnect(0);
        assert_eq!(wait.window(), Duration::from_secs(555));
        wait.model_timeout = Some(Duration::from_secs(720));
        wait.model(26, &Started).unwrap();
        assert_eq!(wait.window(), Duration::from_secs(735));
        let error = super::runtime_error("ai.agent_model_timeout");
        assert!(error.retryable);
        assert_ne!(error.code, "ai.agent_operation_uncertain");
    }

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
    fn subagent_scope_distinguishes_forks_from_readers_and_control_frames() {
        use super::{BranchScope, SubagentRole, begin_tool};
        let mut tools = HashMap::new();
        let mut spawn = AgentToolCall::activity("spawn_agent", AgentToolStatus::Running);
        spawn.id = format!("subagent:{}", "a".repeat(64));
        let mut effect = AgentToolCall::activity("write_file", AgentToolStatus::Running);
        effect.id = format!("context-reader:{}", uuid::Uuid::new_v4());
        effect.parent_call_id = Some(spawn.id.clone());
        let mut wait = AgentToolCall::activity("wait_agent", AgentToolStatus::Running);
        let check = |tools: &mut HashMap<_, _>, call: &AgentToolCall, scope| {
            begin_tool(tools, call, true, (true, false), (1, 1), scope)
        };
        assert!(begin_tool(&mut tools, &spawn, false, (true, false), (1, 1), None).is_err());
        check(&mut tools, &spawn, None).unwrap();
        assert!(check(&mut tools, &effect, None).is_err());
        let reader = Some(BranchScope::Reader(SubagentRole::Verifier));
        assert!(check(&mut tools, &effect, reader).is_err());
        let fork = Some(BranchScope::Fork);
        check(&mut tools, &effect, fork).unwrap();
        finish_tool(&mut tools, &mut spawn).unwrap();
        check(&mut tools, &wait, None).unwrap();
        finish_tool(&mut tools, &mut effect).unwrap();
        effect.name = "lookup_mcp".into();
        assert!(check(&mut tools, &effect, reader).is_err());
        check(&mut tools, &effect, fork).unwrap();
        finish_tool(&mut tools, &mut effect).unwrap();
        effect.name = "interrupt_agent".into();
        assert!(check(&mut tools, &effect, fork).is_err());
        finish_tool(&mut tools, &mut wait).unwrap();
        assert!(tools.is_empty());
    }

    #[test]
    fn subagent_zero_limit_allows_existing_run_controls() {
        let mut tools = HashMap::new();
        for name in [
            "list_agents",
            "interrupt_agent",
            "wait_agent",
            "send_message",
        ] {
            let mut call = AgentToolCall::activity(name, AgentToolStatus::Running);
            super::begin_tool(&mut tools, &call, true, (false, false), (1, 0), None).unwrap();
            finish_tool(&mut tools, &mut call).unwrap();
        }
        for name in ["spawn_agent", "followup_task"] {
            let mut call = AgentToolCall::activity(name, AgentToolStatus::Running);
            call.id = format!("subagent:{}", "0".repeat(64));
            assert!(
                super::begin_tool(&mut tools, &call, true, (false, false), (1, 0), None).is_err()
            );
        }
    }

    #[test]
    fn subagent_assignment_validates_bytes_separately_from_concurrency() {
        let mut tools = HashMap::new();
        let mut task = AgentToolCall::activity("task", AgentToolStatus::Running);
        task.id = format!("subagent:{}", "b".repeat(64));
        let args = |description: String| {
            serde_json::json!({"subagent_type":"context-reader", "description":description})
                .to_string()
        };
        task.arguments = args("文".repeat(2000) + "a");
        let error =
            super::begin_tool(&mut tools, &task, true, (false, true), (2, 2), None).unwrap_err();
        assert_eq!(error.code, "ai.agent_tool_arguments_too_large");
        assert!(tools.is_empty());
        task.arguments = args("文".repeat(2000));
        super::begin_tool(&mut tools, &task, true, (false, true), (2, 2), None).unwrap();
        let duplicate =
            super::begin_tool(&mut tools, &task, true, (false, true), (2, 2), None).unwrap_err();
        assert_eq!(duplicate.code, "ai.agent_protocol_error");
    }

    #[test]
    fn subagent_legacy_assignment_keeps_name_separate_from_detailed_prompt() {
        let mut tools = HashMap::new();
        let mut task = AgentToolCall::activity("task", AgentToolStatus::Running);
        task.id = format!("subagent:{}", "b".repeat(64));
        let mut data = serde_json::json!({
            "subagent_type":"researcher", "description":"Read /project/log.txt and report evidence.",
            "name":"核对退出日志", "summary":"检查退出证据"
        });
        task.arguments = data.to_string();
        super::begin_tool(&mut tools, &task, true, (false, true), (2, 2), None).unwrap();
        finish_tool(&mut tools, &mut task).unwrap();
        data["name"] = serde_json::json!(" ");
        task.arguments = data.to_string();
        assert!(super::begin_tool(&mut tools, &task, true, (false, true), (2, 2), None).is_err());
    }

    #[test]
    fn subagents_share_two_read_slots_and_cannot_publish_or_use_another_role() {
        let begin_tool =
            |tools: &mut HashMap<String, super::ActiveCall>,
             call: &AgentToolCall,
             allow,
             search,
             limits| { super::begin_tool(tools, call, allow, search, limits, None) };
        let mut tools = HashMap::new();
        let task = |seed: &str, role: &str| {
            let mut call = AgentToolCall::activity("task", AgentToolStatus::Running);
            call.id = format!("subagent:{}", seed.repeat(64));
            call.arguments =
                serde_json::json!({"subagent_type":role,"description":"scope"}).to_string();
            call
        };
        let child = |name: &str, parent: &AgentToolCall| {
            let mut call = AgentToolCall::activity(name, AgentToolStatus::Running);
            call.id = format!("context-reader:{}", uuid::Uuid::new_v4());
            call.parent_call_id = Some(parent.id.clone());
            call
        };
        let mut research = task("a", "researcher");
        let verify = task("b", "verifier");
        let third = task("c", "general-purpose");
        assert!(begin_tool(&mut tools, &research, false, (false, true), (2, 2)).is_err());
        begin_tool(&mut tools, &research, true, (false, true), (2, 2)).unwrap();
        begin_tool(&mut tools, &verify, true, (false, true), (2, 2)).unwrap();
        assert!(begin_tool(&mut tools, &third, true, (false, true), (2, 2)).is_err());
        assert!(
            begin_tool(
                &mut tools,
                &child("search_web", &verify),
                true,
                (false, true),
                (2, 2)
            )
            .is_err()
        );
        assert!(
            begin_tool(
                &mut tools,
                &child("write_file", &research),
                true,
                (false, true),
                (2, 2)
            )
            .is_err()
        );
        assert!(begin_tool(&mut tools, &child("read_file", &third), true, (false, true), (2, 2)).is_err());
        let mut search = child("search_web", &research);
        let mut read = child("read_file", &verify);
        assert!(begin_tool(&mut tools, &search, true, (false, false), (2, 2)).is_err());
        begin_tool(&mut tools, &search, true, (false, true), (2, 2)).unwrap();
        begin_tool(&mut tools, &read, true, (false, true), (2, 2)).unwrap();
        assert!(begin_tool(&mut tools, &child("grep", &verify), true, (false, true), (2, 2)).is_err());
        research.status = AgentToolStatus::Completed;
        assert!(finish_tool(&mut tools, &mut research).is_err());
        search.status = AgentToolStatus::Completed;
        finish_tool(&mut tools, &mut search).unwrap();
        finish_tool(&mut tools, &mut research).unwrap();
        begin_tool(&mut tools, &third, true, (false, true), (2, 2)).unwrap();
        read.status = AgentToolStatus::Completed;
        finish_tool(&mut tools, &mut read).unwrap();
    }

    #[test]
    fn budget_limit_frame_preserves_legacy_and_structured_evidence() {
        let legacy = r#"{"type":"error","code":"ai.agent_step_limit"}"#;
        assert!(matches!(serde_json::from_str::<AgentEvent>(legacy),
            Ok(AgentEvent::Error { budget, .. }) if budget.is_empty()));
        let typed = r#"{"type":"error","code":"ai.agent_step_limit","budget":[{"dimension":"input_tokens","used":120010,"limit":120000}]}"#;
        let event = serde_json::from_str::<AgentEvent>(typed).unwrap();
        assert!(matches!(event, AgentEvent::Error { budget, .. }
            if budget.len() == 1 && matches!(budget[0].dimension, super::BudgetDimension::InputTokens)
                && budget[0].used == 120010 && budget[0].limit == 120000));
        assert!(
            serde_json::from_str::<AgentEvent>(&typed.replace("input_tokens", "unknown")).is_err()
        );
    }

    #[test]
    fn rejected_tool_proposal_is_not_a_provider_failure() {
        let error = super::step_error(
            "ai.agent_tool_arguments_invalid",
            &super::DiagnosticStage::Model,
            6,
            None,
            "AgentFailure",
        );
        assert!(
            error
                .message
                .contains("第 6 次模型返回的工具请求未通过校验，未派发")
        );
        assert!(!error.message.contains("模型调用失败"));
    }

    #[test]
    fn diagnostics_accept_only_known_stages_and_safe_error_metadata() {
        let raw = r#"{"type":"diagnostic","stage":"model","outcome":"failed","step":2,"elapsed_ms":60000,"error_code":"ai.agent_timeout","exception_kind":"APITimeoutError","http_status":null}"#;
        assert!(matches!(
            serde_json::from_str::<AgentEvent>(raw),
            Ok(AgentEvent::Diagnostic { step: 2, .. })
        ));
        let policy = r#""output_policy":{"source":"provider_default","reason":"length","recovery":"continue_text"}"#;
        let with_policy = raw.replace(r#""http_status":null"#, policy);
        assert!(serde_json::from_str::<AgentEvent>(&with_policy).is_ok());
        assert!(
            serde_json::from_str::<AgentEvent>(&with_policy.replace("length", "SECRET")).is_err()
        );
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
            "ai.agent_runtime_interrupted"
        );
        for code in [
            "ai.agent_tool_arguments_invalid",
            "ai.agent_tool_result_invalid",
            "ai.agent_tool_result_too_large",
            "ai.agent_protocol_error",
            "ai.agent_frame_too_large",
            "ai.agent_empty_response",
            "ai.agent_todos_pending",
            "ai.agent_output_limit",
            "ai.agent_missing_end",
            "ai.agent_continuation_mismatch",
            "ai.image_payload_too_large",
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
