//! The desktop host owns MCP transports. The agent receives schemas and a private RPC.
use std::collections::HashSet;

use futures::StreamExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use super::super::runtime::agent::{
    AgentChannels, MAX_TOOL_ARGUMENT_BYTES, ToolRequest,
};
use super::*;

pub(crate) use super::super::runtime::agent::{AgentMcpTool, McpToolReply};
// More selections must not multiply startup latency without a whole-session bound.
const SESSION_STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const TOOL_CALL_CHANNEL_CAPACITY: usize = 16;

fn is_cleanup_error(error: &AppErrorDto) -> bool {
    matches!(
        error.code.as_str(),
        "mcp_plugin.cleanup_timeout"
            | "mcp_plugin.cleanup_failed"
            | "mcp_plugin.process_cleanup_failed"
    )
}

pub(crate) fn validate_agent_plugin_ids(ids: &[String]) -> AppResult<()> {
    if ids.len() > MAX_INSTALLED_PLUGINS {
        return Err(invalid_request("所选 MCP 服务超过已安装服务容量"));
    }
    let mut unique = HashSet::new();
    for id in ids {
        validate_plugin_id(id)?;
        if !unique.insert(id) {
            return Err(invalid_request("MCP 服务选择重复"));
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Client {
    id: String,
    display_name: String,
    requests: Option<mpsc::Sender<ToolRequest>>,
}

pub(crate) struct AgentMcpSession {
    repository: McpPluginRepository,
    page_service: Option<McpPluginService>,
    cancellation: CancellationToken,
    clients: Vec<Client>,
    tools: Vec<AgentMcpTool>,
    routes: HashMap<String, (usize, String)>,
}

// A turn holds only request senders. Only the connection owner can close workers.
pub(super) struct ConnectedMcpSession {
    session: AgentMcpSession,
    workers: Vec<JoinHandle<AppResult<()>>>,
    peers: Vec<rmcp::service::Peer<rmcp::RoleClient>>,
}

impl std::ops::Deref for ConnectedMcpSession {
    type Target = AgentMcpSession;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl Drop for ConnectedMcpSession {
    fn drop(&mut self) {
        // Even if the parent future is dropped, registered workers retain ownership
        // until transport/process cleanup completes. No fresh connection is retried.
        self.cancellation.cancel();
    }
}

impl AgentMcpSession {
    pub(crate) fn tools(&self) -> &[AgentMcpTool] {
        &self.tools
    }

    pub(crate) fn model_tools(&self) -> Value {
        // Large catalogs cross the private pipe as searchable metadata. Keep the complete
        // validators and schemas with the authorized host session.
        let defer = self.page_service.is_some() || self.tools.len() > 32 || self.tools.iter().map(|tool| {
            tool.description.len() + tool.input_schema.to_string().len()
        }).sum::<usize>() > 512 * 1024;
        serde_json::json!(self.tools.iter().map(|tool| {
            let mut item = serde_json::json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": if defer { serde_json::json!({}) } else { tool.input_schema.clone() },
            });
            if defer {
                item["deferred"] = serde_json::json!(true);
            }
            if let Some((service_name, tool_name)) = self.tool_names(&tool.name) {
                item["serviceName"] = serde_json::json!(service_name);
                item["toolName"] = serde_json::json!(tool_name);
            }
            item
        }).collect::<Vec<_>>())
    }

    pub(crate) async fn tool_schema(&self, alias: &str) -> AppResult<Value> {
        if let Some(service) = &self.page_service {
            let (index, _) = self.routes.get(alias).ok_or_else(|| {
                AppErrorDto::new("mcp_plugin.tool_not_allowed", "本轮未授权读取该 MCP 工具定义")
            })?;
            let session = service.page_tool_session(&self.clients[*index].id, &self.cancellation).await?;
            return session.as_ref().and_then(|session| session.connected_schema(alias)).ok_or_else(|| {
                AppErrorDto::new("mcp_plugin.tool_not_allowed", "MCP 服务当前未提供该工具")
            });
        }
        self.connected_schema(alias).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "本轮未授权读取该 MCP 工具定义")
        })
    }

    fn connected_schema(&self, alias: &str) -> Option<Value> {
        self.tools.iter().find(|tool| tool.name == alias).map(|tool| tool.input_schema.clone())
    }

    pub(crate) fn tool_names(&self, alias: &str) -> Option<(&str, &str)> {
        let (index, original) = self.routes.get(alias)?;
        Some((&self.clients[*index].display_name, original))
    }

    pub(crate) async fn github_write(
        &self,
        name: &str,
        arguments: &Value,
    ) -> AppResult<Option<(&'static str, String)>> {
        let Some((index, original)) = self.routes.get(name) else {
            return Ok(None);
        };
        let title = match original.as_str() {
            "create_pull_request" => "在 GitHub 创建 PR",
            "merge_pull_request" => "合并 GitHub PR",
            "update_pull_request" => "修改 GitHub PR",
            "pull_request_review_write" | "add_comment_to_pending_review" => "写入 GitHub PR 审查",
            "issue_write" | "add_issue_comment" => "写入 GitHub Issue",
            "create_branch" => "创建 GitHub 远端分支",
            "create_or_update_file" | "push_files" | "delete_file" => {
                "直接提交 GitHub 远端文件变更"
            }
            _ => return Ok(None),
        };
        let record = self.repository.get(&self.clients[*index].id).await?;
        let official = record.canonical_name == "io.github.github/github-mcp-server"
            || matches!(&record.install_spec.launch, StoredLaunchSpec::Remote { url, .. }
                if reqwest::Url::parse(url).is_ok_and(|url| url.host_str() == Some("api.githubcopilot.com")));
        if !official {
            return Ok(None);
        }
        let text_present = |field: &str| {
            arguments[field]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        };
        if !text_present("owner") || !text_present("repo") {
            return Err(invalid_request("GitHub 写入需要明确的仓库"));
        }
        if original == "create_pull_request"
            && (!text_present("head") || !text_present("base") || !arguments["draft"].is_boolean())
        {
            return Err(invalid_request(
                "创建 PR 需要明确的 head、base 和 draft 状态",
            ));
        }
        if original == "merge_pull_request"
            && (!arguments["expectedHeadSha"]
                .as_str()
                .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                || !matches!(
                    arguments["merge_method"].as_str(),
                    Some("merge" | "squash" | "rebase")
                ))
        {
            return Err(invalid_request(
                "合并 PR 需要指定合并方式与已核对的 expectedHeadSha",
            ));
        }
        if matches!(
            original.as_str(),
            "create_or_update_file" | "push_files" | "delete_file"
        ) && !text_present("branch")
        {
            return Err(invalid_request("远端文件提交需要明确的分支"));
        }
        let details = serde_json::to_string_pretty(arguments)
            .map_err(|_| invalid_request("无法展示 GitHub 写入参数"))?;
        Ok(Some((title, details)))
    }

    pub(crate) async fn call(&self, name: &str, arguments: Value) -> AppResult<McpToolReply> {
        if let Some(service) = &self.page_service {
            let (index, _) = self.routes.get(name).ok_or_else(|| {
                AppErrorDto::new("mcp_plugin.tool_not_allowed", "未选择该 MCP 工具所属的服务")
            })?;
            let session = service.page_tool_session(&self.clients[*index].id, &self.cancellation).await?;
            let connected = session.as_ref().ok_or_else(stopped)?;
            return tokio::select! {
                biased;
                _ = self.cancellation.cancelled() => Err(operation_cancelled()),
                result = connected.call_connected(name, arguments) => result,
            };
        }
        self.call_connected(name, arguments).await
    }

    async fn call_connected(&self, name: &str, arguments: Value) -> AppResult<McpToolReply> {
        let (index, original_name) = self.routes.get(name).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "未选择该 MCP 工具所属的服务")
        })?;
        let client = &self.clients[*index];
        let record = self.repository.get(&client.id).await?;
        if !record.enabled || self.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("mcp_plugin.disabled", "MCP 服务已关闭"));
        }
        if !arguments.is_object()
            || serde_json::to_vec(&arguments)
                .map_or(true, |bytes| bytes.len() > MAX_TOOL_ARGUMENT_BYTES)
        {
            return Err(invalid_request("MCP 工具参数无效或超过上限"));
        }
        let (reply, result) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + record.install_spec.agent_timeouts.call();
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(operation_cancelled()),
            outcome = tokio::time::timeout_at(deadline, async {
                client.requests.as_ref().ok_or_else(stopped)?
                    .send(ToolRequest {
                        name: original_name.clone(),
                        arguments,
                        deadline,
                        reply,
                    })
                    .await
                    .map_err(|_| {
                        AppErrorDto::new("mcp_plugin.connection_closed", "MCP 连接已关闭")
                    })?;
                result
                    .await
                    .map_err(|_| AppErrorDto::new("mcp_plugin.connection_closed", "MCP 连接已关闭"))?
            }) => outcome
                .map_err(|_| AppErrorDto::new("mcp_plugin.tool_timeout", "MCP 工具调用超时"))?,
        }
    }
}

