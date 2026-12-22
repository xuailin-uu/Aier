pub(super) mod agent;
#[cfg(test)]
mod agent_tests;

use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use http::{HeaderName, HeaderValue};
use reqwest::{Url, redirect::Policy};
use rmcp::{
    RoleClient, ServiceExt,
    model::{ClientRequest, ErrorCode, PaginatedRequestParams, PingRequest},
    service::{RunningService, ServiceError},
    transport::{
        TokioChildProcess, Transport,
        streamable_http_client::{
            StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
        },
    },
};
use tokio::{io::AsyncReadExt, sync::mpsc};
use tokio_util::sync::CancellationToken;

use super::{
    bounded_http::BoundedStreamableHttpClient,
    domain::{
        DOCKER_CONTAINER_PREFIX, DOCKER_OWNER_LABEL, MAX_CAPABILITY_BYTES, MAX_CAPABILITY_ITEMS,
        MAX_STORED_ARGUMENTS, McpCapabilityItem, McpCapabilitySnapshot, McpConfigFieldKind,
        McpPluginPathKind, McpPluginTestResult, McpPluginTestStatus, McpTransportKind,
        StoredArgument, StoredCleanupSpec, StoredHeader, StoredInstallSpec, StoredLaunchSpec,
    },
    resolver::{approved_remote_addresses, validate_download_url},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::process_job::ProcessJob,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(30);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const OPERATION_CLEANUP_TIMEOUT: Duration = Duration::from_secs(10);
const DOCKER_COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(65);
// Allow JSON unicode escapes plus the JSON-RPC envelope. Do not preallocate this budget.
const MAX_RESPONSE_BYTES: usize = 6 * agent::MAX_TOOL_RESULT_BYTES + 4 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const LOCAL_PROCESS_MEMORY_BYTES: usize = 512 * 1024 * 1024;
const TRANSPORT_CHANNEL_CAPACITY: usize = 16;
const MAX_PROCESS_PARAMETER_UNITS: usize = 30_000;

#[derive(Clone, Default)]
pub(crate) struct McpRuntime {
    pub(super) challenge: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
}

impl McpRuntime {
    pub async fn test(
        &self,
        spec: &StoredInstallSpec,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
        cancellation: &CancellationToken,
    ) -> McpPluginTestResult {
        let started = Instant::now();
        let operation_cancellation = cancellation.child_token();
        let mut operation = Box::pin(self.execute(spec, config, secrets, &operation_cancellation));
        let result = tokio::select! {
            biased;
            result = &mut operation => result,
            _ = cancellation.cancelled() => {
                operation_cancellation.cancel();
                settle_cancelled_operation(&mut operation).await.map_or_else(
                    || Err(runtime_error("cancelled", "MCP 连接测试已取消")),
                    Err,
                )
            }
            _ = tokio::time::sleep(TEST_TIMEOUT) => {
                operation_cancellation.cancel();
                settle_cancelled_operation(&mut operation).await.map_or_else(
                    || Err(runtime_error("test_timeout", "MCP 连接测试超时")),
                    Err,
                )
            }
        };
        // rmcp may report a closed transport instead of the original HTTP status.
        let result =
            if result.is_err() && self.challenge.lock().is_some() && !cancellation.is_cancelled() {
                Err(runtime_error(
                    "auth_required",
                    "远程服务拒绝访问，请检查密钥、登录状态和账号权限",
                ))
            } else {
                result
            };
        let result = match cleanup_for_spec(spec).await {
            Ok(()) => result,
            Err(error) => Err(error),
        };
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match result {
            Ok(mut result) => {
                result.tested_at = chrono::Utc::now().to_rfc3339();
                result.latency_ms = latency_ms;
                result
            }
            Err(error) => McpPluginTestResult {
                status: if error.code == "mcp_plugin.auth_required" {
                    McpPluginTestStatus::AuthRequired
                } else {
                    McpPluginTestStatus::Failed
                },
                tested_at: chrono::Utc::now().to_rfc3339(),
                latency_ms,
                server_name: None,
                server_version: None,
                protocol_version: None,
                warning: None,
                error_code: Some(error.code),
                error_message: Some(error.message),
                capabilities: McpCapabilitySnapshot::default(),
            },
        }
    }

    async fn execute(
        &self,
        spec: &StoredInstallSpec,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
        cancellation: &CancellationToken,
    ) -> AppResult<McpPluginTestResult> {
        self.execute_operation(
            spec,
            config,
            secrets,
            cancellation,
            agent::SessionOperation::Inspect,
        )
        .await?
        .ok_or_else(|| runtime_error("connection_failed", "MCP 连接测试未返回结果"))
    }

    async fn execute_operation(
        &self,
        spec: &StoredInstallSpec,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
        cancellation: &CancellationToken,
        operation: agent::SessionOperation,
    ) -> AppResult<Option<McpPluginTestResult>> {
        match &spec.launch {
            StoredLaunchSpec::Remote { url, headers } => {
                let rendered_url = render_url_template(url, config, secrets)?;
                let mut rendered_headers = render_headers(headers, config, secrets)?;
                let inspect = matches!(&operation, agent::SessionOperation::Inspect);
                let (url, client) = remote_connection(&rendered_url, inspect).await?;
                let oauth_token = secrets.get("__oauth_access_token").cloned();
                if oauth_token.is_some() {
                    rendered_headers.remove(&http::header::AUTHORIZATION);
                }
                match spec.transport {
                    McpTransportKind::LegacySse => {
                        let transport = LegacySseTransport::connect(
                            client,
                            url,
                            rendered_headers,
                            oauth_token,
                            cancellation,
                            if inspect { Duration::from_secs(10) } else { spec.agent_timeouts.startup() },
                        )
                        .await?;
                        let service = ()
                            .serve_with_ct(transport, cancellation.clone())
                            .await
                            .map_err(|error| classify_connection_error(&error.to_string()))?;
                        agent::operate_and_close(service, cancellation, operation).await
                    }
                    McpTransportKind::StreamableHttp => {
                        let mut custom_headers = HashMap::new();
                        for (name, value) in rendered_headers {
                            custom_headers.insert(name, value);
                        }
                        let mut transport_config =
                            StreamableHttpClientTransportConfig::with_uri(url.as_str())
                                .max_concurrent_requests(2)
                                .control_request_timeout(Duration::from_secs(5))
                                .session_recovery_timeout(Duration::from_secs(5))
                                .max_sse_event_size(MAX_RESPONSE_BYTES)
                                .custom_headers(custom_headers);
                        if let Some(token) = oauth_token {
                            transport_config = transport_config.auth_header(token);
                        }
                        let mut http = BoundedStreamableHttpClient::new(client, MAX_RESPONSE_BYTES);
                        http.challenge = self.challenge.clone();
                        let transport =
                            StreamableHttpClientTransport::with_client(http, transport_config);
                        let service = ()
                            .serve_with_ct(transport, cancellation.clone())
                            .await
                            .map_err(|error| classify_connection_error(&error.to_string()))?;
                        agent::operate_and_close(service, cancellation, operation).await
                    }
                    McpTransportKind::Stdio => Err(runtime_error(
                        "stored_spec_invalid",
                        "已保存的远程 MCP 传输配置无效",
                    )),
                }
            }
            StoredLaunchSpec::Stdio {
                command,
                args,
                environment,
                working_directory,
                cleanup,
            } => {
                if !cfg!(windows) {
                    return Err(runtime_error(
                        "windows_required",
                        "本地 MCP 插件只能在 Windows 桌面应用中运行",
                    ));
                }
                validate_local_command(command)?;
                validate_local_paths(&spec.fields, config, secrets).await?;
                let rendered_args = render_arguments(args, config, secrets)?;
                let rendered_environment = environment
                    .iter()
                    .map(|(name, value)| {
                        Ok((name.clone(), render_template(value, config, secrets)?))
                    })
                    .collect::<AppResult<BTreeMap<_, _>>>()?;
                validate_process_parameters(&rendered_args, &rendered_environment)?;
                run_stdio(
                    command,
                    &rendered_args,
                    &rendered_environment,
                    working_directory.as_deref(),
                    cleanup.as_ref(),
                    cancellation,
                    operation,
                )
                .await
            }
        }
    }
}

async fn run_stdio(
    command: &str,
    args: &[String],
    environment: &BTreeMap<String, String>,
    working_directory: Option<&str>,
    cleanup: Option<&StoredCleanupSpec>,
    cancellation: &CancellationToken,
    operation: agent::SessionOperation,
) -> AppResult<Option<McpPluginTestResult>> {
    if let Some(cleanup) = cleanup {
        cleanup_local_resource(cleanup).await?;
    }
    if cancellation.is_cancelled() {
        return Err(runtime_error("cancelled", "MCP 连接测试已取消"));
    }
    let mut command_builder = tokio::process::Command::new(command);
    command_builder
        .args(args)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    add_minimum_environment(&mut command_builder);
    // Stdio servers resolve their own per-user settings and index caches here.
    for name in ["USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
        if let Some(value) = std::env::var_os(name) {
            command_builder.env(name, value);
        }
    }
    command_builder.envs(environment);
    if let Some(directory) = working_directory {
        if !Path::new(directory).is_absolute() {
            return Err(runtime_error(
                "stored_spec_invalid",
                "本地 MCP 工作目录无效",
            ));
        }
        command_builder.current_dir(directory);
    }
    let (transport, stderr) = TokioChildProcess::builder(command_builder)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            tracing::warn!(%error, "failed to start local MCP process");
            runtime_error("process_start_failed", "无法启动本地 MCP 服务")
        })?;
    let job = ProcessJob::attach_with_process_budget(
        transport.id(),
        Some((8, LOCAL_PROCESS_MEMORY_BYTES)),
    )
    .map_err(|error| {
        tracing::warn!(error_code = %error.code, "failed to attach MCP process job");
        runtime_error("process_isolation_failed", "无法隔离本地 MCP 进程")
    })?;
    let stderr_task = stderr.map(|mut stderr| {
        tokio::spawn(async move {
            let mut tail = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                match stderr.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        tail.extend_from_slice(&chunk[..read]);
                        if tail.len() > MAX_STDERR_BYTES {
                            let excess = tail.len() - MAX_STDERR_BYTES;
                            tail.drain(..excess);
                        }
                    }
                }
            }
            tail
        })
    });
    let result = async {
        let service = ()
            .serve_with_ct(transport, cancellation.clone())
            .await
            .map_err(|error| classify_connection_error(&error.to_string()))?;
        agent::operate_and_close(service, cancellation, operation).await
    }
    .await;
    if result.is_err() {
        job.terminate();
    }
    let process_cleanup =
        tokio::task::spawn_blocking(move || job.terminate_and_wait(CLOSE_TIMEOUT)).await;
    let mut result = result;
    if let Some(mut task) = stderr_task {
        match tokio::time::timeout(CLOSE_TIMEOUT, &mut task).await {
            Ok(Ok(stderr))
                if result
                    .as_ref()
                    .is_err_and(|e| e.code == "mcp_plugin.connection_failed")
                    && String::from_utf8_lossy(&stderr)
                        .contains("codebase-memory-mcp: could not load saved runtime settings") =>
            {
                result = Err(runtime_error(
                    "native_settings_unavailable",
                    "codebase 无法读取其用户缓存目录中的运行设置，请检查目录权限和配置数据库",
                ));
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
            }
            _ => {}
        }
    }
    let result = match process_cleanup {
        Ok(Ok(())) => result,
        Ok(Err(error)) => {
            tracing::warn!(error_code = %error.code, "MCP process cleanup did not settle");
            Err(runtime_error(
                "process_cleanup_failed",
                "本地 MCP 进程未能完整释放",
            ))
        }
        Err(error) => {
            tracing::warn!(%error, "MCP process cleanup worker failed");
            Err(runtime_error(
                "process_cleanup_failed",
                "本地 MCP 进程未能完整释放",
            ))
        }
    };
    if let Some(cleanup) = cleanup {
        cleanup_local_resource(cleanup).await?;
    }
    result
}

