use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel;
use tokio::sync::{Notify, Semaphore, watch};
use tokio_util::sync::CancellationToken;

use super::chat_replay::{AiReasoningSnapshot, StreamDisplay};
use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::modules::ai::chat::{
    AiChatRole, AiChatTaskStatus, AiChatUsage, ChatHistoryStreamOptions, RequestHistoryMessage,
    estimate_parts, normalized_attachment_media_type, stream_chat_history, valid_file_name,
    validate_attachment,
};
use crate::modules::ai::domain::ExtraBodySelection;
use crate::modules::ai::service::{
    AiChatRequestMessage, AiChatRequestPart, AiService, AiStreamResult,
};
use crate::tasks::{TaskRegistry, TaskState};

const MAX_ACTIVE_TRANSIENT_CHATS: usize = 8;
const MAX_TRANSIENT_MESSAGES: usize = 100;
pub(super) const MAX_TRANSIENT_HISTORY_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_USER_MESSAGE_BYTES: usize = 64 * 1024;
pub(super) const MAX_ASSISTANT_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
use super::attachments::{Budget as AttachmentBudget, PAYLOAD_BYTES};
const EVENT_FLUSH_INTERVAL: Duration = Duration::from_millis(50);
const STREAM_WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const TRANSIENT_CANCEL_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiTransientChatAttachment {
    pub file_name: String,
    pub media_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiTransientChatMessage {
    pub role: AiChatRole,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<AiTransientChatAttachment>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartAiTransientChatRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeSelection>,
    pub session_id: String,
    pub model_config_id: Option<String>,
    pub messages: Vec<AiTransientChatMessage>,
    #[serde(default)]
    pub extra_body_selections: Vec<ExtraBodySelection>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelAiTransientChatRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiTransientChatIdentity {
    pub session_id: String,
    pub task_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetachAiTransientChatRequest {
    pub session_id: String,
    pub task_id: String,
    pub channel_id: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiTransientChatTask {
    pub replayable: bool,
    pub task_id: String,
    pub session_id: String,
    pub status: AiChatTaskStatus,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AiTransientChatStreamPayload {
    Knowledge {
        receipt: crate::modules::knowledge::retrieval::KnowledgeReceipt,
    },
    Started {
        task: AiTransientChatTask,
    },
    ReasoningDelta {
        delta: String,
    },
    ReasoningSnapshot {
        thought: AiReasoningSnapshot,
    },
    TextDelta {
        delta: String,
        snapshot: bool,
    },
    ContextTrimmed {
        turns: u32,
    },
    Usage {
        usage: AiChatUsage,
    },
    Completed {
        content: String,
        usage: AiChatUsage,
    },
    Cancelled {
        content: String,
    },
    Failed {
        code: String,
        message: String,
        retryable: bool,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiTransientChatStreamEvent {
    pub sequence: u32,
    pub task_id: String,
    pub session_id: String,
    pub payload: AiTransientChatStreamPayload,
}

#[derive(Clone)]
pub struct AiTransientChatService {
    knowledge_documents: Option<Arc<crate::modules::knowledge::document_service::KnowledgeDocumentService>>,
    inner: Arc<AiTransientChatInner>,
}

struct AiTransientChatInner {
    tasks: TaskRegistry,
    active: Mutex<HashMap<String, ActiveTransientChatTask>>,
    // Reserve a slot before detaching. Completed but unobserved responses use the
    // same slots, never the database or the quota for active model requests.
    replay: Mutex<HashMap<String, ActiveTransientChatTask>>,
    blocking_slots: Arc<Semaphore>,
}

#[derive(Clone)]
struct ActiveTransientChatTask {
    knowledge: Arc<Mutex<Option<crate::modules::knowledge::retrieval::KnowledgeReceipt>>>,
    task: AiTransientChatTask,
    cancellation: CancellationToken,
    abort_handle: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
    status: watch::Sender<AiChatTaskStatus>,
    channel: Arc<Mutex<Option<Channel<AiTransientChatStreamEvent>>>>,
    text: Arc<Mutex<String>>,
    text_updates: Arc<Notify>,
    delivered_bytes: Arc<AtomicUsize>,
    event_lock: Arc<Mutex<()>>,
    sequence: Arc<AtomicU32>,
    display: Arc<Mutex<StreamDisplay>>,
    terminal: Arc<Mutex<Option<AiTransientChatStreamPayload>>>,
}

impl AiTransientChatService {
    pub fn new(tasks: TaskRegistry, blocking_slots: Arc<Semaphore>) -> Self {
        Self {
            knowledge_documents: None,
            inner: Arc::new(AiTransientChatInner {
                tasks,
                active: Mutex::new(HashMap::new()),
                replay: Mutex::new(HashMap::new()),
                blocking_slots,
            }),
        }
    }

    pub(crate) fn with_knowledge_documents(
        mut self,
        documents: Arc<crate::modules::knowledge::document_service::KnowledgeDocumentService>,
    ) -> Self {
        self.knowledge_documents = Some(documents);
        self
    }

    pub fn shutdown(&self) {
        self.inner.replay.lock().clear();
        for active in self.inner.active.lock().values() {
            active.cancellation.cancel();
        }
    }

    pub async fn wait_for_shutdown(&self) {
        let mut receivers: Vec<_> = self
            .inner
            .active
            .lock()
            .values()
            .map(|active| active.status.subscribe())
            .collect();
        for receiver in &mut receivers {
            while !receiver.borrow_and_update().is_terminal() {
                if receiver.changed().await.is_err() {
                    break;
                }
            }
        }
    }

    pub fn start(
        &self,
        ai: Arc<AiService>,
        request: StartAiTransientChatRequest,
        channel: Channel<AiTransientChatStreamEvent>,
    ) -> AppResult<AiTransientChatTask> {
        validate_transient_request(&request)?;
        let session_id = valid_session_id(&request.session_id)?;
        let registration = {
            let mut active = self.inner.active.lock();
            if active.contains_key(&session_id) {
                return Err(AppErrorDto::new(
                    "ai.transient_chat_task_active",
                    "该侧边聊天正在生成回复",
                ));
            }
            if active.len() >= MAX_ACTIVE_TRANSIENT_CHATS {
                return Err(AppErrorDto::new(
                    "ai.transient_chat_task_limit",
                    "同时运行的临时聊天已达到上限",
                ));
            }
            let mut replay = self.inner.replay.lock();
            replay.remove(&session_id);
            let replayable = replay.len() < MAX_ACTIVE_TRANSIENT_CHATS;
            let registration = if replayable {
                self.inner
                    .tasks
                    .register_hosted(session_id.clone(), "ai-transient-chat")
            } else {
                // Capacity is an admission check for handoff only. Keep the live UI
                // and its channel protected without refusing an otherwise valid send.
                self.inner
                    .tasks
                    .register(session_id.clone(), "ai-transient-chat")
            };
            self.inner
                .tasks
                .set_state(&registration.id, TaskState::Running);
            let task = AiTransientChatTask {
                replayable,
                task_id: registration.id.clone(),
                session_id: session_id.clone(),
                status: AiChatTaskStatus::Running,
            };
            let (status, _) = watch::channel(AiChatTaskStatus::Running);
            active.insert(
                session_id.clone(),
                ActiveTransientChatTask {
                    knowledge: Arc::default(),
                    task,
                    cancellation: registration.cancellation.clone(),
                    abort_handle: Arc::new(Mutex::new(None)),
                    status,
                    channel: Arc::new(Mutex::new(Some(channel))),
                    text: Arc::new(Mutex::new(String::new())),
                    text_updates: Arc::new(Notify::new()),
                    delivered_bytes: Arc::new(AtomicUsize::new(0)),
                    event_lock: Arc::new(Mutex::new(())),
                    sequence: Default::default(),
                    display: Default::default(),
                    terminal: Default::default(),
                },
            );
            if replayable && let Some(item) = active.get(&session_id) {
                replay.insert(session_id.clone(), item.clone());
            }
            registration
        };
        let active = self
            .inner
            .active
            .lock()
            .get(&session_id)
            .cloned()
            .ok_or_else(|| {
                self.inner.tasks.remove(&registration.id);
                AppErrorDto::new("ai.transient_chat_start_failed", "无法启动临时聊天")
            })?;
        tracing::info!(
            target: "ai::task",
            task_id = %active.task.task_id,
            session_id,
            state = "running",
            "transient AI chat task entered running state"
        );
        send_active(
            &active,
            AiTransientChatStreamPayload::Started {
                task: active.task.clone(),
            },
        );
        let task = active.task.clone();
        let service = self.clone();
        let worker_active = active.clone();
        let worker = tauri::async_runtime::spawn(async move {
            service.run_generation(ai, worker_active, request).await;
        });
        let mut handle = active.abort_handle.lock();
        if !active.status.borrow().is_terminal() {
            *handle = Some(worker);
        }
        Ok(task)
    }

    fn retained(&self, session_id: &str, task_id: &str) -> Option<ActiveTransientChatTask> {
        self.inner
            .replay
            .lock()
            .get(session_id)
            .filter(|item| item.task.task_id == task_id)
            .cloned()
    }

    pub fn subscribe(
        &self,
        request: AiTransientChatIdentity,
        channel: Channel<AiTransientChatStreamEvent>,
    ) -> AppResult<AiTransientChatTask> {
        let session = valid_session_id(&request.session_id)?;
        let active = self.retained(&session, &request.task_id).ok_or_else(|| {
            AppErrorDto::new("ai.transient_chat_missing", "本次运行中已无该临时会话")
        })?;
        let _events = active.event_lock.lock();
        *active.channel.lock() = Some(channel);
        let mut task = active.task.clone();
        task.status = *active.status.borrow();
        deliver(
            &active,
            AiTransientChatStreamPayload::Started { task: task.clone() },
        );
        if let Some(receipt) = active.knowledge.lock().clone() {
            deliver(&active, AiTransientChatStreamPayload::Knowledge { receipt });
        }
        let text = active.text.lock().clone();
        active.delivered_bytes.store(text.len(), Ordering::Release);
        deliver(
            &active,
            AiTransientChatStreamPayload::TextDelta {
                delta: text,
                snapshot: true,
            },
        );
        let display = active.display.lock();
        if let Some(usage) = &display.usage {
            deliver(
                &active,
                AiTransientChatStreamPayload::Usage {
                    usage: usage.clone(),
                },
            );
        }
        deliver(
            &active,
            AiTransientChatStreamPayload::ReasoningSnapshot {
                thought: display.thought.clone(),
            },
        );
        if let Some(terminal) = active.terminal.lock().clone() {
            deliver(&active, terminal);
            active.channel.lock().take();
        }
        Ok(task)
    }

    pub fn detach(&self, request: DetachAiTransientChatRequest) -> AppResult<()> {
        let session = valid_session_id(&request.session_id)?;
        if let Some(active) = self.retained(&session, &request.task_id) {
            let _events = active.event_lock.lock();
            let mut consumer = active.channel.lock();
            if consumer
                .as_ref()
                .is_some_and(|channel| channel.id() == request.channel_id)
            {
                *consumer = None;
            }
        }
        Ok(())
    }

    pub async fn close(&self, request: AiTransientChatIdentity) -> AppResult<()> {
        let session = valid_session_id(&request.session_id)?;
        let current = self.inner.active.lock().get(&session).cloned();
        if let Some(active) = current.filter(|item| item.task.task_id == request.task_id) {
            self.cancel_task(active).await?;
        }
        let mut replay = self.inner.replay.lock();
        if replay
            .get(&session)
            .is_some_and(|item| item.task.task_id == request.task_id)
        {
            replay.remove(&session);
        }
        Ok(())
    }

    pub async fn cancel_session(&self, session_id: &str) -> AppResult<EmptyResponse> {
        let session = valid_session_id(session_id)?;
        let active = self.inner.active.lock().get(&session).cloned();
        if let Some(active) = active {
            return self.cancel_task(active).await;
        }
        Ok(EmptyResponse { ok: true })
    }

    async fn cancel_task(&self, active: ActiveTransientChatTask) -> AppResult<EmptyResponse> {
        let session_id = &active.task.session_id;
        let mut receiver = active.status.subscribe();
        {
            let _events = active.event_lock.lock();
            if active.status.borrow().is_terminal() {
                return Ok(EmptyResponse { ok: true });
            }
            active.status.send_replace(AiChatTaskStatus::Cancelling);
        }
        self.inner.tasks.cancel(&active.task.task_id);
        active.cancellation.cancel();
        if tokio::time::timeout(TRANSIENT_CANCEL_GRACE, async {
            loop {
                let status = *receiver.borrow_and_update();
                if status.is_terminal() || receiver.changed().await.is_err() {
                    break;
                }
            }
        })
        .await
        .is_err()
        {
            tracing::warn!(
                task_id = %active.task.task_id,
                session_id,
                "transient AI chat ignored graceful cancellation; aborting worker"
            );
            let worker = active.abort_handle.lock().take();
            if let Some(worker) = worker {
                worker.abort();
                let _ = worker.await;
            }
            let content = active.text.lock().clone();
            self.finish_task(
                &active,
                AiChatTaskStatus::Cancelled,
                AiTransientChatStreamPayload::Cancelled { content },
            );
        }
        Ok(EmptyResponse { ok: true })
    }

    async fn run_generation(
        &self,
        ai: Arc<AiService>,
        active: ActiveTransientChatTask,
        request: StartAiTransientChatRequest,
    ) {
        let worker_stop = CancellationToken::new();
        let _stop_on_abort = worker_stop.clone().drop_guard();
        let delivery_active = active.clone();
        let delivery_stop = worker_stop.clone();
        let mut delivery_worker = tauri::async_runtime::spawn(async move {
            deliver_text_updates(delivery_active, delivery_stop).await;
        });
        // Preparation may use a bounded blocking worker to validate inline attachments.
        // Keep owning that worker until it observes cancellation instead of dropping its
        // JoinHandle and leaving detached validation work behind.
        let outcome = self.execute_generation(&ai, &active, request).await;
        worker_stop.cancel();
        let should_abort_delivery = if active.cancellation.is_cancelled() {
            true
        } else {
            tokio::time::timeout(STREAM_WORKER_SHUTDOWN_TIMEOUT, &mut delivery_worker)
                .await
                .is_err()
        };
        if should_abort_delivery {
            delivery_worker.abort();
            let _ = delivery_worker.await;
        }
        match outcome {
            Ok((result, trimmed_turns)) => {
                let usage = AiChatUsage {
                    breakdown: result.usage.breakdown,
                    input_tokens: result.usage.input_tokens,
                    output_tokens: result.usage.output_tokens,
                    context_limit: Some(result.model.config.effective_chat_context_window()),
                    retained_context_tokens: None,
                    trimmed_turns,
                };
                send_active(
                    &active,
                    AiTransientChatStreamPayload::Usage {
                        usage: usage.clone(),
                    },
                );
                self.finish_task(
                    &active,
                    AiChatTaskStatus::Completed,
                    AiTransientChatStreamPayload::Completed {
                        content: result.text,
                        usage,
                    },
                );
            }
            Err(error) if error.code == "ai.cancelled" => {
                let content = active.text.lock().clone();
                self.finish_task(
                    &active,
                    AiChatTaskStatus::Cancelled,
                    AiTransientChatStreamPayload::Cancelled { content },
                );
            }
            Err(error) => {
                tracing::warn!(
                    target: "ai::task",
                    task_id = %active.task.task_id,
                    session_id = %active.task.session_id,
                    error_code = %error.code,
                    request_id = %error.request_id,
                    retryable = error.retryable,
                    "transient AI chat generation failed"
                );
                self.finish_task(
                    &active,
                    AiChatTaskStatus::Failed,
                    AiTransientChatStreamPayload::Failed {
                        code: error.code,
                        message: error.message,
                        retryable: error.retryable,
                    },
                );
            }
        }
    }

    async fn execute_generation(
        &self,
        ai: &AiService,
        active: &ActiveTransientChatTask,
        request: StartAiTransientChatRequest,
    ) -> AppResult<(AiStreamResult, u32)> {
        let StartAiTransientChatRequest {
            knowledge,
            model_config_id,
            messages,
            extra_body_selections,
            ..
        } = request;
        let knowledge_query = knowledge.as_ref()
            .and_then(|_| messages.last()).map(|m| m.content.clone());
        let material = if let Some(selection) = knowledge {
            let query = messages.last().map_or("", |m| m.content.trim());
            let prepared = match self.knowledge_documents.as_ref() {
                Some(documents) => documents.prepare_search(selection.clone()).await
                    .map(|scope| (documents, scope)),
                None => Err(super::chat::knowledge::unavailable()),
            };
            let (receipt, result) = match prepared {
                Ok((documents, scope)) => super::chat::knowledge::retrieve(
                    documents, &scope, query, &active.cancellation, &[],
                ).await,
                Err(error) => (
                    crate::modules::knowledge::retrieval::KnowledgeReceipt::rejected(
                        selection, query, &error,
                    ),
                    Err(error),
                ),
            };
            send_active(active, AiTransientChatStreamPayload::Knowledge { receipt });
            Some(result?)
        } else {
            None
        };
        let mut messages = self
            .prepare_request_history(messages, &active.cancellation)
            .await?;
        if let Some(material) = material {
            super::chat::append_retrieval_material(&mut messages, material);
        }
        // Hand the in-memory history to the exact same model resolution,
        // context trimming, retry and stream path as the main chat.
        let trim_active = active.clone();
        let delta_active = active.clone();
        let knowledge_citations = super::chat::knowledge::citations(active.knowledge.lock().iter());
        stream_chat_history(
            ai,
            model_config_id.as_deref(),
            &mut messages,
            ChatHistoryStreamOptions {
                knowledge_query: knowledge_query.as_deref(),
                knowledge_citations,
                restore_text: &|text| {
                    let _guard = active.event_lock.lock();
                    *active.text.lock() = text.to_owned();
                    active.delivered_bytes.store(text.len(), Ordering::Release);
                    active.display.lock().text(text, true);
                    deliver(active, AiTransientChatStreamPayload::TextDelta {
                        delta: text.to_owned(), snapshot: true,
                    });
                },
                publish_usage: &|usage| {
                    send_active(&active, AiTransientChatStreamPayload::Usage { usage })
                },
                extra_body_selections: &extra_body_selections,
                allow_trimming: true,
                stored_task: None,
                publish_reasoning: &|delta| {
                    send_active(
                        &active,
                        AiTransientChatStreamPayload::ReasoningDelta { delta },
                    )
                },
            },
            &active.cancellation,
            move |trimmed| {
                let active = trim_active.clone();
                async move {
                    send_active(
                        &active,
                        AiTransientChatStreamPayload::ContextTrimmed { turns: trimmed },
                    );
                    Ok(())
                }
            },
            move |delta| {
                {
                    let mut text = delta_active.text.lock();
                    text.push_str(delta);
                    if text.len() > MAX_ASSISTANT_MESSAGE_BYTES {
                        return Err(AppErrorDto::new(
                            "ai.response_too_large",
                            "模型回复超过 2MB 上限",
                        ));
                    }
                }
                delta_active.text_updates.notify_one();
                Ok(())
            },
        )
        .await
    }

    async fn prepare_request_history(
        &self,
        messages: Vec<AiTransientChatMessage>,
        cancellation: &CancellationToken,
    ) -> AppResult<Vec<RequestHistoryMessage>> {
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled_error()),
            result = self.inner.blocking_slots.clone().acquire_owned() => {
                result.map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?
            }
        };
        let cancellation = cancellation.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut output = Vec::with_capacity(messages.len());
            let mut budget = AttachmentBudget::default();
            for message in messages {
                if cancellation.is_cancelled() {
                    return Err(cancelled_error());
                }
                let mut parts = Vec::new();
                if !message.content.trim().is_empty() {
                    parts.push(AiChatRequestPart::Text(message.content));
                }
                for attachment in message.attachments {
                    let file_name = valid_file_name(&attachment.file_name)?;
                    let reported_media_type =
                        normalized_attachment_media_type(&file_name, &attachment.media_type);
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(attachment.data_base64)
                        .map_err(|_| {
                            AppErrorDto::new("ai.attachment_invalid_base64", "附件数据无效")
                        })?;
                    let (kind, media_type) = validate_attachment(&reported_media_type, &bytes)?;
                    budget.add(kind, &media_type, bytes.len(), false)?;
                    if super::attachments::is_archive(&media_type) {
                        parts.extend(super::chat::archive_parts(&file_name, &bytes)?);
                        continue;
                    }
                    match kind {
                        crate::modules::ai::chat::AiChatAttachmentKind::File => {
                            parts.push(AiChatRequestPart::File {
                                name: file_name,
                                mime: media_type,
                                data: base64::engine::general_purpose::STANDARD.encode(bytes),
                            });
                        }
                        crate::modules::ai::chat::AiChatAttachmentKind::Image => {
                            parts.push(AiChatRequestPart::ImageDataUrl(format!(
                                "data:{media_type};base64,{}",
                                base64::engine::general_purpose::STANDARD.encode(bytes)
                            )));
                        }
                        crate::modules::ai::chat::AiChatAttachmentKind::Text => {
                            let text = String::from_utf8(bytes).map_err(|_| {
                                AppErrorDto::new(
                                    "ai.attachment_invalid_utf8",
                                    "文本附件不是有效 UTF-8",
                                )
                            })?;
                            parts.push(AiChatRequestPart::FileText(format!(
                                "--- 附件：{file_name} ---\n{text}\n--- 附件结束 ---"
                            )));
                        }
                    }
                }
                let is_user = message.role == AiChatRole::User;
                let token_estimate = estimate_parts(&parts);
                output.push(RequestHistoryMessage {
                    request: AiChatRequestMessage {
                        role: if is_user { "user" } else { "assistant" },
                        parts,
                    },
                    token_estimate,
                    is_user,
                    sequence: None,
                });
            }
            Ok(output)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "transient chat attachment worker failed");
            AppErrorDto::new("ai.attachment_validation_failed", "无法校验附件")
        })?
    }

    fn finish_task(
        &self,
        active: &ActiveTransientChatTask,
        status: AiChatTaskStatus,
        payload: AiTransientChatStreamPayload,
    ) {
        let _events = active.event_lock.lock();
        if active.status.borrow().is_terminal() {
            return;
        }
        *active.terminal.lock() = Some(payload.clone());
        let task_state = match status {
            AiChatTaskStatus::Completed => TaskState::Completed,
            AiChatTaskStatus::Cancelled => TaskState::Cancelled,
            AiChatTaskStatus::Failed => TaskState::Failed,
            AiChatTaskStatus::Running | AiChatTaskStatus::Pausing | AiChatTaskStatus::Paused => {
                TaskState::Running
            }
            AiChatTaskStatus::Cancelling => TaskState::Cancelling,
        };
        self.inner.tasks.set_state(&active.task.task_id, task_state);
        let mut running = self.inner.active.lock();
        if running
            .get(&active.task.session_id)
            .is_some_and(|current| current.task.task_id == active.task.task_id)
        {
            running.remove(&active.task.session_id);
        }
        drop(running);
        self.inner.tasks.remove(&active.task.task_id);
        active.status.send_replace(status);
        active.abort_handle.lock().take();
        deliver(active, payload);
        active.channel.lock().take();
        tracing::info!(
            target: "ai::task",
            task_id = %active.task.task_id,
            session_id = %active.task.session_id,
            state = ?status,
            "transient AI chat task reached terminal state"
        );
    }
}

fn validate_transient_request(request: &StartAiTransientChatRequest) -> AppResult<()> {
    if request.messages.is_empty() || request.messages.len() > MAX_TRANSIENT_MESSAGES {
        return Err(AppErrorDto::new(
            "ai.transient_chat_invalid_history",
            "临时聊天历史不能为空且不能超过 100 条消息",
        ));
    }
    if request.messages.last().map(|message| message.role) != Some(AiChatRole::User) {
        return Err(AppErrorDto::new(
            "ai.transient_chat_invalid_history",
            "临时聊天必须以用户消息开始生成",
        ));
    }
    let mut total_text_bytes = 0_usize;
    let mut total_encoded_attachment_bytes = 0_usize;
    for message in &request.messages {
        let content_limit = if message.role == AiChatRole::User {
            MAX_USER_MESSAGE_BYTES
        } else {
            MAX_ASSISTANT_MESSAGE_BYTES
        };
        if message.content.len() > content_limit
            || (message.role == AiChatRole::User
                && message.content.trim().is_empty()
                && message.attachments.is_empty())
            || (message.role == AiChatRole::Assistant && !message.attachments.is_empty())
        {
            return Err(AppErrorDto::new(
                "ai.transient_chat_invalid_message",
                "临时聊天消息或附件无效",
            ));
        }
        total_text_bytes = total_text_bytes.saturating_add(message.content.len());
        total_encoded_attachment_bytes = total_encoded_attachment_bytes.saturating_add(
            message
                .attachments
                .iter()
                .map(|attachment| attachment.data_base64.len())
                .sum::<usize>(),
        );
    }
    if total_text_bytes > MAX_TRANSIENT_HISTORY_TEXT_BYTES {
        return Err(AppErrorDto::new(
            "ai.transient_chat_history_too_large",
            "临时聊天文本历史不能超过 2MB",
        ));
    }
    if total_encoded_attachment_bytes > PAYLOAD_BYTES {
        return Err(AppErrorDto::new(
            "ai.attachment_total_limit",
            "图片及文件编码后请求不能超过 512 MB",
        ));
    }
    Ok(())
}

fn valid_session_id(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 96
        || value
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(AppErrorDto::new(
            "ai.transient_chat_invalid_session",
            "临时聊天标识无效",
        ));
    }
    Ok(value.to_string())
}

fn cancelled_error() -> AppErrorDto {
    AppErrorDto::new("ai.cancelled", "AI 请求已取消")
}

fn send_active(active: &ActiveTransientChatTask, payload: AiTransientChatStreamPayload) {
    let _event_guard = active.event_lock.lock();
    if active.status.borrow().is_terminal() {
        return;
    }
    match &payload {
        AiTransientChatStreamPayload::Knowledge { receipt } => {
            *active.knowledge.lock() = Some(receipt.clone());
        }
        AiTransientChatStreamPayload::ReasoningDelta { delta } => {
            active.display.lock().reason(delta)
        }
        AiTransientChatStreamPayload::Usage { usage } => {
            active.display.lock().usage = Some(usage.clone())
        }
        _ => {}
    }
    deliver(active, payload);
}

// Caller owns event_lock through the snapshot and subsequent sequence allocation.
fn deliver(active: &ActiveTransientChatTask, payload: AiTransientChatStreamPayload) {
    let mut channel = active.channel.lock();
    let Some(consumer) = channel.as_ref() else {
        return;
    };
    let event = AiTransientChatStreamEvent {
        sequence: active
            .sequence
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1),
        task_id: active.task.task_id.clone(),
        session_id: active.task.session_id.clone(),
        payload,
    };
    let started = Instant::now();
    let disconnected = consumer.send(event).is_err();
    if disconnected {
        *channel = None;
    }
    if started.elapsed() >= Duration::from_millis(16) {
        tracing::warn!(
            task_id = %active.task.task_id,
            session_id = %active.task.session_id,
            elapsed_ms = started.elapsed().as_millis(),
            disconnected,
            "transient AI chat IPC send was slow"
        );
    }
}