impl ConnectedMcpSession {
    pub(super) async fn close(&mut self) -> AppResult<()> {
        self.cancellation.cancel();
        let workers = std::mem::take(&mut self.workers);
        let results = tokio::time::timeout(
            OPERATION_CLEANUP_TIMEOUT,
            futures::future::join_all(workers),
        )
        .await
        .map_err(|_| AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 工具连接释放超时"))?;
        for result in results {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) if error.code == "mcp_plugin.cancelled" => {}
                Ok(Err(error)) => return Err(error),
                Err(_) => {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.cleanup_failed",
                        "MCP 工具任务异常结束",
                    ));
                }
            }
        }
        Ok(())
    }
}

type ConnectionGate = tokio::sync::Mutex<Option<ConnectedMcpSession>>;

#[derive(Default)]
pub(super) struct ChatPage {
    revision: u64,
    plugins: HashMap<String, Arc<PagePlugin>>,
    runs: HashMap<String, (Arc<PagePlugin>, usize)>,
    // Rapid close/reopen must pass the same release barrier for a service.
    gates: HashMap<String, std::sync::Weak<ConnectionGate>>,
}

// Cloning the service shares this lease. Only the last reference to one run
// releases its grants. The underlying transport never holds its own lease.
pub(super) struct ScopedPlugins {
    selected: HashMap<String, Arc<PagePlugin>>,
    owner: std::sync::Weak<Inner>,
    team: bool,
}