async fn settle_cancelled_operation<F>(operation: &mut std::pin::Pin<Box<F>>) -> Option<AppErrorDto>
where
    F: std::future::Future<Output = AppResult<McpPluginTestResult>>,
{
    match tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, operation).await {
        Ok(Err(error)) if error.code == "mcp_plugin.process_cleanup_failed" => Some(error),
        Ok(_) => None,
        Err(_) => {
            tracing::warn!("MCP operation cleanup exceeded its grace period");
            Some(runtime_error(
                "process_cleanup_failed",
                "MCP 连接取消后未能确认资源已释放",
            ))
        }
    }
}

async fn cleanup_for_spec(spec: &StoredInstallSpec) -> AppResult<()> {
    match &spec.launch {
        StoredLaunchSpec::Stdio {
            cleanup: Some(cleanup),
            ..
        } => cleanup_local_resource(cleanup).await,
        _ => Ok(()),
    }
}

async fn cleanup_local_resource(cleanup: &StoredCleanupSpec) -> AppResult<()> {
    match cleanup {
        StoredCleanupSpec::DockerContainer { command, name } => {
            cleanup_docker_container(command, name).await
        }
    }
}

async fn cleanup_docker_container(command: &str, name: &str) -> AppResult<()> {
    validate_local_command(command)?;
    let plugin_id = name
        .strip_prefix(DOCKER_CONTAINER_PREFIX)
        .filter(|value| uuid::Uuid::parse_str(value).is_ok())
        .ok_or_else(|| runtime_error("stored_spec_invalid", "Docker 容器清理配置无效"))?;
    let exact_name = format!("name=^/{name}$");
    let existing = docker_container_ids(command, &[exact_name.as_str()]).await?;
    if existing.is_empty() {
        return Ok(());
    }
    let plugin_label = format!("com.developer-toolbox.mcp-plugin={plugin_id}");
    let owner_filter = format!("label={DOCKER_OWNER_LABEL}");
    let plugin_filter = format!("label={plugin_label}");
    let owned = docker_container_ids(
        command,
        &[
            exact_name.as_str(),
            owner_filter.as_str(),
            plugin_filter.as_str(),
        ],
    )
    .await?;
    if owned != existing {
        return Err(runtime_error(
            "docker_container_conflict",
            "同名 Docker 容器不属于当前 MCP 插件",
        ));
    }
    let removed = run_docker_cli(command, &["container", "rm", "-f", name]).await?;
    if !removed.success {
        return Err(runtime_error(
            "process_cleanup_failed",
            "Docker MCP 容器未能完整释放",
        ));
    }
    let remaining = docker_container_ids(command, &[exact_name.as_str()]).await?;
    if !remaining.is_empty() {
        return Err(runtime_error(
            "process_cleanup_failed",
            "Docker MCP 容器未能完整释放",
        ));
    }
    Ok(())
}

