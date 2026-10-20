//! Bounded private Deep Agents sidecar. Ordinary chat never enters this module.
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::service::AiStreamUsage;
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;

// Includes worst-case JSON escaping of a 10 MiB result plus protocol metadata.
const MAX_PROTOCOL_FRAME_BYTES: usize = 64 * 1024 * 1024;
const MAX_PROTOCOL_BYTES: usize = 64 * 1024 * 1024;
use crate::error::{AppErrorDto, AppResult, ResultExt};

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
pub enum AgentEvent {
    Diagnostic {
        stage: DiagnosticStage,
        outcome: DiagnosticOutcome,
        step: u32,
        elapsed_ms: u64,
        error_code: Option<String>,
        exception_kind: String,
        http_status: Option<u16>,
    },
    McpRequest {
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

fn wsl_project(manifest: &str) -> Option<(String, String)> {
    let normalized = manifest.replace('\\', "/");
    let path = normalized
        .strip_prefix("//?/UNC/")
        .or_else(|| normalized.strip_prefix("//"))?;
    let (host, path) = path.split_once('/')?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let (distribution, repository) = path.split_once('/')?;
    let repository = repository.strip_suffix("/src-tauri")?;
    if distribution.is_empty() || repository.is_empty() {
        return None;
    }
    Some((distribution.to_string(), format!("/{repository}")))
}

fn runtime_command() -> AppResult<(tokio::process::Command, bool)> {
    let wsl = (cfg!(windows) && cfg!(debug_assertions))
        .then(|| wsl_project(env!("CARGO_MANIFEST_DIR")))
        .flatten();
    let uses_wsl = wsl.is_some();
    let mut command = if let Some((distribution, repository)) = wsl {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut command =
            tokio::process::Command::new(PathBuf::from(system_root).join("System32/wsl.exe"));
        command
            .args([
                "--distribution",
                &distribution,
                "--cd",
                &repository,
                "--exec",
            ])
            .arg(format!("{repository}/agent-runtime/.venv/bin/python"))
            .args(["-I", "-u"])
            .arg(format!("{repository}/agent-runtime/runtime.py"))
            .arg("--wsl-bridge");
        command
    } else if cfg!(debug_assertions) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../agent-runtime");
        let python = root.join(if cfg!(windows) {
            ".venv-windows/Scripts/python.exe"
        } else {
            ".venv/bin/python"
        });
        let mut command = tokio::process::Command::new(python);
        command.arg("-I").arg("-u").arg(root.join("runtime.py"));
        command
    } else {
        let executable = std::env::current_exe()
            .app_error("ai.agent_runtime_missing", "无法定位 Agent 运行时")?;
        let directory = executable
            .parent()
            .ok_or_else(|| AppErrorDto::new("ai.agent_runtime_missing", "无法定位 Agent 运行时"))?;
        tokio::process::Command::new(directory.join("tools-desktop-agent/tools-desktop-agent.exe"))
    };
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("LANGSMITH_API_KEY")
        .env("LANGSMITH_TRACING", "false")
        .env("LANGCHAIN_TRACING_V2", "false");
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW; no shell or child tools.
    Ok((command, uses_wsl))
}

pub(crate) async fn stream<F, E>(
    mut configuration: Zeroizing<String>,
    cancellation: &CancellationToken,
    mut control: watch::Receiver<bool>,
    blocking_slots: Arc<Semaphore>,
    mcp_session: Option<&crate::modules::mcp_plugins::AgentMcpSession>,
    mut on_delta: F,
    mut on_event: E,
) -> AppResult<(String, AiStreamUsage)>
where
    F: FnMut(&str) -> AppResult<()> + Send,
    E: FnMut(AgentEvent) -> AppResult<()> + Send,
{
    let started = std::time::Instant::now();
    tracing::info!(target: "ai_agent::diagnostics", "Agent runtime starting");
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
    }
    #[cfg(windows)]
    let permit = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消")),
        permit = blocking_slots.acquire_owned() => permit.map_err(|_| AppErrorDto::new("ai.cancelled", "应用正在退出"))?,
    };
    #[cfg(not(windows))]
    let _ = blocking_slots;
    let (mut command, uses_wsl) = runtime_command()?;
    let mut child = command.spawn().app_error(
        "ai.agent_runtime_missing",
        "Agent 运行时未安装，请先安装锁定的 Python 依赖",
    )?;
    tracing::info!(target: "ai_agent::diagnostics", pid = child.id(), uses_wsl,
        "Agent runtime spawned");
    let work = async {
        #[cfg(windows)]
        // A Windows Job cannot constrain the Linux process behind wsl.exe.
        // The WSL runtime owns its Linux memory limit and stdin-disconnect watchdog.
        let _job = if uses_wsl {
            drop(permit);
            None
        } else {
            let pid = child.id();
            Some(
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    crate::infrastructure::process_job::ProcessJob::attach_with_budget(
                        pid,
                        Some(512 * 1024 * 1024),
                    )
                })
                .await
                .map_err(|_| AppErrorDto::new("ai.agent_runtime_failed", "Agent 进程作业配置失败"))?
                .map_err(|_| {
                    AppErrorDto::new("ai.agent_runtime_failed", "无法限制 Agent 进程资源")
                })?,
            )
        };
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
            bytes += line.len();
            if read == 0 || line.last() != Some(&b'\n') || bytes > MAX_PROTOCOL_BYTES {
                tracing::warn!(target: "ai_agent::diagnostics", eof = read == 0,
                    frame_bytes = line.len(), total_bytes = bytes,
                    "Agent protocol ended or exceeded budget before completion");
                return Err(AppErrorDto::new(
                    "ai.agent_incomplete_response",
                    "Agent 响应未完整结束",
                ));
            }
            idle = tokio::time::Instant::now() + Duration::from_secs(90);
            let event: AgentEvent = serde_json::from_slice(&line)
                .app_error("ai.agent_protocol_error", "Agent 流格式无效")?;
            line.clear();
            match event {
                AgentEvent::Diagnostic {
                    stage,
                    outcome,
                    step,
                    elapsed_ms,
                    error_code,
                    exception_kind,
                    http_status,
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
                }
                AgentEvent::McpRequest {
                    id,
                    name,
                    arguments,
                } => {
                    if id.is_empty()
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
                    let session = mcp_session.ok_or_else(|| {
                        AppErrorDto::new("ai.agent_tool_not_allowed", "本轮未选择 MCP 服务")
                    })?;
                    let call_started = std::time::Instant::now();
                    tracing::info!(target: "ai_agent::diagnostics", tool = ?name,
                        call_index = mcp_request_ids.len(), "Agent MCP call started");
                    let reply = tokio::time::timeout(
                        Duration::from_secs(9),
                        session.call(&name, arguments),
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
                    let mut response = serde_json::to_vec(&serde_json::json!({
                        "mcpResult": { "id": id, "output": output, "isError": is_error },
                    }))
                    .app_error("ai.agent_protocol_error", "无法编码 MCP 工具结果")?;
                    response.push(b'\n');
                    input
                        .write_all(&response)
                        .await
                        .app_error("ai.agent_runtime_failed", "无法返回 MCP 工具结果")?;
                }
                AgentEvent::Tool { ref call }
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
    // The caller only settles the task after the sole child owner has reaped it.
    let cleanup = async {
        // Dropping work closed stdin. Let Linux acknowledge EOF and exit before
        // killing the Windows relay; killing only wsl.exe can orphan Linux work.
        if uses_wsl
            && let Ok(result) = tokio::time::timeout(Duration::from_secs(1), child.wait()).await
        {
            return result;
        }
        let _ = child.start_kill();
        child.wait().await
    };
    let exit_status = tokio::time::timeout(Duration::from_secs(2), cleanup)
        .await
        .map_err(|_| AppErrorDto::new("ai.agent_cleanup_timeout", "Agent 运行时退出超时"))?
        .app_error("ai.agent_cleanup_failed", "Agent 运行时回收失败")?;
    tracing::info!(target: "ai_agent::diagnostics", exit_code = exit_status.code(),
        elapsed_ms = started.elapsed().as_millis() as u64, "Agent runtime reaped");
    result
}

fn runtime_error(code: &str) -> AppErrorDto {
    let (code, message) = match code {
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
    use super::{AgentEvent, wsl_project};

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
    fn maps_wsl_unc_roots_without_assuming_a_distribution_or_user() {
        for host in ["wsl.localhost", "wsl$"] {
            assert_eq!(
                wsl_project(&format!(
                    "\\\\{host}\\Ubuntu-22.04\\home\\developer\\my project\\src-tauri"
                )),
                Some(("Ubuntu-22.04".into(), "/home/developer/my project".into()))
            );
        }
        assert_eq!(wsl_project("C:\\projects\\tools\\src-tauri"), None);
        assert_eq!(
            wsl_project("\\\\?\\UNC\\WSL.LOCALHOST\\Ubuntu\\home\\dev\\project\\src-tauri"),
            Some(("Ubuntu".into(), "/home/dev/project".into()))
        );
        assert_eq!(wsl_project("/home/developer/tools/src-tauri"), None);
        assert_eq!(wsl_project("\\\\server\\share\\src-tauri"), None);
    }

    #[test]
    fn accepts_legacy_tool_events_without_a_text_offset() {
        let event: AgentEvent = serde_json::from_str(
            r#"{"type":"tool","call":{"id":"one","name":"current_datetime","arguments":"{}","status":"completed","output":"result"}}"#,
        )
        .expect("legacy event");
        let AgentEvent::Tool { call } = event else {
            panic!("tool event expected");
        };
        assert_eq!(call.text_offset_utf16, None);
        assert_eq!(call.started_at_ms, None);
        assert_eq!(call.duration_ms, None);
    }
}