impl Drop for ScopedPlugins {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            let mut page = owner.chat_page.lock();
            for id in self.selected.keys() {
                page.release_run(id);
            }
        }
    }
}

impl ChatPage {
    pub(super) fn in_use(&self, id: &str) -> bool {
        self.runs.contains_key(id)
    }

    fn release_run(&mut self, id: &str) {
        let Some((_, count)) = self.runs.get_mut(id) else { return; };
        *count -= 1;
        if *count == 0 && let Some((slot, _)) = self.runs.remove(id) && !self.plugins.contains_key(id) {
            slot.lifetime.cancel();
        }
    }

    fn new_slot(&mut self, id: &str, stopped: &CancellationToken, blocking_slots: &Arc<Semaphore>) -> Arc<PagePlugin> {
        if let Some((slot, _)) = self.runs.get(id) {
            return slot.clone();
        }
        let connection = self.gates.get(id)
            .and_then(std::sync::Weak::upgrade)
            .unwrap_or_default();
        self.gates.insert(id.to_owned(), Arc::downgrade(&connection));
        Arc::new(PagePlugin {
            lifetime: stopped.child_token(),
            blocking_slots: blocking_slots.clone(),
            connection,
        })
    }

    fn acquire_run(
        &mut self,
        ids: &[String],
        stopped: &CancellationToken,
        independent: Option<&Arc<Semaphore>>,
    ) -> HashMap<String, Arc<PagePlugin>> {
        self.gates.retain(|_, gate| gate.strong_count() > 0);
        let mut selected = HashMap::with_capacity(ids.len());
        for id in ids {
            if selected.contains_key(id) { continue; }
            // An ordinary turn may only pin services actually selected by its page.
            // The team and recovered journal supply their own prevalidated grant.
            let slot = self.plugins.get(id).cloned()
                .or_else(|| independent.map(|slots| self.new_slot(id, stopped, slots)));
            if let Some(slot) = slot {
                self.runs.entry(id.clone()).or_insert_with(|| (slot.clone(), 0)).1 += 1;
                selected.insert(id.clone(), slot);
            }
        }
        selected
    }
}

pub(super) struct PagePlugin {
    pub(super) lifetime: CancellationToken,
    blocking_slots: Arc<Semaphore>,
    pub(super) connection: Arc<ConnectionGate>,
}

impl PagePlugin {
    pub(super) async fn connect<'a>(
        &self,
        service: &McpPluginService,
        id: &str,
        owner: &'a mut Option<ConnectedMcpSession>,
        deadline: tokio::time::Instant,
    ) -> AppResult<&'a ConnectedMcpSession> {
        if self.lifetime.is_cancelled() {
            return Err(operation_cancelled());
        }
        if owner.as_ref().is_some_and(|session| {
            session.cancellation.is_cancelled()
                || session.peers.iter().any(|peer| peer.is_transport_closed())
                || session
                    .clients
                    .iter()
                    .any(|client| client.requests.as_ref().is_none_or(mpsc::Sender::is_closed))
        }) && let Some(mut stale) = owner.take()
        {
            stale.close().await?;
        }
        if owner.is_none() {
            service.release_idle_page_connection().await?;
            *owner = Some(
                service
                    .open_agent_session_until(
                        &[id.to_owned()],
                        self.blocking_slots.clone(),
                        &self.lifetime,
                        deadline,
                    )
                    .await?,
            );
        }
        owner.as_ref().ok_or_else(stopped)
    }
}

impl McpPluginService {
    #[cfg(test)]
    pub(crate) fn leave_one_fixture_connection_permit(&self) -> OwnedSemaphorePermit {
        self.0.agent_slots.clone().try_acquire_many_owned((MAX_AGENT_CONNECTIONS - 1) as u32)
            .expect("fixture owns the remaining idle capacity")
    }

    pub(crate) async fn team_plugin_ids(
        &self,
        selection: Option<&[String]>,
    ) -> AppResult<Vec<String>> {
        if selection == Some(&[]) {
            return Ok(Vec::new());
        }
        let mut enabled = self.0.repository.enabled_ids().await?;
        if let Some(ids) = selection {
            let allowed: HashSet<_> = ids.iter().collect();
            enabled.retain(|id| allowed.contains(id));
        }
        Ok(enabled)
    }

    pub(crate) fn for_chat_run(&self, ids: &[String]) -> Self {
        self.scope_run(ids, None, false)
    }

    pub(crate) fn for_team_run(&self, ids: &[String], blocking_slots: Arc<Semaphore>) -> Self {
        self.scope_run(ids, Some(&blocking_slots), true)
    }

    fn scope_run(&self, ids: &[String], independent: Option<&Arc<Semaphore>>, team: bool) -> Self {
        let selected = self.0.chat_page.lock().acquire_run(ids, &self.0.stopped, independent);
        Self(self.0.clone(), Some(Arc::new(ScopedPlugins {
            selected, owner: Arc::downgrade(&self.0), team,
        })))
    }