async fn docker_container_ids(command: &str, filters: &[&str]) -> AppResult<Vec<String>> {
    let mut args = vec!["container", "ls", "-aq"];
    for filter in filters {
        args.push("--filter");
        args.push(filter);
    }
    let output = run_docker_cli(command, &args).await?;
    if !output.success {
        return Err(runtime_error(
            "process_cleanup_failed",
            "无法确认 Docker MCP 容器已释放",
        ));
    }
    let text = std::str::from_utf8(&output.stdout)
        .map_err(|_| runtime_error("process_cleanup_failed", "Docker MCP 容器状态无效"))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

struct DockerCliOutput {
    success: bool,
    stdout: Vec<u8>,
}

async fn run_docker_cli(command: &str, args: &[&str]) -> AppResult<DockerCliOutput> {
    let mut process = tokio::process::Command::new(command);
    process
        .args(args)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    add_minimum_environment(&mut process);
    let mut child = process.spawn().map_err(|error| {
        tracing::warn!(%error, "failed to start Docker cleanup command");
        runtime_error("process_cleanup_failed", "无法清理 Docker MCP 容器")
    })?;
    let job = ProcessJob::attach_with_process_budget(child.id(), Some((4, 128 * 1024 * 1024)))
        .map_err(|_| runtime_error("process_isolation_failed", "无法隔离 Docker 清理进程"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut output_task = tokio::spawn(async move {
        tokio::join!(read_bounded_stream(stdout), read_bounded_stream(stderr))
    });
    let status = match tokio::time::timeout(DOCKER_COMMAND_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(_)) => Err(runtime_error(
            "process_cleanup_failed",
            "Docker 清理进程执行失败",
        )),
        Err(_) => {
            job.terminate();
            Err(runtime_error(
                "process_cleanup_failed",
                "Docker 清理进程执行超时",
            ))
        }
    };
    let output = match tokio::time::timeout(CLOSE_TIMEOUT, &mut output_task).await {
        Ok(Ok(output)) => output,
        _ => {
            output_task.abort();
            let _ = output_task.await;
            (Vec::new(), Vec::new())
        }
    };
    let cleanup = tokio::task::spawn_blocking(move || job.terminate_and_wait(CLOSE_TIMEOUT)).await;
    if !matches!(cleanup, Ok(Ok(()))) {
        return Err(runtime_error(
            "process_cleanup_failed",
            "Docker 清理进程未能完整释放",
        ));
    }
    let status = status?;
    Ok(DockerCliOutput {
        success: status.success(),
        stdout: output.0,
    })
}

async fn read_bounded_stream(stream: Option<impl tokio::io::AsyncRead + Unpin>) -> Vec<u8> {
    let Some(mut stream) = stream else {
        return Vec::new();
    };
    let mut output = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = MAX_STDERR_BYTES.saturating_sub(output.len());
                output.extend_from_slice(&chunk[..read.min(remaining)]);
            }
        }
    }
    output
}

