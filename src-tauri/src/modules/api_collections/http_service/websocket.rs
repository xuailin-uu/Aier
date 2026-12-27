//! The collection workspace's acknowledged channel owns HTTP and WS together.
use super::*;
use crate::modules::api_collections::websocket::*;
use std::sync::atomic::{AtomicUsize, Ordering};

mod transport;
const MAX_SESSIONS_RETAINED: usize = 32;
const MAX_ALL_RING_BYTES: usize = MAX_WS_SESSIONS * MAX_WS_RING_BYTES;

pub(super) struct MessageRecord {
    meta: CollectionWsMessage,
    data: Vec<u8>,
    charge: usize,
    truncated: bool,
}
pub(super) struct QueueBudget {
    items: AtomicUsize,
    bytes: AtomicUsize,
}
impl Default for QueueBudget {
    fn default() -> Self {
        Self {
            items: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }
}
struct Charge {
    budget: Arc<QueueBudget>,
    bytes: usize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.items.fetch_sub(1, Ordering::AcqRel);
        self.budget.bytes.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}
struct Queued {
    frame: CollectionWsFrame,
    data: Vec<u8>,
    _charge: Charge,
}
pub(super) struct Session {
    variables: Option<Arc<super::super::environment::VariableResolver>>,
    owner: String,
    signature: [u8; 32],
    started: Instant,
    meta: CollectionWsSession,
    cancel: CancellationToken,
    done: CancellationToken,
    context: Option<Arc<RunContext>>,
    sender: Option<mpsc::Sender<Queued>>,
    budget: Arc<QueueBudget>,
    seen: VecDeque<(String, [u8; 32])>,
    messages: VecDeque<MessageRecord>,
    bytes: usize,
    sequence: u32,
    handshake: Option<CollectionWsHandshake>,
}
#[derive(Default)]
pub(super) struct State {
    sessions: HashMap<String, Session>,
    bytes: usize,
}
impl State {
    pub(super) fn metadata(&self, owner: &str) -> Vec<CollectionWsSession> {
        self.sessions
            .values()
            .filter(|session| session.owner == owner)
            .map(|session| {
                let mut meta = session.meta.clone();
                if meta.state.active() {
                    meta.duration_ms = session
                        .started
                        .elapsed()
                        .as_millis()
                        .min(u128::from(u32::MAX)) as u32;
                }
                meta
            })
            .collect()
    }
    pub(super) fn cancel_owner(&self, owner: &str) {
        for session in self
            .sessions
            .values()
            .filter(|session| session.owner == owner)
        {
            session.cancel.cancel();
        }
    }
    pub(super) fn owner_done(&self, owner: &str) -> Vec<CancellationToken> {
        self.sessions
            .values()
            .filter(|session| session.owner == owner && session.meta.state.active())
            .map(|session| session.done.clone())
            .collect()
    }
    pub(super) fn cancel_nodes(&self, ids: &HashSet<String>) -> Vec<CancellationToken> {
        self.sessions
            .values()
            .filter(|session| ids.contains(&session.meta.node_id) && session.meta.state.active())
            .map(|session| {
                session.cancel.cancel();
                session.done.clone()
            })
            .collect()
    }
    pub(super) fn release_nodes(&mut self, ids: &HashSet<String>) {
        self.sessions
            .retain(|_, session| !ids.contains(&session.meta.node_id));
        self.recount();
    }
    pub(super) fn release_owner(&mut self, owner: &str) {
        self.sessions.retain(|_, session| session.owner != owner);
        self.recount();
    }
    fn recount(&mut self) {
        self.bytes = self.sessions.values().map(|session| session.bytes).sum();
    }
    fn evict_first(session: &mut Session) {
        if let Some(message) = session.messages.pop_front() {
            session.bytes = session.bytes.saturating_sub(message.charge);
            session.meta.dropped_messages = session.meta.dropped_messages.saturating_add(1);
            session.meta.retained_messages = session.messages.len() as u32;
            session.meta.retained_bytes = session.bytes as u32;
            session.meta.version = session.meta.version.saturating_add(1);
        }
    }
    fn trim(&mut self, id: &str) {
        if let Some(session) = self.sessions.get_mut(id) {
            while session.messages.len() > MAX_WS_MESSAGES || session.bytes > MAX_WS_RING_BYTES {
                Self::evict_first(session);
            }
        }
        self.recount();
        while self.bytes > MAX_ALL_RING_BYTES {
            let key = self
                .sessions
                .iter()
                .filter(|(_, session)| !session.messages.is_empty())
                .min_by_key(|(_, session)| {
                    session
                        .messages
                        .front()
                        .map(|record| record.meta.timestamp.clone())
                })
                .map(|(id, _)| id.clone());
            let Some(key) = key else {
                break;
            };
            if let Some(session) = self.sessions.get_mut(&key) {
                Self::evict_first(session);
            }
            self.recount();
        }
    }
}

impl CollectionHttpService {
    fn ws_owner(&self, owner: &str) -> AppResult<()> {
        validate_id(owner)?;
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "接口工作区正在关闭"));
        }
        if self.inner.state.lock().owner.as_deref() != Some(owner) {
            return Err(error("channel_closed", "接口工作区连接已关闭"));
        }
        Ok(())
    }
    pub async fn start_websocket(
        &self,
        request: StartCollectionWsRequest,
    ) -> AppResult<CollectionWsSession> {
        validate_id(&request.session_id)?;
        validate_id(&request.node_id)?;
        self.ws_owner(&request.owner_id)?;
        super::super::environment::validate_template_target(&request.url, true)?;
        super::super::configuration::validate_configuration(
            super::super::domain::CollectionNodeKind::Websocket,
            &request.configuration,
        )?;
        validate_handshake_rows(&request.configuration)?;
        let _structure = self
            .inner
            .structure
            .clone()
            .try_read_owned()
            .map_err(|_| error("busy", "目录正在变更，请稍后重试"))?;
        let definition = self.inner.repository.get(&request.node_id).await?;
        if definition.node.kind != super::super::domain::CollectionNodeKind::Websocket {
            return Err(error(
                "invalid_operation",
                "只有 WebSocket 接口可以建立会话",
            ));
        }
        if definition.node.revision != request.expected_revision {
            return Err(error("revision_conflict", "接口已更新，请重新加载后连接"));
        }
        let input = request.clone();
        let permit = self
            .inner
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试"))?;
        let signature = self
            .inner
            .jobs
            .spawn_blocking(move || {
                let _permit = permit;
                super::super::body::encode_bounded(&input, super::super::body::MAX_DEFINITION_BYTES)
                    .map(|bytes| <[u8; 32]>::from(Sha256::digest(&*bytes)))
            })
            .await
            .map_err(|_| error("worker_failed", "无法校验 WebSocket 连接"))??;
        let _admission = self.inner.admission.lock();
        self.ws_owner(&request.owner_id)?;
        let mut state = self.inner.websockets.lock();
        if let Some(existing) = state.sessions.get(&request.session_id) {
            if existing.owner == request.owner_id && existing.signature == signature {
                return Ok(existing.meta.clone());
            }
            return Err(error("execution_conflict", "会话标识已用于其他连接"));
        }
        if state
            .sessions
            .values()
            .any(|session| session.meta.node_id == request.node_id && session.meta.state.active())
        {
            return Err(error("ws_node_busy", "当前接口已有活动 WebSocket 连接"));
        }
        let slot = self
            .inner
            .ws_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("ws_session_limit", "最多同时建立 4 个 WebSocket 连接"))?;
        while state.sessions.len() >= MAX_SESSIONS_RETAINED {
            let id = state
                .sessions
                .iter()
                .filter(|(_, session)| !session.meta.state.active())
                .min_by_key(|(_, session)| session.started)
                .map(|(id, _)| id.clone())
                .ok_or_else(|| error("ws_session_limit", "会话记录已达上限"))?;
            state.sessions.remove(&id);
            state.recount();
        }
        let registration = self
            .inner
            .tasks
            .register_hosted(&request.node_id, "collection-websocket");
        self.inner
            .tasks
            .set_state(&registration.id, TaskState::Running);
        let context = self.context(
            request.session_id.clone(),
            registration.cancellation.clone(),
            true,
        );
        let done = CancellationToken::new();
        let (sender, receiver) = mpsc::channel(MAX_WS_QUEUE_ITEMS);
        let meta = CollectionWsSession {
            session_id: request.session_id.clone(),
            node_id: request.node_id.clone(),
            state: CollectionWsState::Connecting,
            version: 1,
            started_at: chrono::Utc::now().to_rfc3339(),
            duration_ms: 0,
            sent_messages: 0,
            received_messages: 0,
            retained_messages: 0,
            dropped_messages: 0,
            retained_bytes: 0,
            error: None,
        };
        state.sessions.insert(
            request.session_id.clone(),
            Session {
                variables: None,
                owner: request.owner_id.clone(),
                signature,
                started: Instant::now(),
                meta: meta.clone(),
                cancel: context.cancel.clone(),
                done: done.clone(),
                context: Some(context.clone()),
                sender: Some(sender),
                budget: Arc::default(),
                seen: VecDeque::new(),
                messages: VecDeque::new(),
                bytes: 0,
                sequence: 0,
                handshake: None,
            },
        );
        let service = self.clone();
        self.inner.jobs.spawn(async move {
            service
                .run_websocket(request, context, receiver, registration.id, done, slot)
                .await;
        });
        drop(state);
        self.inner.changed.notify_one();
        Ok(meta)
    }
    pub async fn disconnect_websocket(&self, owner: String, id: String) -> AppResult<()> {
        self.ws_owner(&owner)?;
        validate_id(&id)?;
        let done = {
            let mut state = self.inner.websockets.lock();
            let session = state
                .sessions
                .get_mut(&id)
                .filter(|session| session.owner == owner)
                .ok_or_else(|| error("ws_session_unavailable", "WebSocket 会话已回收"))?;
            if session.meta.state.active() {
                session.meta.state = CollectionWsState::Closing;
                session.meta.version = session.meta.version.saturating_add(1);
                session.cancel.cancel();
            }
            session.done.clone()
        };
        self.inner.changed.notify_one();
        tokio::time::timeout(CLOSE_TIMEOUT, done.cancelled())
            .await
            .map_err(|_| {
                error("cleanup_pending", "WebSocket 仍在释放资源，请稍后重试").retryable()
            })?;
        Ok(())
    }
    fn ws_update(&self, id: &str, change: impl FnOnce(&mut Session)) {
        if let Some(session) = self.inner.websockets.lock().sessions.get_mut(id) {
            change(session);
            session.meta.version = session.meta.version.saturating_add(1);
        }
        self.inner.changed.notify_one();
    }
    async fn ws_record(
        &self,
        id: &str,
        direction: CollectionWsDirection,
        frame: CollectionWsFrame,
        bytes: bytes::Bytes,
        redactor: Option<Arc<aho_corasick::AhoCorasick>>,
        context: &Arc<RunContext>,
    ) -> AppResult<()> {
        let original_bytes = bytes.len();
        let (data, redacted, truncated, preview) = context
            .blocking(move || {
                let (data, redacted, truncated) = super::super::http_transport::redact(
                    &bytes,
                    redactor.as_deref(),
                    MAX_WS_MESSAGE_BYTES,
                );
                let preview = if matches!(frame, CollectionWsFrame::Text | CollectionWsFrame::Close)
                {
                    let (preview, _, _) =
                        super::super::http_transport::redact(&bytes, redactor.as_deref(), 2048);
                    String::from_utf8_lossy(&preview).into_owned()
                } else {
                    data.iter()
                        .take(32)
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                Ok((data, redacted, truncated, preview))
            })
            .await?;
        let mut state = self.inner.websockets.lock();
        let session = state
            .sessions
            .get_mut(id)
            .ok_or_else(|| error("ws_session_unavailable", "会话已关闭"))?;
        session.sequence = session
            .sequence
            .checked_add(1)
            .ok_or_else(|| error("ws_sequence_limit", "会话消息序号已达上限，请重新连接"))?;
        let meta = CollectionWsMessage {
            sequence: session.sequence,
            direction,
            frame,
            timestamp: chrono::Utc::now().to_rfc3339(),
            bytes: original_bytes as u32,
            preview,
            redacted,
        };
        let charge = data.capacity() + meta.preview.capacity() + 512;
        session.messages.push_back(MessageRecord {
            meta,
            data,
            charge,
            truncated,
        });
        session.bytes += charge;
        session.meta.retained_messages = session.messages.len() as u32;
        session.meta.retained_bytes = session.bytes as u32;
        if direction == CollectionWsDirection::Sent {
            session.meta.sent_messages = session.meta.sent_messages.saturating_add(1);
        } else {
            session.meta.received_messages = session.meta.received_messages.saturating_add(1);
        }
        session.meta.version = session.meta.version.saturating_add(1);
        state.trim(id);
        drop(state);
        self.inner.changed.notify_one();
        Ok(())
    }
    pub async fn send_websocket(
        &self,
        request: SendCollectionWsRequest,
    ) -> AppResult<CollectionWsSendReceipt> {
        self.ws_owner(&request.owner_id)?;
        validate_id(&request.session_id)?;
        validate_id(&request.message_id)?;
        let file = matches!(request.message.format, CollectionWsFormat::BinaryFile);
        if request.message.content.len() > MAX_WS_DRAFT_BYTES
            || file && !request.message.content.is_empty()
            || !file && request.message.file.is_some()
        {
            return Err(error("ws_message_limit", "WebSocket 消息字段或大小无效"));
        }
        let bytes = if file {
            request
                .message
                .file
                .as_ref()
                .map_or(0, |file| file.size as usize)
        } else {
            if super::super::environment::has_reference(&request.message.content) {
                MAX_WS_MESSAGE_BYTES.max(request.message.content.capacity())
            } else {
                request.message.content.capacity()
            }
        };
        if bytes > MAX_WS_QUEUE_BYTES || file && bytes > MAX_WS_MESSAGE_BYTES {
            return Err(error("ws_message_limit", "单条消息解码后最多 1 MiB"));
        }
        let (context, sender, charge, tracked) = {
            let state = self.inner.websockets.lock();
            let session = state
                .sessions
                .get(&request.session_id)
                .filter(|session| {
                    session.owner == request.owner_id
                        && session.meta.state == CollectionWsState::Connected
                })
                .ok_or_else(|| error("ws_not_connected", "请先连接 WebSocket"))?;
            if session.budget.items.load(Ordering::Acquire) >= MAX_WS_QUEUE_ITEMS
                || session.budget.bytes.load(Ordering::Acquire) + bytes > MAX_WS_QUEUE_BYTES
            {
                return Err(error(
                    "ws_send_queue_full",
                    "发送队列已达 16 项或 2 MiB，请等待发送后重试",
                ));
            }
            session.budget.items.fetch_add(1, Ordering::AcqRel);
            session.budget.bytes.fetch_add(bytes, Ordering::AcqRel);
            let charge = Charge {
                budget: session.budget.clone(),
                bytes,
            };
            let context = session
                .context
                .clone()
                .ok_or_else(|| error("ws_not_connected", "会话正在关闭"))?;
            let sender = session
                .sender
                .clone()
                .ok_or_else(|| error("ws_not_connected", "会话正在关闭"))?;
            let tracked = context.setup_jobs.token();
            (context, sender, charge, tracked)
        };
        let service = self.clone();
        let jobs = context.setup_jobs.clone();
        jobs.spawn(async move {
            let _tracked = tracked;
            let (signature, mut request) = context
                .blocking(move || {
                    let mut hash = Sha256::new();
                    for value in [
                        &request.owner_id,
                        &request.session_id,
                        &request.message_id,
                        &request.message.content,
                    ] {
                        hash.update((value.len() as u64).to_le_bytes());
                        hash.update(value.as_bytes());
                    }
                    hash.update([request.message.format as u8]);
                    if let Some(file) = &request.message.file {
                        for value in [&file.id, &file.name] {
                            hash.update((value.len() as u64).to_le_bytes());
                            hash.update(value.as_bytes());
                        }
                        hash.update(file.size.to_le_bytes());
                    }
                    Ok((<[u8; 32]>::from(hash.finalize()), request))
                })
                .await?;
            {
                let state = service.inner.websockets.lock();
                if let Some((_, old)) =
                    state.sessions.get(&request.session_id).and_then(|session| {
                        session
                            .seen
                            .iter()
                            .find(|(id, _)| id == &request.message_id)
                    })
                {
                    if *old != signature {
                        return Err(error("execution_conflict", "消息标识已用于其他内容"));
                    }
                    return Ok(CollectionWsSendReceipt {
                        message_id: request.message_id,
                        accepted: true,
                    });
                }
            }
            let node = {
                let state = service.inner.websockets.lock();
                state
                    .sessions
                    .get(&request.session_id)
                    .map(|session| session.meta.node_id.clone())
                    .ok_or_else(|| error("ws_not_connected", "会话已关闭"))?
            };
            let (frame, data) = if file {
                let selected = request
                    .message
                    .file
                    .ok_or_else(|| error("ws_file_required", "请先选择二进制消息文件"))?;
                let selected = service
                    .inner
                    .repository
                    .resolve_ws_file(&node, &selected)
                    .await?;
                let bytes = context
                    .file_io(move || {
                        use std::io::Read;
                        let mut file = super::super::files::open_selected(&selected)?;
                        let mut bytes = vec![0; selected.selection.size as usize];
                        file.read_exact(&mut bytes)
                            .map_err(|_| error("file_changed", "消息文件已变化，请重新选择"))?;
                        let mut extra = [0; 1];
                        if file
                            .read(&mut extra)
                            .map_err(|_| error("file_read_failed", "无法检查消息文件"))?
                            != 0
                        {
                            return Err(error("file_changed", "消息文件已变化，请重新选择"));
                        }
                        Ok(bytes)
                    })
                    .await?;
                (CollectionWsFrame::Binary, bytes)
            } else {
                let variables = service
                    .inner
                    .websockets
                    .lock()
                    .sessions
                    .get(&request.session_id)
                    .filter(|session| {
                        session.owner == request.owner_id
                            && session.meta.state == CollectionWsState::Connected
                    })
                    .and_then(|session| session.variables.clone())
                    .ok_or_else(|| error("ws_not_connected", "会话已关闭"))?;
                context
                    .blocking(move || {
                        request.message.content =
                            variables.fresh().resolve(&request.message.content)?;
                        super::super::websocket_codec::decode(
                            request.message.format,
                            request.message.content,
                        )
                    })
                    .await?
            };
            if context.cancel.is_cancelled() {
                return Err(error("ws_not_connected", "会话正在关闭"));
            }
            let mut state = service.inner.websockets.lock();
            let session = state
                .sessions
                .get_mut(&request.session_id)
                .filter(|session| session.meta.state == CollectionWsState::Connected)
                .ok_or_else(|| error("ws_not_connected", "会话已关闭"))?;
            if let Some((_, old)) = session
                .seen
                .iter()
                .find(|(id, _)| id == &request.message_id)
            {
                if *old != signature {
                    return Err(error("execution_conflict", "消息标识已用于其他内容"));
                }
                return Ok(CollectionWsSendReceipt {
                    message_id: request.message_id,
                    accepted: true,
                });
            }
            sender
                .try_send(Queued {
                    frame,
                    data,
                    _charge: charge,
                })
                .map_err(|_| error("ws_send_queue_full", "消息队列已满或会话已关闭"))?;
            session
                .seen
                .push_back((request.message_id.clone(), signature));
            while session.seen.len() > 512 {
                session.seen.pop_front();
            }
            Ok(CollectionWsSendReceipt {
                message_id: request.message_id,
                accepted: true,
            })
        })
        .await
        .map_err(|_| error("worker_failed", "WebSocket 消息准备异常结束"))?
    }
    pub fn websocket_messages(
        &self,
        request: ListCollectionWsMessagesRequest,
    ) -> AppResult<CollectionWsMessagePage> {
        self.ws_owner(&request.owner_id)?;
        validate_id(&request.session_id)?;
        if request.limit == 0 || request.limit > 100 {
            return Err(error("invalid_page", "消息分页范围无效"));
        }
        let state = self.inner.websockets.lock();
        let session = state
            .sessions
            .get(&request.session_id)
            .filter(|session| session.owner == request.owner_id)
            .ok_or_else(|| error("ws_session_unavailable", "会话记录已回收"))?;
        let mut rows = session.messages.iter().rev().filter(|record| {
            request
                .before_sequence
                .is_none_or(|before| record.meta.sequence < before)
        });
        let items: Vec<_> = rows
            .by_ref()
            .take(request.limit as usize)
            .map(|record| record.meta.clone())
            .collect();
        let next_before = rows
            .next()
            .and_then(|_| items.last().map(|row| row.sequence));
        Ok(CollectionWsMessagePage {
            items,
            next_before,
            retained: session.meta.retained_messages,
            dropped: session.meta.dropped_messages,
        })
    }
    pub async fn websocket_content(
        &self,
        request: GetCollectionWsContentRequest,
    ) -> AppResult<CollectionWsMessageContent> {
        self.ws_owner(&request.owner_id)?;
        validate_id(&request.session_id)?;
        let permit = self
            .inner
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "消息读取繁忙，请稍后重试"))?;
        let (message, data, truncated) = {
            let state = self.inner.websockets.lock();
            let record = state
                .sessions
                .get(&request.session_id)
                .filter(|session| session.owner == request.owner_id)
                .and_then(|session| {
                    session
                        .messages
                        .iter()
                        .find(|record| record.meta.sequence == request.sequence)
                })
                .ok_or_else(|| error("ws_message_unavailable", "消息已淘汰或会话已回收"))?;
            (record.meta.clone(), record.data.clone(), record.truncated)
        };
        self.inner
            .jobs
            .spawn_blocking(move || {
                use base64::Engine;
                let _permit = permit;
                let (text, hex, base64) = match request.format {
                    CollectionWsContentFormat::Text => (
                        Some(String::from_utf8_lossy(&data).into_owned()),
                        None,
                        None,
                    ),
                    CollectionWsContentFormat::Hex => (
                        None,
                        Some(
                            data.iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect::<String>(),
                        ),
                        None,
                    ),
                    CollectionWsContentFormat::Base64 => (
                        None,
                        None,
                        Some(base64::engine::general_purpose::STANDARD.encode(data)),
                    ),
                };
                Ok(CollectionWsMessageContent {
                    message,
                    text,
                    hex,
                    base64,
                    truncated,
                })
            })
            .await
            .map_err(|_| error("worker_failed", "消息读取异常结束"))?
    }
    pub fn websocket_handshake(
        &self,
        owner: String,
        id: String,
    ) -> AppResult<CollectionWsHandshake> {
        self.ws_owner(&owner)?;
        validate_id(&id)?;
        self.inner
            .websockets
            .lock()
            .sessions
            .get(&id)
            .filter(|session| session.owner == owner)
            .and_then(|session| session.handshake.clone())
            .ok_or_else(|| error("ws_handshake_unavailable", "握手记录尚未生成或已回收"))
    }
}