    pub(super) fn chat_page_plugin(&self, id: &str) -> Option<Arc<PagePlugin>> {
        if let Some(selected) = &self.1 {
            return selected.selected.get(id).cloned();
        }
        self.0.chat_page.lock().plugins.get(id).cloned()
    }

    pub async fn set_chat_page_plugins(
        &self,
        ids: Vec<String>,
        revision: u64,
        blocking_slots: Arc<Semaphore>,
    ) -> AppResult<()> {
        validate_agent_plugin_ids(&ids)?;
        if revision == 0 || revision > 9_007_199_254_740_991 {
            return Err(invalid_request("MCP 页面修订号无效"));
        }
        let (removed, selected) = {
            let mut page = self.0.chat_page.lock();
            if revision <= page.revision {
                return Ok(());
            }
            page.revision = revision;
            page.gates.retain(|_, gate| gate.strong_count() > 0);
            let mut previous = std::mem::take(&mut page.plugins);
            let mut selected = Vec::with_capacity(ids.len());
            for id in ids {
                let slot = previous.remove(&id)
                    .unwrap_or_else(|| page.new_slot(&id, &self.0.stopped, &blocking_slots));
                page.plugins.insert(id.clone(), slot.clone());
                selected.push((id, slot));
            }
            previous.retain(|id, _| !page.runs.contains_key(id));
            for slot in previous.values() {
                slot.lifetime.cancel();
            }
            (previous, selected)
        };
        let mut failures = Vec::new();
        for (id, slot) in removed {
            let mut owner = slot.connection.lock().await;
            // A newer request may already have installed a replacement on this gate.
            if owner
                .as_ref()
                .is_some_and(|session| session.cancellation.is_cancelled())
                && let Some(mut session) = owner.take()
                && let Err(error) = session.close().await
            {
                failures.push((id, error));
            }
        }

        // Large selections keep their catalog without eager connections.
        let selected = if selected.len() > MAX_AGENT_CONNECTIONS { Vec::new() } else { selected };
        // Open independent services concurrently. Each connect still acquires the existing
        // host startup permit. A slow service no longer spends the deadline of each later service.
        let mut outcomes = futures::stream::iter(selected).map(|(id, slot)| async move {
            let started = std::time::Instant::now();
            let result = async {
                // The saved page selection can outlive a disable or uninstall in Settings.
                let startup = match self.0.repository.get(&id).await {
                    Ok(record) if record.enabled => record.install_spec.agent_timeouts.startup(),
                    Ok(_) => return Ok(0),
                    Err(error) if error.code == "mcp_plugin.not_found" => return Ok(0),
                    Err(error) => return Err(error),
                };
                let deadline = tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT.max(startup);
                let mut owner = tokio::select! {
                    biased;
                    _ = slot.lifetime.cancelled() => return Err(operation_cancelled()),
                    result = tokio::time::timeout_at(deadline, slot.connection.lock()) =>
                        result.map_err(|_| AppErrorDto::new(
                            "mcp_plugin.connection_timeout", "等待该 MCP 服务的连接锁超时",
                        ).retryable())?,
                };
                if self.0.chat_page.lock().revision != revision {
                    return Err(operation_cancelled());
                }
                let count = slot.connect(self, &id, &mut owner, deadline).await?.tools.len();
                Ok(count)
            }.await;
            tracing::info!(
                target: "ai_agent::diagnostics",
                stage = "mcp_page_connect",
                plugin_id = %id,
                revision,
                duration_ms = started.elapsed().as_millis() as u64,
                tool_count = result.as_ref().ok().copied(),
                error_code = result.as_ref().err().map(|error| error.code.as_str()),
                request_id = result.as_ref().err().map(|error| error.request_id.as_str()),
                "Chat page MCP connection completed"
            );
            (id, slot, result)
        }).buffered(MAX_LIFECYCLE_OPERATIONS);
        while let Some((id, slot, result)) = outcomes.next().await {
            if self.0.chat_page.lock().revision != revision {
                return Ok(());
            }
            // Warm-up is optional. A failed service has no live tools and can be
            // retried on use. Keep resource cleanup failures visible to the caller.
            if let Err(error) = result
                && !slot.lifetime.is_cancelled()
                && is_cleanup_error(&error)
            {
                failures.push((id, error));
            }
        }
        let mut response = None::<AppErrorDto>;
        for (id, mut error) in failures {
            let name = self.0.repository.display_name(&id).await.ok().flatten().unwrap_or_else(|| id.clone());
            tracing::warn!(
                target: "ai_agent::diagnostics", stage = "mcp_page_error", phase = "release", plugin_id = %id,
                error_code = %error.code, request_id = %error.request_id,
                "Chat page MCP operation failed"
            );
            error.message = format!("{name}（释放）{} [{}]", error.message, error.code);
            if let Some(previous) = &mut response {
                previous.message.push_str("；");
                previous.message.push_str(&error.message);
                previous.retryable &= error.retryable;
            } else {
                response = Some(error);
            }
        }
        response.map_or(Ok(()), Err)
    }