async fn inspect_and_close(
    mut service: RunningService<RoleClient, ()>,
    cancellation: &CancellationToken,
) -> AppResult<McpPluginTestResult> {
    let info = service
        .peer_info()
        .ok_or_else(|| runtime_error("handshake_failed", "MCP 服务未返回协商信息"))?;
    let ping_warning = match service
        .send_request(ClientRequest::PingRequest(PingRequest::default()))
        .await
    {
        Ok(_) => None,
        Err(ServiceError::McpError(error)) if error.code == ErrorCode::METHOD_NOT_FOUND => {
            Some("服务未实现 ping，已按兼容模式完成能力检查".to_owned())
        }
        Err(error) => {
            let _ = service.close_with_timeout(CLOSE_TIMEOUT).await;
            return Err(classify_connection_error(&error.to_string()));
        }
    };

    let capabilities = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(runtime_error("cancelled", "MCP 连接测试已取消")),
        result = collect_capabilities(&service, &info.capabilities) => result,
    };
    let close_result = service.close_with_timeout(CLOSE_TIMEOUT).await;
    if close_result.is_err() {
        tracing::warn!("MCP transport did not close cleanly before the deadline");
    }
    let capabilities = capabilities?;
    capabilities.validate()?;
    let server = info.server_info.as_ref();
    Ok(McpPluginTestResult {
        status: McpPluginTestStatus::Healthy,
        tested_at: String::new(),
        latency_ms: 0,
        server_name: server.map(|value| bounded_single_line(&value.name, 512)),
        server_version: server.map(|value| bounded_single_line(&value.version, 512)),
        protocol_version: Some(info.protocol_version.to_string()),
        warning: ping_warning,
        error_code: None,
        error_message: None,
        capabilities,
    })
}

