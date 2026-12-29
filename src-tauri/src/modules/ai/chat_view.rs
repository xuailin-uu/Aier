//! Volatile handoff for one main window. No execution or configuration changes
//! are permitted during restore. Attachments are checked against their owner.
use super::*;
use crate::modules::translation::domain::TranslationProviderKind;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

// Match the existing aggregate queue text budget. An oversized view keeps
// its original editor and request channel. No input or response is truncated.
const VIEW_BYTES: usize = 128 * MAX_USER_MESSAGE_BYTES;

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiComposerCommand {
    ContextCompression,
    ImageGeneration,
    Mcp,
    PlanMode,
    PromptLibrary,
    SecurityReview,
    Translation,
    WebSearch,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiTeamDraft {
    id: String,
    text: String,
    mentions: Vec<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    mention_starts: Option<Vec<u32>>,
    materials: Vec<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    generation: Option<u32>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    file_ids: Option<Vec<String>>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    quote_id: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    quote_file_id: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    panel: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    turn_id: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    job_id: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    anchor_id: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    anchor_offset: Option<f64>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    top: Option<f64>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    bottom: Option<bool>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    query: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    filter: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    #[specta(optional)]
    expanded: Option<bool>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiDraftImageOptions {
    aspect_ratio: Option<String>,
    image_size: Option<String>,
    quality: AiImageGenerationQuality,
    output_format: AiImageGenerationFormat,
    count: u8,
}

impl From<AiDraftImageOptions> for AiImageGenerationOptions {
    fn from(item: AiDraftImageOptions) -> Self {
        Self {
            aspect_ratio: item.aspect_ratio,
            image_size: item.image_size,
            quality: item.quality,
            output_format: item.output_format,
            count: item.count,
        }
    }
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSideAttachment {
    id: String,
    file_name: String,
    media_type: String,
    byte_size: u32,
    data_base64: String,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiSideStatus {
    Streaming,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSideMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeReceipt>,
    id: String,
    role: AiChatRole,
    status: AiSideStatus,
    content: String,
    attachments: Vec<AiSideAttachment>,
    usage: AiChatUsage,
    gpt: bool,
    thought: Option<AiReasoningSnapshot>,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSideSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeSelection>,
    input: String,
    selected_model_id: Option<String>,
    extra_body_selections: BTreeMap<String, Vec<String>>,
    task_id: Option<String>,
    assistant_message_id: Option<String>,
    attachments: Vec<AiSideAttachment>,
    messages: Vec<AiSideMessage>,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiDraftCompanionView {
    Closed,
    Split,
    Expanded,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiKnowledgeTab {
    receipts: Vec<crate::modules::knowledge::retrieval::KnowledgeReceipt>,
    index: u32,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSideTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    knowledge: Option<AiKnowledgeTab>,
    id: String,
    session: Option<AiSideSession>,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiTeamViewPosition {
    room_id: String,
    revision: u32,
    turn_id: Option<String>,
    job_id: Option<String>,
    reply_id: Option<String>,
    top: f64,
    bottom: bool,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiCreationViewPosition {
    text: String,
    date_from: String,
    date_to: String,
    format: Option<AiImageGenerationFormat>,
    quality: Option<AiImageGenerationQuality>,
    anchor_id: Option<String>,
    top: f64,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiChatView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeSelection>,
    version: u8,
    conversation_id: Option<String>,
    input: String,
    attachments: Vec<AiChatAttachment>,
    command: Option<AiComposerCommand>,
    translation_mode: bool,
    translation_provider: Option<TranslationProviderKind>,
    translation_target_language: String,
    image_model_id: Option<String>,
    image_options: BTreeMap<String, AiDraftImageOptions>,
    extra_body: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    team_drafts: BTreeMap<String, AiTeamDraft>,
    team_position: Option<AiTeamViewPosition>,
    creations: Option<AiCreationViewPosition>,
    companion_view: AiDraftCompanionView,
    active_tab_id: String,
    tabs: Vec<AiSideTab>,
    #[serde(default)]
    queue: Vec<queue::AiQueuedIntent>,
    // Read projection only. Never trust snapshots sent from the webview.
    #[serde(default)]
    pub recent: Vec<AiChatReceipt>,
    #[serde(default)]
    acknowledged_failures: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiChatReceipt {
    task_id: String,
    conversation_id: String,
    assistant_message_id: String,
    model_config_id: Option<String>,
    status: AiChatTaskStatus,
    thought: Option<AiReasoningSnapshot>,
    failure: Option<AiDetachedFailure>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiDetachedFailure {
    code: String,
    message: String,
    retryable: bool,
    generation_kind: AiChatGenerationKind,
}

#[derive(Default)]
pub(super) struct Recent {
    rows: std::collections::VecDeque<(usize, AiChatReceipt)>,
    size: usize,
}

impl Recent {
    pub(super) fn remember(
        &mut self,
        active: &ActiveChatTask,
        status: AiChatTaskStatus,
        error: Option<&AppErrorDto>,
    ) {
        // Team results are owned by the team revision feed. Internal generations
        // never belong to the desktop conversation.
        if active.team_run.is_some() || active.memory_only {
            return;
        }
        let task = &active.task;
        let display = active.display.lock();
        let thought = (display.thought.incomplete || display.retained_bytes() != 0)
            .then(|| display.thought.clone());
        let failure = error
            .filter(|e| {
                !task.agent_execution && active.scheduled.is_none() && e.code != "ai.cancelled"
            })
            .map(|e| AiDetachedFailure {
                code: e.code.clone(),
                message: e.message.clone(),
                retryable: e.retryable,
                generation_kind: task.generation_kind,
            });
        let size = display.retained_bytes()
            + failure
                .as_ref()
                .map_or(0, |e| e.code.len() + e.message.len());
        drop(display);
        // Same history depth as finished tasks. Only evict the ephemeral
        // rendering projection. Stored messages and execution are independent.
        while self.rows.len() >= 64 || self.size.saturating_add(size) > VIEW_BYTES {
            let Some((removed, _)) = self.rows.pop_front() else {
                return;
            };
            self.size -= removed;
        }
        self.size += size;
        self.rows.push_back((
            size,
            AiChatReceipt {
                task_id: task.task_id.clone(),
                conversation_id: task.conversation_id.clone(),
                assistant_message_id: task.assistant_message_id.clone(),
                model_config_id: task.model_config_id.clone(),
                status,
                thought,
                failure,
            },
        ));
    }

    fn acknowledge(&mut self, ids: &[String]) {
        for (_, receipt) in &mut self.rows {
            if ids.contains(&receipt.task_id) {
                receipt.failure = None;
            }
        }
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.rows.retain(|(_, row)| row.conversation_id != id);
        self.size = self.rows.iter().map(|(size, _)| size).sum();
    }
}

// Count queue bytes without building another large request. The view itself
// is serialized into a zeroing buffer and refused before an oversized write.
pub(super) struct ByteBudget {
    left: usize,
    bytes: Option<Zeroizing<Vec<u8>>>,
}

impl std::io::Write for ByteBudget {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.left = self
            .left
            .checked_sub(buf.len())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::FileTooLarge))?;
        if let Some(bytes) = &mut self.bytes {
            bytes.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl ByteBudget {
    pub(super) fn fits(value: &impl Serialize, left: usize) -> bool {
        serde_json::to_writer(Self { left, bytes: None }, value).is_ok()
    }
}

pub(super) struct HeldView {
    owner: String,
    revision: u32,
    bytes: Option<Arc<Zeroizing<Vec<u8>>>>,
    attachments: HashSet<String>,
}

fn stale() -> AppErrorDto {
    AppErrorDto::new("ai.stale_view", "会话视图已更新，旧窗口不能修改当前草稿")
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new("ai.invalid_view", "暂时无法接管聊天草稿，将保留原页面")
}

fn uuid(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

impl HeldView {
    pub(super) fn holds(&self, id: &str) -> bool {
        self.attachments.contains(id)
    }

    fn prepare(owner: String, revision: u32, view: Option<&AiChatView>) -> AppResult<Self> {
        if !uuid(&owner) || revision == 0 {
            return Err(stale());
        }
        let mut attachments = HashSet::new();
        let bytes = if let Some(view) = view {
            if view.version != 1
                || view.conversation_id.as_deref().is_some_and(|id| !uuid(id))
                || view.team_position.as_ref().is_some_and(|position| {
                    !uuid(&position.room_id)
                        || !position.top.is_finite()
                        || position.top < 0.0
                        || position.turn_id.as_deref().is_some_and(|id| !uuid(id))
                        || position.reply_id.as_deref().is_some_and(|id| !uuid(id))
                        || position.job_id.is_some() && position.turn_id.is_none()
                })
                || view.creations.as_ref().is_some_and(|position| {
                    !position.top.is_finite()
                        || position.top < 0.0
                        || position.anchor_id.as_deref().is_some_and(|id| !uuid(id))
                })
                || view.tabs.is_empty()
                || !view.tabs.iter().any(|tab| tab.id == view.active_tab_id)
                || view
                    .team_drafts
                    .iter()
                    .any(|(key, draft)| !key.split('/').all(uuid) || !uuid(&draft.id)
                        || draft.file_ids.as_ref().is_some_and(|files|files.iter().any(|id|!uuid(id)))
                        || [&draft.quote_id,&draft.quote_file_id,&draft.turn_id,&draft.anchor_id].into_iter().flatten().any(|id|!uuid(id))
                        || draft.top.is_some_and(|v|!v.is_finite() || v<0.0)
                        || draft.anchor_offset.is_some_and(|v|!v.is_finite() || v<0.0)
                        || draft.panel.as_deref().is_some_and(|p|!matches!(p,"tasks"|"info"|"notes"|"files"|"closed"|"usage")))
            {
                return Err(invalid());
            }
            let mut ids = HashSet::new();
            for tab in &view.tabs {
                if !tab.id.strip_prefix("browser-").is_some_and(uuid) || !ids.insert(&tab.id) {
                    return Err(invalid());
                }
                if let Some(side) = &tab.session {
                    if (side.task_id.is_none() && side.assistant_message_id.is_some())
                        || side.task_id.as_deref().is_some_and(|id| !uuid(id))
                        || side.assistant_message_id.as_ref().is_some_and(|id| {
                            !side.messages.iter().any(|message| {
                                message.id == *id
                                    && message.role == AiChatRole::Assistant
                                    && matches!(message.status, AiSideStatus::Streaming)
                            })
                        })
                    {
                        return Err(invalid());
                    }
                }
            }
            for attachment in &view.attachments {
                if view.conversation_id.is_none()
                    || !uuid(&attachment.id)
                    || !attachments.insert(attachment.id.clone())
                    || attachment.message_id.is_some()
                {
                    return Err(invalid());
                }
            }
            let mut budget = ByteBudget {
                left: VIEW_BYTES,
                bytes: Some(Zeroizing::new(Vec::new())),
            };
            if serde_json::to_writer(&mut budget, view).is_err() {
                return Err(AppErrorDto::new(
                    "ai.view_full",
                    "聊天草稿较大，将保留原页面",
                ));
            }
            Some(Arc::new(budget.bytes.ok_or_else(invalid)?))
        } else {
            None
        };
        Ok(Self {
            owner,
            revision,
            bytes,
            attachments,
        })
    }

    fn install(self, slot: &mut Option<Self>, authorized: impl FnOnce() -> bool) -> AppResult<()> {
        if !authorized() {
            return Err(stale());
        }
        if let Some(old) = slot.as_ref().filter(|old| old.owner == self.owner) {
            if self.revision == old.revision
                && self.bytes.as_deref().map(|v| v.as_slice())
                    == old.bytes.as_deref().map(|v| v.as_slice())
            {
                return Ok(());
            }
            if self.revision <= old.revision {
                return Err(stale());
            }
        }
        *slot = Some(self);
        Ok(())
    }
}

impl AiChatService {
    pub(super) async fn release_held_view(&self) {
        let view = self.inner.view.lock().take();
        *self.inner.queue.state.lock() = Default::default();
        *self.inner.recent.lock() = Default::default();
        self.inner.queue.wake.notify_waiters();
        // Real exit only. Already-sent attachments are no longer staged, so the
        // same cleanup is safe even if a model accepted the message in between.
        if let Some(view) = view {
            for id in view.attachments {
                let _ = self.remove_attachment(&id).await;
            }
        }
    }

    pub(crate) async fn save_view(
        &self,
        services: queue::QueueServices,
        owner: String,
        revision: u32,
        mut view: Option<AiChatView>,
        authorized: impl Fn() -> bool,
    ) -> AppResult<()> {
        if !authorized() || self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(stale());
        }
        let _gate = self.inner.queue.gate.lock().await;
        let mut acknowledged = Vec::new();
        if let Some(snapshot) = &mut view {
            snapshot.recent.clear();
            acknowledged = std::mem::take(&mut snapshot.acknowledged_failures);
            if acknowledged.len() > 64 || !acknowledged.iter().all(|id| uuid(id)) {
                return Err(invalid());
            }
        }
        let _attachments = if view
            .as_ref()
            .is_some_and(|value| !value.attachments.is_empty())
        {
            Some(self.inner.attachment_lock.lock().await)
        } else {
            None
        };
        if let Some(view) = &mut view {
            for attachment in &mut view.attachments {
                let row = sqlx::query("SELECT id,message_id,storage_key,file_name,media_type,byte_size,kind,created_at FROM ai_chat_attachments WHERE id=? AND conversation_id=? AND state='staged'")
                    .bind(&attachment.id).bind(view.conversation_id.as_deref()).fetch_optional(self.pool()?)
                    .await.app_error("ai.chat_read_failed", "无法读取暂存附件")?.ok_or_else(invalid)?;
                *attachment = stored_attachment_from_row(&row)?.public;
            }
        }
        let rows = view
            .as_mut()
            .map(|value| std::mem::take(&mut value.queue))
            .unwrap_or_default();
        queue::validate(&rows)?;
        let prepared = HeldView::prepare(owner.clone(), revision, view.as_ref())?;
        let mut ledger = self.inner.queue.state.lock();
        let mut slot = self.inner.view.lock();
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(stale());
        }
        // Duplicate acknowledgement before reclaim is harmless. A late retry
        // after reclaim must never install an already consumed intent again.
        if slot
            .as_ref()
            .is_some_and(|old| old.owner == owner && old.revision == revision)
        {
            if ledger.handed_off() && authorized() {
                return Ok(());
            }
            return Err(stale());
        }
        if ledger.handed_off() {
            return Err(stale());
        }
        prepared.install(&mut slot, authorized)?;
        self.inner.recent.lock().acknowledge(&acknowledged);
        let run = !rows.is_empty();
        ledger.handoff(&owner, revision, rows, self.inner.mcp_plugins.as_ref());
        if run {
            self.start_queue(services, (owner, revision));
        }
        Ok(())
    }

    pub async fn read_view(
        &self,
        authorized: impl FnOnce() -> bool,
    ) -> AppResult<Option<AiChatView>> {
        let _gate = self.inner.queue.gate.lock().await;
        let bytes = {
            let slot = self.inner.view.lock();
            if !authorized() {
                return Err(stale());
            }
            slot.as_ref().and_then(|held| held.bytes.clone())
        };
        let mut view: Option<AiChatView> = bytes
            .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| invalid()))
            .transpose()?;
        let rows = self.reclaim_queue();
        self.inner.queue.wake.notify_waiters();
        if let Some(value) = &mut view {
            value.queue = rows;
            value.recent = self
                .inner
                .recent
                .lock()
                .rows
                .iter()
                .map(|(_, item)| item.clone())
                .collect();
        }
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn staged_attachment_and_handoff_follow_the_conversation_until_exit() {
        use super::super::agent_tests::{conversation, fixture};
        use base64::Engine;

        let (_dir, chat, ai, first, _) = fixture("http://127.0.0.1:1/v1").await;
        let thread = conversation(&chat, false, &first.id).await;
        let wrong = conversation(&chat, false, &first.id).await;
        let attachment = chat
            .upload_attachment(UploadAiChatAttachmentRequest {
                conversation_id: thread.id.clone(),
                file_name: "preview.png".into(),
                media_type: "image/png".into(),
                data_base64: base64::engine::general_purpose::STANDARD
                    .encode(b"\x89PNG\r\n\x1a\npreview"),
            })
            .await
            .unwrap();
        assert!(chat.read_attachment_preview(&attachment.id).await.is_err());
        let owner = uuid::Uuid::new_v4().to_string();
        let services = queue::QueueServices {
            ai,
            search: None,
            translation: None,
        };
        let value = |id: &str| {
            serde_json::from_value::<AiChatView>(serde_json::json!({
            "version":1,"conversationId":id,"input":"unsent draft","attachments":[attachment],"command":null,
            "translationMode":false,"translationTargetLanguage":"","imageOptions":{},"extraBody":{},
            "teamDrafts":{},"companionView":"closed","activeTabId":"browser-98f6ecd5-b21e-4b1a-af50-40cca1d8edca",
            "tabs":[{"id":"browser-98f6ecd5-b21e-4b1a-af50-40cca1d8edca","session":null}]
        })).unwrap()
        };
        assert!(
            chat.save_view(
                services.clone(),
                owner.clone(),
                1,
                Some(value(&wrong.id)),
                || true
            )
            .await
            .is_err()
        );
        assert!(
            chat.save_view(
                services.clone(),
                owner.clone(),
                1,
                Some(value(&thread.id)),
                || false
            )
            .await
            .is_err()
        );
        assert!(chat.inner.view.lock().is_none());
        chat.save_view(
            services.clone(),
            owner.clone(),
            1,
            Some(value(&thread.id)),
            || true,
        )
        .await
        .unwrap();
        assert!(chat.read_view(|| false).await.is_err());
        let restored = chat.read_view(|| true).await.unwrap().unwrap();
        assert_eq!(restored.input, "unsent draft");
        assert_eq!(restored.attachments[0].id, attachment.id);
        assert_eq!(
            chat.read_attachment_preview(&attachment.id)
                .await
                .unwrap()
                .attachment_id,
            attachment.id
        );
        assert!(
            chat.save_view(services, owner, 1, None, || true)
                .await
                .is_err()
        );
        chat.shutdown();
        chat.wait_for_shutdown().await;
        assert!(chat.inner.view.lock().is_none());
        assert!(chat.inner.recent.lock().rows.is_empty());
        let staged =
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_chat_attachments WHERE id=?")
                .bind(&attachment.id)
                .fetch_one(chat.pool().unwrap())
                .await
                .unwrap();
        assert_eq!(staged, 0);
    }

    #[test]
    fn a_stale_window_cannot_overwrite_or_clear_newer_drafts() {
        let owner = uuid::Uuid::new_v4().to_string();
        let mut view: AiChatView = serde_json::from_value(serde_json::json!({
            "version":1,"conversationId":null,"input":"原输入","attachments":[],"command":"planMode",
            "translationMode":false,"translationTargetLanguage":"","imageOptions":{},"extraBody":{},
            "teamDrafts":{},"companionView":"closed","activeTabId":"browser-98f6ecd5-b21e-4b1a-af50-40cca1d8edca",
            "tabs":[{"id":"browser-98f6ecd5-b21e-4b1a-af50-40cca1d8edca","session":null}]
        })).unwrap();
        let mut slot = None;
        let prepare = |value| HeldView::prepare(owner.clone(), value, Some(&view)).unwrap();
        prepare(2).install(&mut slot, || true).unwrap();
        prepare(2).install(&mut slot, || true).unwrap();
        assert!(prepare(1).install(&mut slot, || true).is_err());
        assert!(
            HeldView::prepare(owner.clone(), 3, None)
                .unwrap()
                .install(&mut slot, || false)
                .is_err()
        );
        assert!(slot.as_ref().unwrap().bytes.is_some());
        view.input = "x".repeat(VIEW_BYTES);
        assert!(HeldView::prepare(owner.clone(), 4, Some(&view)).is_err());
        assert_eq!(slot.as_ref().unwrap().revision, 2);
        HeldView::prepare(owner.clone(), 5, None)
            .unwrap()
            .install(&mut slot, || true)
            .unwrap();
        assert!(slot.unwrap().bytes.is_none());
    }
}