    pub(crate) async fn validate_agent_selection(&self, ids: &[String]) -> AppResult<()> {
        validate_agent_plugin_ids(ids)?;
        if self.0.stopped.is_cancelled() {
            return Err(stopped());
        }
        for id in ids {
            if !self.0.repository.get(id).await?.enabled {
                return Err(AppErrorDto::new(
                    "mcp_plugin.disabled",
                    "所选 MCP 服务已关闭，请重新选择或启用",
                ));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn open_agent_session(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
    ) -> AppResult<ConnectedMcpSession> {
        self.open_agent_session_until(
            ids,
            blocking_slots,
            cancellation,
            tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT,
        )
        .await
    }

    pub(super) async fn open_agent_session_until(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
    ) -> AppResult<ConnectedMcpSession> {
        self.validate_agent_selection(ids).await?;
        // Reserve persistent connections atomically, separately from the two
        // installation/test/startup slots. Never partially reserve and wait.
        let mut permits = self
            .0
            .agent_slots
            .clone()
            .try_acquire_many_owned(ids.len() as u32)
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.operation_busy", "MCP 服务正忙，请稍后重试")
                    .retryable()
            })?;
        let mut connection = ConnectedMcpSession {
            workers: Vec::new(),
            peers: Vec::new(),
            session: AgentMcpSession {
                repository: self.0.repository.clone(),
                page_service: None,
                cancellation: cancellation.child_token(),
                clients: Vec::new(),
                tools: Vec::new(),
                routes: HashMap::new(),
            },
        };
        let session = &mut connection.session;
        let result = async {
            let startup_deadline = deadline;
            for id in ids {
                let (startup_permit, guard) = loop {
                    let active = self.0.plugin_operations.lock().get(id)
                        .map(|operation| operation.finished.clone());
                    if let Some(active) = active {
                        // A settings test may have started before this chat page owned a gate.
                        // Wait for the old owner to release without holding a startup permit.
                        tokio::select! {
                            biased;
                            _ = cancellation.cancelled() => return Err(operation_cancelled()),
                            _ = self.0.stopped.cancelled() => return Err(stopped()),
                            result = tokio::time::timeout_at(startup_deadline, active.cancelled()) =>
                                result.map_err(|_| AppErrorDto::new(
                                    "mcp_plugin.operation_busy", "等待该 MCP 服务的测试或管理操作结束超时",
                                ).retryable())?,
                        }
                    }
                    let startup_permit = tokio::select! {
                        biased;
                        _ = cancellation.cancelled() => return Err(operation_cancelled()),
                        _ = self.0.stopped.cancelled() => return Err(stopped()),
                        result = tokio::time::timeout_at(startup_deadline, self.0.slots.clone().acquire_owned()) => result
                            .map_err(|_| AppErrorDto::new("mcp_plugin.operation_busy", "等待 MCP 启动槽超时").retryable())?
                            .map_err(|_| stopped())?,
                    };
                    match self.claim_agent_operation(id, &mut permits) {
                        Ok(guard) => break (startup_permit, guard),
                        Err(error) if error.code == "mcp_plugin.operation_busy"
                            && tokio::time::Instant::now() < startup_deadline => {}
                        Err(error) => return Err(error),
                    }
                };
                // Waiting behind other services is not time spent handshaking this service.
                let record = self.0.repository.get(id).await?;
                let step_deadline = startup_deadline.min(
                    tokio::time::Instant::now() + record.install_spec.agent_timeouts.startup(),
                );
                if !record.enabled {
                    return Err(AppErrorDto::new("mcp_plugin.disabled", "所选 MCP 服务已关闭"));
                }
                let (ready, receiver) = oneshot::channel();
                let (requests, request_rx) = mpsc::channel(TOOL_CALL_CHANNEL_CAPACITY);
                let channels = AgentChannels {
                    ready, requests: request_rx, blocking_slots: blocking_slots.clone(),
                    secrets: record.secrets.values().cloned().map(Zeroizing::new).collect(),
                };
                let parent = session.cancellation.clone();
                let run = guard.run(channels, parent);
                #[cfg(test)]
                let worker = match super::super::install_matrix::REMOTE.try_with(Clone::clone) {
                    Ok(peer) => tokio::spawn(super::super::install_matrix::REMOTE.scope(peer, run)),
                    Err(_) => tokio::spawn(run),
                };
                #[cfg(not(test))]
                let worker = tokio::spawn(run);
                let index = session.clients.len();
                connection.workers.push(worker);
                session.clients.push(Client {
                    id: id.clone(),
                    display_name: record.display_name.clone(),
                    requests: Some(requests),
                });
                let (tools, peer) = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => return Err(operation_cancelled()),
                    result = tokio::time::timeout_at(step_deadline, receiver) => result
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_failed", "MCP 服务无法连接或已关闭"))??,
                };
                connection.peers.push(peer);
                drop(startup_permit);
                if tools.is_empty() {
                    return Err(AppErrorDto::new("mcp_plugin.no_tools", "所选 MCP 服务没有可调用的工具"));
                }
                for mut tool in tools {
                    let original = tool.name.clone();
                    tool.name = tool_alias(&record.display_name, id, &original);
                    tool.description = format!("MCP 服务 {}，工具 {}。\n{}", record.display_name, original, tool.description);
                    if session.routes.insert(tool.name.clone(), (index, original)).is_some() {
                        return Err(AppErrorDto::new("mcp_plugin.tool_schema_invalid", "MCP 工具名称冲突"));
                    }
                    session.tools.push(tool);
                }
            }
            Ok(())
        }.await;
        if let Err(error) = result {
            let cleanup = connection.close().await;
            if error.code == "mcp_plugin.connection_failed" {
                cleanup?;
            } else if let Err(cleanup_error) = cleanup
                && is_cleanup_error(&cleanup_error)
            {
                return Err(AppErrorDto {
                    message: format!("{}；清理连接时：{}", error.message, cleanup_error.message),
                    ..error
                });
            }
            return Err(error);
        }
        Ok(connection)
    }