async fn deliver_text_updates(active: ActiveTransientChatTask, stop: CancellationToken) {
    loop {
        tokio::select! {
            _ = stop.cancelled() => {
                send_unsent_text(&active);
                break;
            }
            _ = active.text_updates.notified() => {}
        }
        tokio::select! {
            _ = stop.cancelled() => {
                send_unsent_text(&active);
                break;
            }
            _ = tokio::time::sleep(EVENT_FLUSH_INTERVAL) => send_unsent_text(&active),
        }
    }
}

fn send_unsent_text(active: &ActiveTransientChatTask) {
    let _events = active.event_lock.lock();
    if active.cancellation.is_cancelled() || active.status.borrow().is_terminal() {
        return;
    }
    let text = active.text.lock();
    let start = active
        .delivered_bytes
        .load(Ordering::Acquire)
        .min(text.len());
    if start == text.len() {
        return;
    }
    let (delta, snapshot) = text
        .get(start..)
        .map_or_else(|| (text.clone(), true), |value| (value.to_string(), false));
    active.delivered_bytes.store(text.len(), Ordering::Release);
    drop(text);
    active.display.lock().text(&delta, snapshot);
    deliver(
        active,
        AiTransientChatStreamPayload::TextDelta { delta, snapshot },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: AiChatRole, content: &str) -> AiTransientChatMessage {
        AiTransientChatMessage {
            role,
            content: content.to_string(),
            attachments: Vec::new(),
        }
    }

    #[tokio::test]
    async fn transient_handoff_keeps_one_local_model_request_and_replays_the_terminal_once() {
        use crate::modules::ai::chat::agent_tests::{fixture, mock_provider};
        let (url, requests, provider) = mock_provider().await;
        let (_dir, chat, ai, _first, second) = fixture(&url).await;
        let service =
            AiTransientChatService::new(TaskRegistry::default(), Arc::new(Semaphore::new(4)));
        let session_id = format!("browser-{}", uuid::Uuid::new_v4());
        let first = Channel::new(|_| Ok(()));
        let original = first.id();
        let task = service
            .start(
                ai,
                StartAiTransientChatRequest {
                    knowledge: None,
                    session_id: session_id.clone(),
                    model_config_id: Some(second.id),
                    messages: vec![message(AiChatRole::User, "plain benchmark fixture")],
                    extra_body_selections: vec![],
                },
                first,
            )
            .unwrap();
        let identity = || AiTransientChatIdentity {
            session_id: session_id.clone(),
            task_id: task.task_id.clone(),
        };
        let detach = || DetachAiTransientChatRequest {
            task_id: task.task_id.clone(),
            session_id: session_id.clone(),
            channel_id: original,
        };
        service.detach(detach()).unwrap();
        let retained = service.retained(&session_id, &task.task_id).unwrap();
        assert!(!retained.cancellation.is_cancelled());
        let mut state = retained.status.subscribe();
        tokio::time::timeout(
            Duration::from_secs(10),
            state.wait_for(|value| value.is_terminal()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(*state.borrow(), AiChatTaskStatus::Completed);
        let events = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let captured = events.clone();
        let restored = service
            .subscribe(
                identity(),
                Channel::new(move |body| {
                    if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                        captured.lock().push(serde_json::from_str(&json).unwrap());
                    }
                    Ok(())
                }),
            )
            .unwrap();
        assert_eq!(restored.task_id, task.task_id);
        service.detach(detach()).unwrap();
        {
            let events = events.lock();
            assert_eq!(events.first().unwrap()["payload"]["type"], "started");
            assert_eq!(events.last().unwrap()["payload"]["type"], "completed");
            assert_eq!(
                events.last().unwrap()["payload"]["content"],
                "Reply from model-two"
            );
            assert!(
                events
                    .windows(2)
                    .all(|pair| pair[0]["sequence"].as_u64().unwrap() + 1
                        == pair[1]["sequence"].as_u64().unwrap())
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event["payload"]["type"] == "completed")
                    .count(),
                1
            );
        }
        service
            .close(AiTransientChatIdentity {
                session_id: session_id.clone(),
                task_id: uuid::Uuid::new_v4().to_string(),
            })
            .await
            .unwrap();
        assert!(service.retained(&session_id, &task.task_id).is_some());
        service.close(identity()).await.unwrap();
        service.close(identity()).await.unwrap();
        assert!(service.retained(&session_id, &task.task_id).is_none());
        assert_eq!(requests.lock().len(), 1);
        assert_eq!(requests.lock()[0]["model"], "model-two");
        service.shutdown();
        service.wait_for_shutdown().await;
        chat.shutdown();
        chat.wait_for_shutdown().await;
        provider.abort();
        let _ = provider.await;
    }

    #[test]
    fn transient_chat_requires_a_final_user_message() {
        let request = StartAiTransientChatRequest {
            knowledge: None,
            session_id: "chat-test".to_string(),
            model_config_id: None,
            messages: vec![message(AiChatRole::Assistant, "answer")],
            extra_body_selections: Vec::new(),
        };

        let error = validate_transient_request(&request).expect_err("must reject history");

        assert_eq!(error.code, "ai.transient_chat_invalid_history");
    }

    #[test]
    fn transient_chat_accepts_memory_only_text_history() {
        let request = StartAiTransientChatRequest {
            knowledge: None,
            session_id: "chat-test".to_string(),
            model_config_id: None,
            messages: vec![
                message(AiChatRole::User, "hello"),
                message(AiChatRole::Assistant, "hi"),
                message(AiChatRole::User, "continue"),
            ],
            extra_body_selections: Vec::new(),
        };

        assert!(validate_transient_request(&request).is_ok());
    }

    #[test]
    fn transient_chat_rejects_persistent_style_empty_history() {
        let request = StartAiTransientChatRequest {
            knowledge: None,
            session_id: "chat-test".to_string(),
            model_config_id: None,
            messages: Vec::new(),
            extra_body_selections: Vec::new(),
        };

        let error = validate_transient_request(&request).expect_err("must reject empty history");

        assert_eq!(error.code, "ai.transient_chat_invalid_history");
    }
}