async fn collect_capabilities(
    service: &RunningService<RoleClient, ()>,
    declared: &rmcp::model::ServerCapabilities,
) -> AppResult<McpCapabilitySnapshot> {
    let mut snapshot = McpCapabilitySnapshot::default();
    if declared.tools.is_some() {
        let mut cursor = None;
        loop {
            let result = service
                .list_tools(Some(PaginatedRequestParams::default().with_cursor(cursor)))
                .await
                .map_err(|error| classify_connection_error(&error.to_string()))?;
            for tool in result.tools {
                snapshot.tools.push(McpCapabilityItem {
                    name: bounded_single_line(&tool.name, 512),
                    description: tool
                        .description
                        .as_deref()
                        .map(|value| bounded_text(value, 4096)),
                    uri: None,
                });
                enforce_snapshot_budget(&snapshot)?;
            }
            cursor = result.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    if declared.prompts.is_some() {
        let mut cursor = None;
        loop {
            let result = service
                .list_prompts(Some(PaginatedRequestParams::default().with_cursor(cursor)))
                .await
                .map_err(|error| classify_connection_error(&error.to_string()))?;
            for prompt in result.prompts {
                snapshot.prompts.push(McpCapabilityItem {
                    name: bounded_single_line(&prompt.name, 512),
                    description: prompt
                        .description
                        .as_deref()
                        .map(|value| bounded_text(value, 4096)),
                    uri: None,
                });
                enforce_snapshot_budget(&snapshot)?;
            }
            cursor = result.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    if declared.resources.is_some() {
        let mut cursor = None;
        loop {
            let result = service
                .list_resources(Some(PaginatedRequestParams::default().with_cursor(cursor)))
                .await
                .map_err(|error| classify_connection_error(&error.to_string()))?;
            for resource in result.resources {
                snapshot.resources.push(McpCapabilityItem {
                    name: bounded_single_line(&resource.name, 512),
                    description: resource
                        .description
                        .as_deref()
                        .map(|value| bounded_text(value, 4096)),
                    uri: Some(bounded_single_line(&resource.uri, 4096)),
                });
                enforce_snapshot_budget(&snapshot)?;
            }
            cursor = result.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    if declared.resources.is_some() {
        collect_resource_templates(service, &mut snapshot).await?;
    }
    Ok(snapshot)
}

async fn collect_resource_templates(
    service: &RunningService<RoleClient, ()>,
    snapshot: &mut McpCapabilitySnapshot,
) -> AppResult<()> {
    let mut cursor = None;
    // Bound empty or repeated pages as well as the existing item and byte budgets.
    for page in 0..MAX_CAPABILITY_ITEMS {
        let result = match service
            .list_resource_templates(Some(PaginatedRequestParams::default().with_cursor(cursor)))
            .await
        {
            Ok(result) => result,
            // Older resource servers may not implement the optional template endpoint.
            Err(ServiceError::McpError(error))
                if page == 0 && error.code == ErrorCode::METHOD_NOT_FOUND =>
            {
                return Ok(());
            }
            Err(error) => return Err(classify_connection_error(&error.to_string())),
        };
        for template in result.resource_templates {
            snapshot.resource_templates.push(McpCapabilityItem {
                name: bounded_single_line(&template.name, 512),
                description: template
                    .description
                    .as_deref()
                    .map(|value| bounded_text(value, 4096)),
                uri: Some(bounded_single_line(&template.uri_template, 4096)),
            });
            enforce_snapshot_budget(snapshot)?;
        }
        cursor = result.next_cursor;
        if cursor.is_none() {
            return Ok(());
        }
    }
    Err(runtime_error(
        "capability_limit",
        "MCP 服务公布的能力分页超过安全上限",
    ))
}

fn enforce_snapshot_budget(snapshot: &McpCapabilitySnapshot) -> AppResult<()> {
    if snapshot.total() > MAX_CAPABILITY_ITEMS
        || serde_json::to_vec(snapshot).is_ok_and(|value| value.len() > MAX_CAPABILITY_BYTES)
    {
        return Err(runtime_error(
            "capability_limit",
            "MCP 服务公布的能力数量或大小超过安全上限",
        ));
    }
    Ok(())
}

fn bounded_text(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .take(max_chars)
        .collect()
}

fn bounded_single_line(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max_chars)
        .collect()
}

fn validate_local_command(value: &str) -> AppResult<()> {
    let path = Path::new(value);
    if !path.is_absolute() || value.chars().any(|character| character == '\0') {
        return Err(runtime_error(
            "stored_spec_invalid",
            "本地 MCP 启动程序路径无效",
        ));
    }
    Ok(())
}

async fn validate_local_paths(
    fields: &[super::domain::McpConfigField],
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> AppResult<()> {
    for field in fields
        .iter()
        .filter(|field| field.kind == McpConfigFieldKind::Path)
    {
        let value = config
            .get(&field.id)
            .or_else(|| secrets.get(&field.id))
            .map(String::as_str)
            .unwrap_or_default();
        if value.is_empty() {
            continue;
        }
        let path = Path::new(value);
        if !path.is_absolute() {
            return Err(runtime_error("path_invalid", "MCP 授权路径无效"));
        }
        let source = tokio::fs::symlink_metadata(path)
            .await
            .map_err(|_| runtime_error("path_invalid", "MCP 授权路径不存在"))?;
        if runtime_path_is_reparse_point(&source) {
            return Err(runtime_error(
                "path_invalid",
                "MCP 授权路径不能是符号链接或重解析点",
            ));
        }
        let canonical = tokio::fs::canonicalize(path)
            .await
            .map_err(|_| runtime_error("path_invalid", "MCP 授权路径无效"))?;
        let metadata = tokio::fs::metadata(&canonical)
            .await
            .map_err(|_| runtime_error("path_invalid", "MCP 授权路径不存在"))?;
        let correct_kind = match field.path_kind {
            Some(McpPluginPathKind::File) => metadata.is_file(),
            Some(McpPluginPathKind::Directory) => metadata.is_dir(),
            None => false,
        };
        if canonical != path || !correct_kind {
            return Err(runtime_error(
                "path_invalid",
                "MCP 授权路径已变更或类型不匹配",
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn runtime_path_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn runtime_path_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

pub(crate) fn render_url_template(
    template: &str,
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> AppResult<String> {
    let mut rendered = template.to_owned();
    for id in template_placeholders(template)? {
        let value = lookup_value(&id, config, secrets);
        rendered = rendered.replace(&format!("{{{id}}}"), &percent_encode(value));
    }
    Ok(rendered)
}

fn render_headers(
    templates: &BTreeMap<String, StoredHeader>,
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> AppResult<HashMap<HeaderName, HeaderValue>> {
    let mut headers = HashMap::new();
    for (name, header) in templates {
        if !header.include_if.iter().all(|field| {
            config
                .get(field)
                .or_else(|| secrets.get(field))
                .is_some_and(|value| !value.is_empty())
        }) {
            continue;
        }
        let name: HeaderName = name
            .parse()
            .map_err(|_| runtime_error("header_invalid", "MCP 请求头名称无效"))?;
        let mut rendered = render_template(&header.value, config, secrets)?;
        if name == http::header::AUTHORIZATION
            && header.value.starts_with("Bearer {")
            && rendered
                .get(..14)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Bearer Bearer "))
        {
            rendered.drain(..7);
        }
        if rendered.is_empty() {
            continue;
        }
        let value: HeaderValue = rendered
            .parse()
            .map_err(|_| runtime_error("header_invalid", "MCP 请求头值无效"))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

fn render_template(
    template: &str,
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> AppResult<String> {
    let mut rendered = template.to_owned();
    for id in template_placeholders(template)? {
        rendered = rendered.replace(&format!("{{{id}}}"), lookup_value(&id, config, secrets));
    }
    Ok(rendered)
}

fn render_arguments(
    arguments: &[StoredArgument],
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> AppResult<Vec<String>> {
    if arguments.len() > MAX_STORED_ARGUMENTS {
        return Err(runtime_error(
            "argument_limit",
            "MCP 本地启动参数超过安全上限",
        ));
    }
    let mut rendered = Vec::with_capacity(arguments.len());
    for argument in arguments {
        let enabled = argument.include_if.iter().all(|field| {
            config
                .get(field)
                .or_else(|| secrets.get(field))
                .is_some_and(|value| !value.is_empty())
        });
        if enabled {
            rendered.push(render_template(&argument.value, config, secrets)?);
        }
    }
    Ok(rendered)
}

fn validate_process_parameters(
    args: &[String],
    environment: &BTreeMap<String, String>,
) -> AppResult<()> {
    let argument_units = args.iter().try_fold(0_usize, |total, value| {
        if value.chars().any(|character| character == '\0') {
            return Err(runtime_error("argument_invalid", "MCP 本地启动参数无效"));
        }
        Ok(total.saturating_add(value.encode_utf16().count() + 1))
    })?;
    let environment_units =
        environment
            .iter()
            .try_fold(0_usize, |total, (name, value)| {
                if name.is_empty()
                    || name.contains('=')
                    || name.chars().any(|character| character == '\0')
                    || value.chars().any(|character| character == '\0')
                {
                    return Err(runtime_error("environment_invalid", "MCP 本地环境变量无效"));
                }
                Ok(total
                    .saturating_add(name.encode_utf16().count() + value.encode_utf16().count() + 2))
            })?;
    if argument_units > MAX_PROCESS_PARAMETER_UNITS
        || environment_units > MAX_PROCESS_PARAMETER_UNITS
    {
        return Err(runtime_error(
            "argument_limit",
            "MCP 本地启动参数或环境变量超过安全上限",
        ));
    }
    Ok(())
}

fn template_placeholders(value: &str) -> AppResult<Vec<String>> {
    let mut ids = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(runtime_error("stored_spec_invalid", "MCP 配置模板无效"));
        };
        let id = &after[..end];
        if id.is_empty() || id.len() > 128 {
            return Err(runtime_error("stored_spec_invalid", "MCP 配置模板无效"));
        }
        if !ids.iter().any(|value| value == id) {
            ids.push(id.to_owned());
        }
        rest = &after[end + 1..];
    }
    if rest.contains('}') {
        return Err(runtime_error("stored_spec_invalid", "MCP 配置模板无效"));
    }
    Ok(ids)
}

fn lookup_value<'a>(
    id: &str,
    config: &'a BTreeMap<String, String>,
    secrets: &'a BTreeMap<String, String>,
) -> &'a str {
    config
        .get(id)
        .or_else(|| secrets.get(id))
        .map(String::as_str)
        .unwrap_or_default()
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .flat_map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                vec![char::from(byte)]
            } else {
                format!("%{byte:02X}").chars().collect()
            }
        })
        .collect()
}

async fn remote_connection(value: &str, inspect: bool) -> AppResult<(Url, reqwest::Client)> {
    #[cfg(test)]
    if let Ok(pair) = super::install_matrix::REMOTE.try_with(|remote| remote.connect(value)) {
        return Ok(pair);
    }
    let url = guarded_remote_url(value).await?;
    let client = guarded_http_client(&url, inspect).await?;
    Ok((url, client))
}

async fn guarded_remote_url(value: &str) -> AppResult<Url> {
    validate_download_url(value)?;
    let url =
        Url::parse(value).map_err(|_| runtime_error("remote_url_invalid", "远程 MCP 地址无效"))?;
    let host = url
        .host_str()
        .ok_or_else(|| runtime_error("remote_url_invalid", "远程 MCP 地址无效"))?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| runtime_error("dns_failed", "无法解析远程 MCP 地址"))?
        .collect::<Vec<_>>();
    if approved_remote_addresses(addresses).is_empty() {
        return Err(runtime_error(
            "remote_address_blocked",
            "远程 MCP 地址指向受限网络",
        ));
    }
    Ok(url)
}

async fn guarded_http_client(url: &Url, inspect: bool) -> AppResult<reqwest::Client> {
    let host = url
        .host_str()
        .ok_or_else(|| runtime_error("remote_url_invalid", "远程 MCP 地址无效"))?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| runtime_error("dns_failed", "无法解析远程 MCP 地址"))?
        .collect::<Vec<SocketAddr>>();
    let addresses = approved_remote_addresses(addresses);
    if addresses.is_empty() {
        return Err(runtime_error(
            "remote_address_blocked",
            "远程 MCP 地址指向受限网络",
        ));
    }
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .pool_max_idle_per_host(0)
        .resolve_to_addrs(host, &addresses);
    let client = if inspect { client.timeout(REQUEST_TIMEOUT) } else { client };
    client.build()
        .map_err(|_| runtime_error("client_failed", "无法初始化 MCP 网络客户端"))
}

fn add_minimum_environment(command: &mut tokio::process::Command) {
    for name in ["SystemRoot", "WINDIR", "COMSPEC", "TEMP", "TMP", "PATHEXT"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

fn classify_connection_error(detail: &str) -> AppErrorDto {
    let lowered = detail.to_ascii_lowercase();
    tracing::warn!("MCP connection failed");
    if lowered.contains("401")
        || lowered.contains("403")
        || lowered.contains("unauthorized")
        || lowered.contains("forbidden")
        || lowered.contains("authorization")
        || lowered.contains("auth required")
        || lowered.contains("insufficient scope")
    {
        runtime_error("auth_required", "MCP 服务需要登录或有效凭据")
    } else {
        runtime_error("connection_failed", "无法连接 MCP 服务")
    }
}

fn runtime_error(suffix: &'static str, message: &'static str) -> AppErrorDto {
    AppErrorDto::new(format!("mcp_plugin.{suffix}"), message)
}

#[derive(Debug, thiserror::Error)]
enum LegacySseError {
    #[error("legacy SSE connection failed")]
    Connection,
}

struct LegacySseTransport {
    client: reqwest::Client,
    post_url: Url,
    headers: HashMap<HeaderName, HeaderValue>,
    oauth_token: Option<String>,
    receiver: mpsc::Receiver<rmcp::service::RxJsonRpcMessage<RoleClient>>,
    cancellation: CancellationToken,
    reader_task: Option<tokio::task::JoinHandle<()>>,
}

impl LegacySseTransport {
    async fn connect(
        client: reqwest::Client,
        sse_url: Url,
        headers: HashMap<HeaderName, HeaderValue>,
        oauth_token: Option<String>,
        cancellation: &CancellationToken,
        endpoint_timeout: Duration,
    ) -> AppResult<Self> {
        let mut request = client
            .get(sse_url.clone())
            .header(http::header::ACCEPT, "text/event-stream");
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        if let Some(token) = oauth_token.as_deref() {
            request = request.bearer_auth(token);
        }
        let response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(runtime_error("cancelled", "MCP 连接测试已取消")),
            result = request.send() => result.map_err(|error| classify_connection_error(&error.to_string()))?,
        };
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            || response.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Err(runtime_error("auth_required", "MCP 服务需要登录或有效凭据"));
        }
        if !response.status().is_success()
            || !response
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with("text/event-stream"))
        {
            return Err(runtime_error("connection_failed", "无法建立旧版 SSE 连接"));
        }
        let (messages_tx, messages_rx) = mpsc::channel(TRANSPORT_CHANNEL_CAPACITY);
        let (endpoint_tx, endpoint_rx) = tokio::sync::oneshot::channel();
        let stream_cancellation = cancellation.child_token();
        let stream_token = stream_cancellation.clone();
        let base_url = sse_url.clone();
        let mut reader_task = tokio::spawn(async move {
            read_legacy_sse(response, base_url, endpoint_tx, messages_tx, stream_token).await;
        });
        let post_url_result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(runtime_error("cancelled", "MCP 连接测试已取消")),
            result = tokio::time::timeout(endpoint_timeout, endpoint_rx) => {
                match result {
                    Ok(Ok(result)) => result,
                    Ok(Err(_)) => Err(runtime_error("connection_failed", "旧版 SSE 连接意外关闭")),
                    Err(_) => Err(runtime_error("connection_failed", "旧版 SSE 服务未返回消息端点")),
                }
            }
        };
        let post_url = match post_url_result {
            Ok(post_url) => post_url,
            Err(error) => {
                stream_cancellation.cancel();
                settle_reader_task(&mut reader_task).await;
                return Err(error);
            }
        };
        Ok(Self {
            client,
            post_url,
            headers,
            oauth_token,
            receiver: messages_rx,
            cancellation: stream_cancellation,
            reader_task: Some(reader_task),
        })
    }
}

impl Drop for LegacySseTransport {
    fn drop(&mut self) {
        self.cancellation.cancel();
        if let Some(task) = self.reader_task.as_ref() {
            task.abort();
        }
    }
}

impl Transport<RoleClient> for LegacySseTransport {
    type Error = LegacySseError;

    fn send(
        &mut self,
        item: rmcp::service::TxJsonRpcMessage<RoleClient>,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        let client = self.client.clone();
        let url = self.post_url.clone();
        let headers = self.headers.clone();
        let token = self.oauth_token.clone();
        async move {
            let mut request = client.post(url).json(&item);
            for (name, value) in headers {
                request = request.header(name, value);
            }
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request
                .send()
                .await
                .map_err(|_| LegacySseError::Connection)?;
            if response.status().is_success() {
                Ok(())
            } else {
                Err(LegacySseError::Connection)
            }
        }
    }

    async fn receive(&mut self) -> Option<rmcp::service::RxJsonRpcMessage<RoleClient>> {
        self.receiver.recv().await
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.cancellation.cancel();
        self.receiver.close();
        if let Some(mut task) = self.reader_task.take() {
            settle_reader_task(&mut task).await;
        }
        Ok(())
    }
}

async fn settle_reader_task(task: &mut tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(CLOSE_TIMEOUT, &mut *task)
        .await
        .is_err()
    {
        task.abort();
        let _ = task.await;
    }
}

async fn read_legacy_sse(
    mut response: reqwest::Response,
    base_url: Url,
    endpoint_tx: tokio::sync::oneshot::Sender<AppResult<Url>>,
    messages: mpsc::Sender<rmcp::service::RxJsonRpcMessage<RoleClient>>,
    cancellation: CancellationToken,
) {
    let mut endpoint_tx = Some(endpoint_tx);
    let mut pending = Vec::<u8>::new();
    let mut event_name = String::new();
    let mut data_lines = Vec::<String>::new();
    let mut event_bytes = 0_usize;
    'stream: loop {
        let next = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            result = response.chunk() => result,
        };
        let Ok(Some(chunk)) = next else { break };
        // Previous chunks have already been scanned up to the unfinished line.
        let mut scanned = pending.len();
        pending.extend_from_slice(&chunk);
        if pending.len() > MAX_RESPONSE_BYTES {
            if let Some(sender) = endpoint_tx.take() {
                let _ = sender.send(Err(runtime_error(
                    "response_too_large",
                    "旧版 SSE 响应超过大小上限",
                )));
            }
            break;
        }
        while let Some(offset) = pending[scanned..].iter().position(|byte| *byte == b'\n') {
            let mut line = pending.drain(..=scanned + offset).collect::<Vec<_>>();
            scanned = 0;
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let Ok(line) = String::from_utf8(line) else {
                break 'stream;
            };
            if line.is_empty() {
                let data = data_lines.join("\n");
                if event_name == "endpoint" {
                    if let Some(sender) = endpoint_tx.take() {
                        let _ = sender.send(validate_legacy_endpoint(&base_url, &data));
                    }
                } else if (event_name.is_empty() || event_name == "message") && !data.is_empty() {
                    let parsed = serde_json::from_str(&data);
                    match parsed {
                        Ok(message) => {
                            if messages.send(message).await.is_err() {
                                return;
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "legacy SSE returned malformed JSON-RPC");
                            return;
                        }
                    }
                }
                event_name.clear();
                data_lines.clear();
                event_bytes = 0;
            } else if let Some(value) = line.strip_prefix("event:") {
                event_name = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("data:") {
                let value = value.trim_start();
                event_bytes = event_bytes.saturating_add(value.len());
                if event_bytes > MAX_RESPONSE_BYTES {
                    if let Some(sender) = endpoint_tx.take() {
                        let _ = sender.send(Err(runtime_error(
                            "response_too_large",
                            "旧版 SSE 事件超过大小上限",
                        )));
                    }
                    break 'stream;
                }
                data_lines.push(value.to_owned());
            }
        }
    }
    if let Some(sender) = endpoint_tx.take() {
        let _ = sender.send(Err(runtime_error(
            "connection_failed",
            "旧版 SSE 连接在返回消息端点前关闭",
        )));
    }
}

fn validate_legacy_endpoint(base: &Url, value: &str) -> AppResult<Url> {
    let endpoint = base
        .join(value)
        .map_err(|_| runtime_error("legacy_endpoint_invalid", "旧版 SSE 消息端点无效"))?;
    let same_origin = endpoint.scheme() == base.scheme()
        && endpoint.host_str() == base.host_str()
        && endpoint.port_or_known_default() == base.port_or_known_default();
    if !same_origin || endpoint.scheme() != "https" || endpoint.fragment().is_some() {
        return Err(runtime_error(
            "legacy_endpoint_invalid",
            "旧版 SSE 消息端点必须与连接地址同源",
        ));
    }
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn template_fixture(
        error_code: Option<i32>,
        mut snapshot: McpCapabilitySnapshot,
    ) -> AppResult<McpCapabilitySnapshot> {
        use serde_json::json;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (client, server) = tokio::io::duplex(16 * 1024);
        let server = tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(server);
            let mut lines = BufReader::new(read).lines();
            while let Some(line) = lines.next_line().await.expect("fixture request") {
                let request: serde_json::Value = serde_json::from_str(&line).expect("request JSON");
                let Some(id) = request.get("id") else {
                    continue;
                };
                let mut response = json!({"jsonrpc": "2.0", "id": id});
                match request["method"].as_str().expect("method") {
                    "initialize" => {
                        response["result"] = json!({"protocolVersion": "2025-03-26",
                        "capabilities": {"resources": {}}, "serverInfo": {"name": "fixture", "version": "1"}})
                    }
                    "resources/templates/list" => {
                        if let Some(code) = error_code {
                            response["error"] = json!({"code": code, "message": "fixture error"});
                        } else if request["params"]["cursor"] == "second" {
                            response["result"] = json!({"resourceTemplates": [{"name": "second", "uriTemplate": "test://second/{id}"}]});
                        } else {
                            response["result"] = json!({"resourceTemplates": [{"name": "first", "uriTemplate": "test://first/{id}"}], "nextCursor": "second"});
                        }
                    }
                    method => panic!("unexpected method: {method}"),
                }
                let mut bytes = serde_json::to_vec(&response).expect("response JSON");
                bytes.push(b'\n');
                if write.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let mut service = ().serve(client).await.expect("handshake");
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            collect_resource_templates(&service, &mut snapshot),
        )
        .await
        .expect("bounded discovery");
        service
            .close_with_timeout(CLOSE_TIMEOUT)
            .await
            .expect("close service");
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .expect("fixture stopped")
            .expect("fixture task");
        result.map(|()| snapshot)
    }

    #[tokio::test]
    async fn resource_templates_collect_pages_and_preserve_uri_templates() {
        let snapshot = template_fixture(None, McpCapabilitySnapshot::default())
            .await
            .expect("templates");
        assert_eq!(snapshot.resource_templates.len(), 2);
        assert_eq!(
            snapshot.resource_templates[1].uri.as_deref(),
            Some("test://second/{id}")
        );
    }

    #[tokio::test]
    async fn resource_templates_accept_missing_method_but_surface_real_errors() {
        assert!(
            template_fixture(Some(-32601), McpCapabilitySnapshot::default())
                .await
                .expect("legacy server")
                .resource_templates
                .is_empty()
        );
        assert!(
            template_fixture(Some(-32603), McpCapabilitySnapshot::default())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn resource_templates_share_the_total_capability_budget() {
        let snapshot = McpCapabilitySnapshot {
            tools: vec![
                McpCapabilityItem {
                    name: "tool".into(),
                    description: None,
                    uri: None
                };
                MAX_CAPABILITY_ITEMS
            ],
            ..Default::default()
        };
        assert_eq!(
            template_fixture(None, snapshot)
                .await
                .expect_err("shared item limit")
                .code,
            "mcp_plugin.capability_limit"
        );
    }

    #[test]
    fn url_values_are_percent_encoded_but_header_values_are_not() {
        let config = BTreeMap::from([("tenant".into(), "hello/world".into())]);
        let secrets = BTreeMap::from([("token".into(), "abc.def".into())]);
        assert_eq!(
            render_url_template("https://example.com/{tenant}", &config, &secrets)
                .expect("render URL"),
            "https://example.com/hello%2Fworld"
        );
        assert_eq!(
            render_template("Bearer {token}", &config, &secrets).expect("render header"),
            "Bearer abc.def"
        );
    }

    #[test]
    fn legacy_post_endpoint_must_be_same_origin() {
        let base = Url::parse("https://example.com/sse").expect("base URL");
        assert!(validate_legacy_endpoint(&base, "/messages").is_ok());
        assert!(validate_legacy_endpoint(&base, "https://evil.example/messages").is_err());
    }

    #[test]
    fn optional_named_arguments_are_omitted_as_a_pair() {
        let arguments = [
            StoredArgument {
                value: "--project".into(),
                include_if: vec!["project".into()],
            },
            StoredArgument {
                value: "{project}".into(),
                include_if: vec!["project".into()],
            },
            StoredArgument::literal("--read-only"),
        ];
        assert_eq!(
            render_arguments(&arguments, &BTreeMap::new(), &BTreeMap::new())
                .expect("render omitted option"),
            ["--read-only"]
        );
        assert_eq!(
            render_arguments(
                &arguments,
                &BTreeMap::from([("project".into(), "demo".into())]),
                &BTreeMap::new(),
            )
            .expect("render configured option"),
            ["--project", "demo", "--read-only"]
        );
    }

    #[test]
    fn optional_secret_headers_are_omitted_until_configured() {
        let headers = BTreeMap::from([(
            "Authorization".into(),
            StoredHeader {
                value: "Bearer {token}".into(),
                include_if: vec!["token".into()],
            },
        )]);
        assert!(
            render_headers(&headers, &BTreeMap::new(), &BTreeMap::new())
                .expect("optional header")
                .is_empty()
        );
        let rendered = render_headers(
            &headers,
            &BTreeMap::new(),
            &BTreeMap::from([("token".into(), "secret".into())]),
        )
        .expect("configured header");
        assert_eq!(
            rendered
                .get(&http::header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer secret")
        );
    }

    #[test]
    fn process_and_template_bounds_are_enforced() {
        assert!(render_template("{missing", &BTreeMap::new(), &BTreeMap::new()).is_err());
        assert!(
            validate_process_parameters(
                &["x".repeat(MAX_PROCESS_PARAMETER_UNITS)],
                &BTreeMap::new()
            )
            .is_err()
        );
        assert!(
            validate_process_parameters(
                &[],
                &BTreeMap::from([("INVALID=NAME".into(), "value".into())]),
            )
            .is_err()
        );
    }
}