    // Build a per-turn whitelist from live page connections, preserving the caller's tool order.
    pub(crate) async fn page_agent_tools(
        &self,
        ids: &[String],
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
    ) -> AppResult<AgentMcpSession> {
        self.collect_page_tools(ids, cancellation, deadline, None)
            .await
    }

    pub(crate) async fn collect_page_tools(
        &self,
        ids: &[String],
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
        mut unavailable: Option<&mut Vec<(String, String)>>,
    ) -> AppResult<AgentMcpSession> {
        validate_agent_plugin_ids(ids)?;
        let mut turn = AgentMcpSession {
            repository: self.0.repository.clone(),
            page_service: None,
            cancellation: cancellation.child_token(),
            clients: Vec::new(),
            tools: Vec::new(),
            routes: HashMap::new(),
        };
        if ids.is_empty() {
            return Ok(turn);
        }
        if self.1.as_ref().is_some_and(|scope| scope.team) || ids.len() > MAX_AGENT_CONNECTIONS {
            turn.page_service = Some(self.clone());
            for id in ids {
                let result = self.append_deferred_page_tools(id, cancellation, &mut turn).await;
                if let Err(error) = result {
                    if let Some(failures) = unavailable.as_deref_mut()
                        && !cancellation.is_cancelled()
                        && !self.0.stopped.is_cancelled()
                    {
                        failures.push((id.clone(), error.code));
                    } else {
                        return Err(error);
                    }
                }
            }
            return Ok(turn);
        }
        if ids.len() == 1 {
            let id = &ids[0];
            if let Err(error) = self
                .append_page_tools(id, cancellation, deadline, &mut turn)
                .await
            {
                if let Some(failures) = unavailable.as_deref_mut()
                    && !cancellation.is_cancelled()
                    && !self.0.stopped.is_cancelled()
                {
                    failures.push((id.clone(), error.code));
                } else {
                    return Err(error);
                }
            }
            return Ok(turn);
        }
        // Connect independent MCP services concurrently, then merge in caller order so tool
        // selection order and name conflict checks remain unchanged.
        let mut set = tokio::task::JoinSet::new();
        for (order, id) in ids.iter().enumerate() {
            let service = self.clone();
            let id = id.clone();
            let cancel = cancellation.clone();
            set.spawn(async move {
                let mut single = AgentMcpSession {
                    repository: service.0.repository.clone(),
                    page_service: None,
                    cancellation: cancel.child_token(),
                    clients: Vec::new(),
                    tools: Vec::new(),
                    routes: HashMap::new(),
                };
                let result = service.append_page_tools(&id, &cancel, deadline, &mut single).await;
                (order, id, result.map(|()| single))
            });
        }
        let mut results: Vec<Option<(String, AppResult<AgentMcpSession>)>> =
            (0..ids.len()).map(|_| None).collect();
        while let Some(joined) = set.join_next().await {
            let (order, id, result) = joined.map_err(|_| {
                AppErrorDto::new("mcp_plugin.connection_failed", "MCP 服务连接任务异常退出")
            })?;
            results[order] = Some((id, result));
        }
        for entry in results.into_iter().flatten() {
            let (id, result) = entry;
            match result {
                Ok(single) => {
                    if single
                        .routes
                        .keys()
                        .any(|name| turn.routes.contains_key(name))
                    {
                        return Err(AppErrorDto::new(
                            "mcp_plugin.tool_schema_invalid",
                            "MCP 工具名称冲突",
                        ));
                    }
                    let index = turn.clients.len();
                    turn.clients.extend(single.clients);
                    for (name, (local_index, original)) in single.routes {
                        turn.routes.insert(name, (index + local_index, original));
                    }
                    turn.tools.extend(single.tools);
                }
                Err(error) => {
                    if let Some(failures) = unavailable.as_deref_mut()
                        && !cancellation.is_cancelled()
                        && !self.0.stopped.is_cancelled()
                    {
                        failures.push((id, error.code));
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        Ok(turn)
    }

    async fn release_idle_page_connection(&self) -> AppResult<()> {
        if self.0.agent_slots.available_permits() > 0 {
            return Ok(());
        }
        let mut selected: Vec<_> = self.0.chat_page.lock().plugins.values().cloned().collect();
        if let Some(scope) = &self.1 {
            selected.extend(scope.selected.values().cloned());
        }
        for slot in selected {
            if let Ok(mut gate) = slot.connection.try_lock()
                && gate.as_ref().is_some_and(|session| session.clients.iter().all(|client| {
                    client.requests.as_ref().is_some_and(|sender| sender.strong_count() == 1)
                }))
                && let Some(mut idle) = gate.take()
            {
                idle.close().await?;
                break;
            }
        }
        Ok(())
    }

    async fn page_tool_session(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<tokio::sync::OwnedMutexGuard<Option<ConnectedMcpSession>>> {
        let slot = self.chat_page_plugin(id).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "AI 对话页未选择该 MCP 服务")
        })?;
        let record = self.0.repository.get(id).await?;
        if !record.enabled {
            return Err(AppErrorDto::new("mcp_plugin.disabled", "所选 MCP 服务已关闭"));
        }
        let deadline = tokio::time::Instant::now()
            + SESSION_STARTUP_TIMEOUT.max(record.install_spec.agent_timeouts.startup());
        let mut gate = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(operation_cancelled()),
            result = tokio::time::timeout_at(deadline, slot.connection.clone().lock_owned()) => {
                result.map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?
            },
        };
        slot.connect(self, id, &mut gate, deadline).await?;
        if cancellation.is_cancelled() {
            return Err(operation_cancelled());
        }
        Ok(gate)
    }

    async fn append_deferred_page_tools(
        &self,
        id: &str,
        cancellation: &CancellationToken,
        turn: &mut AgentMcpSession,
    ) -> AppResult<()> {
        if cancellation.is_cancelled() {
            return Err(operation_cancelled());
        }
        if self.chat_page_plugin(id).is_none() {
            return Err(AppErrorDto::new("mcp_plugin.tool_not_allowed", "AI 对话页未选择该 MCP 服务"));
        }
        let record = self.0.repository.get(id).await?;
        if !record.enabled {
            return Err(AppErrorDto::new("mcp_plugin.disabled", "所选 MCP 服务已关闭"));
        }
        let index = turn.clients.len();
        let definitions: Vec<(String, AgentMcpTool)> = if record.capabilities.tools.is_empty() {
            // Old configurations can have no discovery snapshot. Read their live schema once.
            let owner = self.page_tool_session(id, cancellation).await?;
            let session = owner.as_ref().ok_or_else(stopped)?;
            session.tools.iter().filter_map(|tool| {
                let original = &session.routes.get(&tool.name)?.1;
                Some((original.clone(), AgentMcpTool {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    input_schema: serde_json::json!({}),
                }))
            }).collect()
        } else {
            record.capabilities.tools.into_iter().map(|item| {
                let original = item.name;
                let tool = AgentMcpTool {
                    name: tool_alias(&record.display_name, id, &original),
                    description: format!("MCP 服务 {}，工具 {}。\n{}", record.display_name, original,
                        item.description.as_deref().unwrap_or("MCP tool")),
                    input_schema: serde_json::json!({}),
                };
                (original, tool)
            }).collect()
        };
        let mut aliases = HashSet::new();
        if definitions.iter().any(|(_, tool)| !aliases.insert(tool.name.as_str()) || turn.routes.contains_key(&tool.name)) {
            return Err(AppErrorDto::new("mcp_plugin.tool_schema_invalid", "MCP 工具名称冲突"));
        }
        turn.clients.push(Client { id: id.to_owned(), display_name: record.display_name, requests: None });
        for (original, tool) in definitions {
            turn.routes.insert(tool.name.clone(), (index, original));
            turn.tools.push(tool);
        }
        Ok(())
    }

    async fn append_page_tools(
        &self,
        id: &str,
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
        turn: &mut AgentMcpSession,
    ) -> AppResult<()> {
        let slot = self.chat_page_plugin(id).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "AI 对话页未选择该 MCP 服务")
        })?;
        let mut owner = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(operation_cancelled()),
            result = tokio::time::timeout_at(deadline, slot.connection.lock()) =>
                result.map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?,
        };
        if owner.is_some() && !self.0.repository.get(id).await?.enabled {
            return Err(AppErrorDto::new(
                "mcp_plugin.disabled",
                "所选 MCP 服务已关闭",
            ));
        }
        let connection = slot.connect(self, id, &mut owner, deadline).await?;
        if connection
            .routes
            .keys()
            .any(|name| turn.routes.contains_key(name))
        {
            return Err(AppErrorDto::new(
                "mcp_plugin.tool_schema_invalid",
                "MCP 工具名称冲突",
            ));
        }
        let index = turn.clients.len();
        turn.clients.extend_from_slice(&connection.clients);
        for (name, (local_index, original)) in &connection.routes {
            turn.routes
                .insert(name.clone(), (index + local_index, original.clone()));
        }
        turn.tools.extend_from_slice(&connection.tools);
        Ok(())
    }

    fn claim_agent_operation(
        &self,
        id: &str,
        permits: &mut OwnedSemaphorePermit,
    ) -> AppResult<AgentOperation> {
        if self.0.stopped.is_cancelled() {
            return Err(stopped());
        }
        let mut active = self.0.plugin_operations.lock();
        if active.contains_key(id) {
            return Err(AppErrorDto::new(
                "mcp_plugin.operation_busy",
                "该 MCP 服务已有活动连接或管理操作",
            )
            .retryable());
        }
        let permit = permits.split(1).ok_or_else(stopped)?;
        let owner = format!("agent-mcp-{}", uuid::Uuid::new_v4());
        let cancellation = self.0.stopped.child_token();
        let finished = CancellationToken::new();
        let task = self.0.tasks.register_hosted(&owner, "mcp_plugin.agent");
        self.0.tasks.set_state(&task.id, TaskState::Running);
        self.0
            .operations
            .lock()
            .insert(owner.clone(), cancellation.clone());
        active.insert(
            id.to_owned(),
            ActivePluginOperation {
                cancellation: cancellation.clone(),
                finished: finished.clone(),
            },
        );
        Ok(AgentOperation {
            // Keep the transport independent of per-run grants. A scoped clone
            // here would keep itself alive through the connection's worker.
            service: Self(self.0.clone(), None),
            id: id.to_owned(),
            owner,
            cancellation,
            finished,
            task_id: task.id,
            task_cancellation: task.cancellation,
            _permit: permit,
        })
    }
}

struct AgentOperation {
    service: McpPluginService,
    id: String,
    owner: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
    task_id: String,
    task_cancellation: CancellationToken,
    _permit: OwnedSemaphorePermit,
}

impl Drop for AgentOperation {
    fn drop(&mut self) {
        self.service.0.operations.lock().remove(&self.owner);
        self.service.0.plugin_operations.lock().remove(&self.id);
        self.service.0.tasks.remove(&self.task_id);
        self.finished.cancel();
    }
}

impl AgentOperation {
    async fn run(self, mut channels: AgentChannels, parent: CancellationToken) -> AppResult<()> {
        let cancellation = self.cancellation.child_token();
        let operation = async {
            let record = self.service.0.repository.get(&self.id).await?;
            if !record.enabled {
                return Err(AppErrorDto::new("mcp_plugin.disabled", "MCP 服务已关闭"));
            }
            let mut secrets = record.secrets.clone();
            if let StoredLaunchSpec::Remote { url, .. } = &record.install_spec.launch
                && secrets.contains_key("__oauth_token_response")
            {
                let endpoint = render_url_template(url, &record.config, &secrets)?;
                if let Some(refreshed) =
                    oauth::refresh_if_available(&endpoint, &secrets, &cancellation).await?
                {
                    secrets = refreshed;
                    self.service
                        .0
                        .repository
                        .replace_secrets(&record.id, &secrets)
                        .await?;
                }
            }
            channels.secrets = secrets.values().cloned().map(Zeroizing::new).collect();
            self.service
                .0
                .runtime
                .serve_agent(
                    &record.install_spec,
                    &record.config,
                    &secrets,
                    &cancellation,
                    channels,
                )
                .await
        };
        tokio::pin!(operation);
        tokio::select! {
            biased;
            _ = parent.cancelled() => cancellation.cancel(),
            _ = self.cancellation.cancelled() => cancellation.cancel(),
            _ = self.task_cancellation.cancelled() => cancellation.cancel(),
            result = &mut operation => return result,
        }
        tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, operation)
            .await
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 连接取消后未能及时释放")
            })?
    }
}

fn tool_alias(display_name: &str, id: &str, tool: &str) -> String {
    fn slug(value: &str, limit: usize) -> String {
        let value: String = value
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character
                } else {
                    '_'
                }
            })
            .take(limit)
            .collect();
        let value = value.trim_matches('_');
        if value.is_empty() {
            "tool".into()
        } else {
            value.into()
        }
    }
    let server_hash = format!("{:x}", Sha256::digest(id.as_bytes()));
    let tool_hash = format!("{:x}", Sha256::digest(tool.as_bytes()));
    format!(
        "mcp__{}_{}__{}_{}",
        slug(display_name, 16),
        &server_hash[..4],
        slug(tool, 29),
        &tool_hash[..4]
    )
}

#[cfg(test)]
mod reference_tests {
    use super::*;

    #[test]
    fn scope_survives_page_release_without_leaking_grants_or_cancelling_a_peer() {
        let mut page = ChatPage::default();
        let stop = CancellationToken::new();
        let slots = Arc::new(Semaphore::new(1));
        let slot = page.new_slot("first", &stop, &slots);
        page.plugins.insert("first".into(), slot.clone());
        let chat = page.acquire_run(&["first".into(), "other".into()], &stop, None);
        let team = page.acquire_run(&["first".into()], &stop, Some(&slots));
        assert_eq!(chat.len(), 1);
        assert!(Arc::ptr_eq(&chat["first"], &team["first"]));
        page.plugins.clear();
        assert!(page.in_use("first"));
        assert!(!page.in_use("other"));
        assert!(page.acquire_run(&["first".into()], &stop, None).is_empty());
        page.release_run("first");
        assert!(!slot.lifetime.is_cancelled());
        let returned = page.new_slot("first", &stop, &slots);
        assert!(Arc::ptr_eq(&slot, &returned));
        page.release_run("first");
        assert!(slot.lifetime.is_cancelled());
        assert!(!page.in_use("first"));
        assert!(page.runs.is_empty());
    }
}
