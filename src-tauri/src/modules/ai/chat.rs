use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use sqlx::{Row, SqlitePool};
use tauri::ipc::Channel;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::modules::ai::domain::{
    ExtraBodySelection, SemanticAiOptions, render_extra_body_with_selections,
};
use crate::modules::ai::service::{
    AiChatRequestMessage, AiChatRequestPart, AiService, AiStreamResult, AiStreamUsage,
};
use crate::tasks::{TaskRegistry, TaskState};

const MAX_GROUPS: i64 = 64;
const MAX_CONVERSATIONS: i64 = 2_000;
const MAX_MESSAGES_PER_CONVERSATION: i64 = 2_000;
const MAX_TITLE_CHARS: usize = 80;
const MAX_AUTO_TITLE_CHARS: usize = 20;
const MAX_SEARCH_QUERY_CHARS: usize = 200;
const MAX_SEARCH_RESULTS: u16 = 200;
const MAX_USER_MESSAGE_BYTES: usize = 64 * 1024;
const MAX_ASSISTANT_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ATTACHMENTS_PER_MESSAGE: i64 = 8;
const MAX_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
const MAX_MESSAGE_ATTACHMENT_BYTES: i64 = 40 * 1024 * 1024;
const MAX_STAGED_ATTACHMENT_BYTES: i64 = 256 * 1024 * 1024;
const MAX_PERSISTENT_ATTACHMENT_BYTES: i64 = 2 * 1024 * 1024 * 1024;
const STAGED_ATTACHMENT_TTL: Duration = Duration::from_secs(30 * 60);
const CHECKPOINT_INTERVAL: Duration = Duration::from_millis(500);
const CHECKPOINT_BYTES: usize = 16 * 1024;
const EVENT_FLUSH_INTERVAL: Duration = Duration::from_millis(50);
const EVENT_FLUSH_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatGroup {
    pub id: String,
    pub name: String,
    pub sort_order: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatConversation {
    pub id: String,
    pub group_id: Option<String>,
    pub title: String,
    pub model_config_id: Option<String>,
    pub is_pinned: bool,
    pub message_count: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiChatRole {
    User,
    Assistant,
}

impl AiChatRole {
    fn key(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            _ => Err(AppErrorDto::new("ai.chat_invalid_data", "聊天记录无效")),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiChatMessageStatus {
    Streaming,
    Completed,
    Cancelled,
    Failed,
}

impl AiChatMessageStatus {
    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "streaming" => Ok(Self::Streaming),
            "completed" => Ok(Self::Completed),
            "cancelled" => Ok(Self::Cancelled),
            "failed" => Ok(Self::Failed),
            _ => Err(AppErrorDto::new("ai.chat_invalid_data", "消息状态无效")),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AiChatAttachmentKind {
    Image,
    Text,
}

impl AiChatAttachmentKind {
    fn key(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Text => "text",
        }
    }

    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "image" => Ok(Self::Image),
            "text" => Ok(Self::Text),
            _ => Err(AppErrorDto::new("ai.chat_invalid_data", "附件类型无效")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatAttachment {
    pub id: String,
    pub message_id: Option<String>,
    pub file_name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub kind: AiChatAttachmentKind,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatAttachmentPreview {
    pub attachment_id: String,
    pub file_name: String,
    pub media_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub context_limit: Option<u32>,
    pub trimmed_turns: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatMessage {
    pub id: String,
    pub conversation_id: String,
    pub sequence: u32,
    pub role: AiChatRole,
    pub status: AiChatMessageStatus,
    pub content: String,
    pub attachments: Vec<AiChatAttachment>,
    pub usage: AiChatUsage,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AiChatTaskStatus {
    Running,
    Cancelling,
    Completed,
    Cancelled,
    Failed,
}

impl AiChatTaskStatus {
    fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatTask {
    pub task_id: String,
    pub conversation_id: String,
    pub user_message_id: String,
    pub assistant_message_id: String,
    pub status: AiChatTaskStatus,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AiChatStreamPayload {
    Started {
        task: AiChatTask,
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
        message: AiChatMessage,
    },
    Cancelled {
        message: AiChatMessage,
    },
    Failed {
        code: String,
        message: String,
        retryable: bool,
    },
    TitleUpdated {
        title: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatStreamEvent {
    pub task_id: String,
    pub conversation_id: String,
    pub payload: AiChatStreamPayload,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiChatGroupRequest {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RenameAiChatGroupRequest {
    pub group_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatGroupIdRequest {
    pub group_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiChatConversationRequest {
    pub title: Option<String>,
    pub group_id: Option<String>,
    pub model_config_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiChatConversationIdRequest {
    pub conversation_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchAiChatConversationsRequest {
    pub query: String,
    pub limit: u16,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RenameAiChatConversationRequest {
    pub conversation_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MoveAiChatConversationRequest {
    pub conversation_id: String,
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SetAiChatConversationPinnedRequest {
    pub conversation_id: String,
    pub is_pinned: bool,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SetAiChatConversationModelRequest {
    pub conversation_id: String,
    pub model_config_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListAiChatMessagesRequest {
    pub conversation_id: String,
    pub before_sequence: Option<u32>,
    pub limit: u16,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppendAiChatMessageRequest {
    pub conversation_id: String,
    pub role: AiChatRole,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadAiChatAttachmentRequest {
    pub conversation_id: String,
    pub file_name: String,
    pub media_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoveAiChatAttachmentRequest {
    pub attachment_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadAiChatAttachmentRequest {
    pub attachment_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StartAiChatGenerationRequest {
    pub conversation_id: String,
    pub content: String,
    pub attachment_ids: Vec<String>,
    pub regenerate_assistant_message_id: Option<String>,
    #[serde(default)]
    pub extra_body_selections: Vec<ExtraBodySelection>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeAiChatTaskRequest {
    pub conversation_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CancelAiChatTaskRequest {
    pub task_id: String,
}

#[derive(Clone)]
pub struct AiChatService {
    inner: Arc<AiChatInner>,
}

struct AiChatInner {
    pool: Option<SqlitePool>,
    attachment_root: PathBuf,
    tasks: TaskRegistry,
    active: Mutex<HashMap<String, ActiveChatTask>>,
    starting: Mutex<HashSet<String>>,
    finished: Mutex<HashMap<String, AiChatTask>>,
    attachment_lock: tokio::sync::Mutex<()>,
    blocking_slots: Arc<Semaphore>,
}

#[derive(Clone)]
struct ActiveChatTask {
    task: AiChatTask,
    cancellation: CancellationToken,
    status: watch::Sender<AiChatTaskStatus>,
    channel: Arc<Mutex<Option<Channel<AiChatStreamEvent>>>>,
    text: Arc<Mutex<String>>,
    delivered_bytes: Arc<AtomicUsize>,
    event_lock: Arc<Mutex<()>>,
    extra_body_selections: Arc<Vec<ExtraBodySelection>>,
}

struct StartReservation {
    inner: Arc<AiChatInner>,
    conversation_id: String,
    committed: bool,
}

impl StartReservation {
    fn commit(mut self) {
        self.inner.starting.lock().remove(&self.conversation_id);
        self.committed = true;
    }
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        if !self.committed {
            self.inner.starting.lock().remove(&self.conversation_id);
        }
    }
}

impl AiChatService {
    pub fn new(
        persistence: &Persistence,
        app_data: &Path,
        tasks: TaskRegistry,
        blocking_slots: Arc<Semaphore>,
    ) -> Self {
        Self {
            inner: Arc::new(AiChatInner {
                pool: persistence.pool_handle(),
                attachment_root: app_data.join("ai-chat-attachments"),
                tasks,
                active: Mutex::new(HashMap::new()),
                starting: Mutex::new(HashSet::new()),
                finished: Mutex::new(HashMap::new()),
                attachment_lock: tokio::sync::Mutex::new(()),
                blocking_slots,
            }),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.inner
            .pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地存储不可用"))
    }

    pub fn shutdown(&self) {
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

    pub async fn recover_interrupted(&self) -> AppResult<()> {
        sqlx::query(
            "UPDATE ai_chat_messages SET status='failed',updated_at=? WHERE status='streaming'",
        )
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error("ai.chat_recovery_failed", "无法恢复中断的聊天任务")?;
        self.cleanup_expired_staged().await?;
        self.cleanup_orphan_files().await
    }

    pub async fn groups(&self) -> AppResult<Vec<AiChatGroup>> {
        let rows = sqlx::query(
            "SELECT id,name,sort_order,created_at,updated_at FROM ai_chat_groups ORDER BY sort_order,created_at",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法读取会话分组")?;
        rows.iter().map(group_from_row).collect()
    }

    pub async fn create_group(&self, request: CreateAiChatGroupRequest) -> AppResult<AiChatGroup> {
        let name = valid_name(&request.name)?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_groups")
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.chat_read_failed", "无法创建会话分组")?;
        if count >= MAX_GROUPS {
            return Err(AppErrorDto::new(
                "ai.chat_group_limit",
                "会话分组已达到上限",
            ));
        }
        let order: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(sort_order)+1,0) FROM ai_chat_groups")
                .fetch_one(self.pool()?)
                .await
                .app_error("ai.chat_read_failed", "无法创建会话分组")?;
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO ai_chat_groups(id,name,sort_order,created_at,updated_at) VALUES(?,?,?,?,?)",
        )
        .bind(&id)
        .bind(name)
        .bind(order)
        .bind(&now)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .app_error("ai.chat_write_failed", "无法创建会话分组")?;
        self.group(&id).await
    }

    async fn group(&self, id: &str) -> AppResult<AiChatGroup> {
        let row = sqlx::query(
            "SELECT id,name,sort_order,created_at,updated_at FROM ai_chat_groups WHERE id=?",
        )
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法读取会话分组")?
        .ok_or_else(|| AppErrorDto::new("ai.chat_group_not_found", "会话分组不存在"))?;
        group_from_row(&row)
    }

    pub async fn rename_group(&self, request: RenameAiChatGroupRequest) -> AppResult<AiChatGroup> {
        let result = sqlx::query("UPDATE ai_chat_groups SET name=?,updated_at=? WHERE id=?")
            .bind(valid_name(&request.name)?)
            .bind(Utc::now().to_rfc3339())
            .bind(&request.group_id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法重命名会话分组")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new(
                "ai.chat_group_not_found",
                "会话分组不存在",
            ));
        }
        self.group(&request.group_id).await
    }

    pub async fn delete_group(&self, id: &str) -> AppResult<EmptyResponse> {
        let result = sqlx::query("DELETE FROM ai_chat_groups WHERE id=?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法删除会话分组")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new(
                "ai.chat_group_not_found",
                "会话分组不存在",
            ));
        }
        Ok(EmptyResponse { ok: true })
    }

    pub async fn conversations(&self) -> AppResult<Vec<AiChatConversation>> {
        let rows = sqlx::query(
            "SELECT c.id,c.group_id,c.title,c.model_config_id,c.is_pinned,c.created_at,c.updated_at,COUNT(m.id) message_count FROM ai_chat_conversations c LEFT JOIN ai_chat_messages m ON m.conversation_id=c.id GROUP BY c.id ORDER BY c.is_pinned DESC,c.updated_at DESC",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法读取会话")?;
        rows.iter().map(conversation_from_row).collect()
    }

    pub async fn search_conversations(
        &self,
        request: SearchAiChatConversationsRequest,
    ) -> AppResult<Vec<AiChatConversation>> {
        let query = valid_search_query(&request.query)?;
        let limit = request.limit.clamp(1, MAX_SEARCH_RESULTS);
        let ids: Vec<String> = if query.chars().count() >= 3 {
            let phrase = format!("\"{}\"", query.replace('"', "\"\""));
            sqlx::query_scalar(
                "SELECT conversation_id FROM ai_chat_search_documents \
                 WHERE ai_chat_search_documents MATCH ? \
                 GROUP BY conversation_id \
                 ORDER BY rank, \
                   (SELECT updated_at FROM ai_chat_conversations \
                    WHERE id = ai_chat_search_documents.conversation_id) DESC, \
                   conversation_id \
                 LIMIT ?",
            )
            .bind(phrase)
            .bind(i64::from(limit))
            .fetch_all(self.pool()?)
            .await
            .app_error("ai.chat_search_failed", "无法搜索会话")?
        } else {
            let pattern = format!("%{}%", escape_like_pattern(&query));
            sqlx::query_scalar(
                "SELECT conversation_id FROM ai_chat_search_documents \
                 WHERE title LIKE ? ESCAPE '\\' OR content LIKE ? ESCAPE '\\' \
                 GROUP BY conversation_id \
                 ORDER BY CASE WHEN title LIKE ? ESCAPE '\\' THEN 0 ELSE 1 END, \
                   (SELECT updated_at FROM ai_chat_conversations \
                    WHERE id = ai_chat_search_documents.conversation_id) DESC, \
                   conversation_id \
                 LIMIT ?",
            )
            .bind(&pattern)
            .bind(&pattern)
            .bind(&pattern)
            .bind(i64::from(limit))
            .fetch_all(self.pool()?)
            .await
            .app_error("ai.chat_search_failed", "无法搜索会话")?
        };
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut conversations: HashMap<_, _> = self
            .conversations()
            .await?
            .into_iter()
            .map(|conversation| (conversation.id.clone(), conversation))
            .collect();
        Ok(ids
            .into_iter()
            .filter_map(|id| conversations.remove(&id))
            .collect())
    }

    pub async fn create_conversation(
        &self,
        request: CreateAiChatConversationRequest,
    ) -> AppResult<AiChatConversation> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_conversations")
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.chat_read_failed", "无法创建会话")?;
        if count >= MAX_CONVERSATIONS {
            return Err(AppErrorDto::new(
                "ai.chat_conversation_limit",
                "会话数量已达到上限",
            ));
        }
        if let Some(group_id) = request.group_id.as_deref() {
            self.group(group_id).await?;
        }
        let title = request
            .title
            .as_deref()
            .map(valid_name)
            .transpose()?
            .unwrap_or_else(|| "新会话".to_string());
        let source = if title == "新会话" {
            "automatic"
        } else {
            "manual"
        };
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO ai_chat_conversations(id,group_id,title,title_source,model_config_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?)")
            .bind(&id).bind(request.group_id).bind(title).bind(source).bind(request.model_config_id).bind(&now).bind(&now)
            .execute(self.pool()?).await.app_error("ai.chat_write_failed", "无法创建会话")?;
        self.conversation(&id).await
    }

    pub async fn conversation(&self, id: &str) -> AppResult<AiChatConversation> {
        let row = sqlx::query("SELECT c.id,c.group_id,c.title,c.model_config_id,c.is_pinned,c.created_at,c.updated_at,COUNT(m.id) message_count FROM ai_chat_conversations c LEFT JOIN ai_chat_messages m ON m.conversation_id=c.id WHERE c.id=? GROUP BY c.id")
            .bind(id).fetch_optional(self.pool()?).await.app_error("ai.chat_read_failed", "无法读取会话")?
            .ok_or_else(|| AppErrorDto::new("ai.chat_not_found", "会话不存在"))?;
        conversation_from_row(&row)
    }

    pub async fn update_conversation(
        &self,
        id: &str,
        title: Option<String>,
        group: Option<Option<String>>,
        pinned: Option<bool>,
        model: Option<Option<String>>,
    ) -> AppResult<AiChatConversation> {
        if let Some(Some(group_id)) = &group {
            self.group(group_id).await?;
        }
        let old = self.conversation(id).await?;
        let (title, title_source) = if let Some(title) = title {
            (valid_name(&title)?, "manual")
        } else {
            (old.title, "unchanged")
        };
        let group = group.unwrap_or(old.group_id);
        let pinned = pinned.unwrap_or(old.is_pinned);
        let model = model.unwrap_or(old.model_config_id);
        if title_source == "manual" {
            sqlx::query("UPDATE ai_chat_conversations SET title=?,title_source='manual',group_id=?,is_pinned=?,model_config_id=?,updated_at=? WHERE id=?")
                .bind(title).bind(group).bind(pinned).bind(model).bind(Utc::now().to_rfc3339()).bind(id)
                .execute(self.pool()?).await.app_error("ai.chat_write_failed", "无法更新会话")?;
        } else {
            sqlx::query("UPDATE ai_chat_conversations SET group_id=?,is_pinned=?,model_config_id=?,updated_at=? WHERE id=?")
                .bind(group).bind(pinned).bind(model).bind(Utc::now().to_rfc3339()).bind(id)
                .execute(self.pool()?).await.app_error("ai.chat_write_failed", "无法更新会话")?;
        }
        self.conversation(id).await
    }

    pub async fn delete_conversation(&self, id: &str) -> AppResult<EmptyResponse> {
        self.cancel_conversation(id).await?;
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT storage_key FROM ai_chat_attachments WHERE conversation_id=?",
        )
        .bind(id)
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法删除会话附件")?;
        let result = sqlx::query("DELETE FROM ai_chat_conversations WHERE id=?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法删除会话")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new("ai.chat_not_found", "会话不存在"));
        }
        for key in keys {
            if let Ok(path) = self.attachment_path(&key) {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
        Ok(EmptyResponse { ok: true })
    }

    pub async fn messages(
        &self,
        request: ListAiChatMessagesRequest,
    ) -> AppResult<Vec<AiChatMessage>> {
        self.conversation(&request.conversation_id).await?;
        let rows = sqlx::query("SELECT id,conversation_id,sequence,role,status,content,input_tokens,output_tokens,context_limit,trimmed_turns,created_at,updated_at FROM ai_chat_messages WHERE conversation_id=? AND sequence<? ORDER BY sequence DESC LIMIT ?")
            .bind(&request.conversation_id).bind(i64::from(request.before_sequence.unwrap_or(u32::MAX)))
            .bind(i64::from(request.limit.clamp(1, 100))).fetch_all(self.pool()?).await
            .app_error("ai.chat_read_failed", "无法读取消息")?;
        let mut messages = Vec::with_capacity(rows.len());
        for row in rows.iter().rev() {
            messages.push(self.message_from_row(row).await?);
        }
        Ok(messages)
    }

    pub async fn append_message(
        &self,
        request: AppendAiChatMessageRequest,
    ) -> AppResult<AiChatMessage> {
        let limit = if matches!(request.role, AiChatRole::Assistant) {
            MAX_ASSISTANT_MESSAGE_BYTES
        } else {
            MAX_USER_MESSAGE_BYTES
        };
        validate_message(&request.content, limit)?;
        self.insert_message(
            &request.conversation_id,
            request.role,
            &request.content,
            "completed",
        )
        .await
    }

    pub async fn upload_attachment(
        &self,
        request: UploadAiChatAttachmentRequest,
    ) -> AppResult<AiChatAttachment> {
        let _attachment_guard = self.inner.attachment_lock.lock().await;
        self.conversation(&request.conversation_id).await?;
        self.cleanup_expired_staged().await?;
        let file_name = valid_file_name(&request.file_name)?;
        let encoded_limit = MAX_ATTACHMENT_BYTES.saturating_mul(4) / 3 + 8;
        if request.data_base64.len() > encoded_limit {
            return Err(AppErrorDto::new(
                "ai.attachment_too_large",
                "单个附件不能超过 5MB",
            ));
        }
        let encoded = request.data_base64;
        let media_type = normalized_attachment_media_type(&file_name, &request.media_type);
        let validation_media_type = media_type.clone();
        let permit = self
            .inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
        let (bytes, kind, media_type) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| AppErrorDto::new("ai.attachment_invalid_base64", "附件数据无效"))?;
            let (kind, media_type) = validate_attachment(&validation_media_type, &bytes)?;
            Ok::<_, AppErrorDto>((bytes, kind, media_type))
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "attachment validation worker failed");
            AppErrorDto::new("ai.attachment_validation_failed", "无法校验附件")
        })??;
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(AppErrorDto::new(
                "ai.attachment_too_large",
                "单个附件不能超过 5MB",
            ));
        }
        let staged_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ai_chat_attachments WHERE conversation_id=? AND state='staged'",
        )
        .bind(&request.conversation_id)
        .fetch_one(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法暂存附件")?;
        let staged_total: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(byte_size),0) FROM ai_chat_attachments WHERE state='staged'",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法暂存附件")?;
        let persistent_total: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(byte_size),0) FROM ai_chat_attachments WHERE state='attached'",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法暂存附件")?;
        if staged_count >= MAX_ATTACHMENTS_PER_MESSAGE {
            return Err(AppErrorDto::new(
                "ai.attachment_count_limit",
                "一条消息最多上传 8 个附件",
            ));
        }
        let byte_size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        if staged_total.saturating_add(byte_size) > MAX_STAGED_ATTACHMENT_BYTES {
            return Err(AppErrorDto::new(
                "ai.staged_storage_limit",
                "暂存附件已达到 256MB 上限",
            ));
        }
        if persistent_total
            .saturating_add(staged_total)
            .saturating_add(byte_size)
            > MAX_PERSISTENT_ATTACHMENT_BYTES
        {
            return Err(AppErrorDto::new(
                "ai.attachment_storage_limit",
                "聊天附件已达到 2GB 上限，请先删除旧会话",
            ));
        }
        tokio::fs::create_dir_all(&self.inner.attachment_root)
            .await
            .app_error("ai.attachment_write_failed", "无法创建附件目录")?;
        let id = uuid::Uuid::new_v4().to_string();
        let storage_key = uuid::Uuid::new_v4().to_string();
        let path = self.attachment_path(&storage_key)?;
        tokio::fs::write(&path, &bytes)
            .await
            .app_error("ai.attachment_write_failed", "无法保存附件")?;
        let now = Utc::now().to_rfc3339();
        let insert = sqlx::query("INSERT INTO ai_chat_attachments(id,conversation_id,storage_key,file_name,media_type,byte_size,kind,state,created_at) VALUES(?,?,?,?,?,?,?,'staged',?)")
            .bind(&id).bind(&request.conversation_id).bind(&storage_key).bind(file_name)
            .bind(media_type).bind(byte_size).bind(kind.key()).bind(&now)
            .execute(self.pool()?).await;
        if let Err(error) = insert {
            let _ = tokio::fs::remove_file(path).await;
            return Err(error).app_error("ai.attachment_write_failed", "无法保存附件元数据");
        }
        self.attachment(&id).await
    }

    pub async fn remove_attachment(&self, id: &str) -> AppResult<EmptyResponse> {
        let _attachment_guard = self.inner.attachment_lock.lock().await;
        let key: Option<String> = sqlx::query_scalar(
            "SELECT storage_key FROM ai_chat_attachments WHERE id=? AND state='staged'",
        )
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法移除附件")?;
        let Some(key) = key else {
            return Err(AppErrorDto::new(
                "ai.attachment_not_found",
                "暂存附件不存在",
            ));
        };
        sqlx::query("DELETE FROM ai_chat_attachments WHERE id=? AND state='staged'")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法移除附件")?;
        let _ = tokio::fs::remove_file(self.attachment_path(&key)?).await;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn read_attachment_preview(&self, id: &str) -> AppResult<AiChatAttachmentPreview> {
        let row = sqlx::query("SELECT id,message_id,storage_key,file_name,media_type,byte_size,kind,created_at FROM ai_chat_attachments WHERE id=? AND state='attached'")
            .bind(id)
            .fetch_optional(self.pool()?)
            .await
            .app_error("ai.attachment_read_failed", "无法读取图片附件")?
            .ok_or_else(|| AppErrorDto::new("ai.attachment_not_found", "图片附件不存在"))?;
        let attachment = stored_attachment_from_row(&row)?;
        if attachment.public.kind != AiChatAttachmentKind::Image {
            return Err(AppErrorDto::new(
                "ai.attachment_preview_unsupported",
                "仅图片附件支持预览",
            ));
        }
        if attachment.public.byte_size > MAX_ATTACHMENT_BYTES as u64 {
            return Err(AppErrorDto::new(
                "ai.attachment_too_large",
                "图片附件超过 5MB，无法预览",
            ));
        }

        let bytes = tokio::fs::read(self.attachment_path(&attachment.storage_key)?)
            .await
            .app_error("ai.attachment_read_failed", "无法读取图片附件")?;
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(AppErrorDto::new(
                "ai.attachment_too_large",
                "图片附件超过 5MB，无法预览",
            ));
        }

        let expected_media_type = attachment.public.media_type.clone();
        let permit = self
            .inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
        let (media_type, data_base64) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let (kind, media_type) = validate_attachment(&expected_media_type, &bytes)?;
            if kind != AiChatAttachmentKind::Image {
                return Err(AppErrorDto::new(
                    "ai.attachment_preview_invalid",
                    "图片附件内容无效",
                ));
            }
            Ok::<_, AppErrorDto>((
                media_type,
                base64::engine::general_purpose::STANDARD.encode(bytes),
            ))
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "attachment preview worker failed");
            AppErrorDto::new("ai.attachment_read_failed", "无法读取图片附件")
        })??;

        Ok(AiChatAttachmentPreview {
            attachment_id: attachment.public.id,
            file_name: attachment.public.file_name,
            media_type,
            data_base64,
        })
    }

    pub async fn start_generation(
        &self,
        ai: Arc<AiService>,
        request: StartAiChatGenerationRequest,
        channel: Channel<AiChatStreamEvent>,
    ) -> AppResult<AiChatTask> {
        if request.regenerate_assistant_message_id.is_some() {
            if !request.content.trim().is_empty() || !request.attachment_ids.is_empty() {
                return Err(AppErrorDto::new(
                    "ai.chat_invalid_regeneration",
                    "重新生成不能同时提交新消息或附件",
                ));
            }
        } else {
            validate_message_or_attachments(&request.content, &request.attachment_ids)?;
        }
        let reservation = self.reserve_start(&request.conversation_id)?;
        let conversation = self.conversation(&request.conversation_id).await?;
        let model = match ai
            .resolve_chat_model(conversation.model_config_id.as_deref())
            .await
        {
            Ok(model) => model,
            Err(error) if error.code == "ai.model_not_found" => {
                let fallback = ai.resolve_chat_model(None).await?;
                self.update_conversation(
                    &conversation.id,
                    None,
                    None,
                    None,
                    Some(Some(fallback.id.clone())),
                )
                .await?;
                fallback
            }
            Err(error) => return Err(error),
        };
        let attachments = if request.regenerate_assistant_message_id.is_some() {
            Vec::new()
        } else {
            self.validate_staged_selection(&request).await?
        };
        render_extra_body_with_selections(
            &model.config,
            &SemanticAiOptions::default(),
            &request.extra_body_selections,
        )?;
        if attachments
            .iter()
            .any(|item| item.public.kind == AiChatAttachmentKind::Image)
            && !model.config.capabilities.supports_vision
        {
            return Err(AppErrorDto::new(
                "ai.model_no_vision",
                "当前模型不支持图片附件",
            ));
        }
        let (user, assistant) =
            if let Some(assistant_id) = request.regenerate_assistant_message_id.as_deref() {
                self.prepare_regeneration_message(&request.conversation_id, assistant_id)
                    .await?
            } else {
                self.create_generation_messages(&request, &attachments)
                    .await?
            };
        let registration = self
            .inner
            .tasks
            .register(request.conversation_id.clone(), "ai-chat");
        self.inner
            .tasks
            .set_state(&registration.id, TaskState::Running);
        let task = AiChatTask {
            task_id: registration.id.clone(),
            conversation_id: request.conversation_id.clone(),
            user_message_id: user.id,
            assistant_message_id: assistant.id,
            status: AiChatTaskStatus::Running,
        };
        let (status, _) = watch::channel(AiChatTaskStatus::Running);
        let active = ActiveChatTask {
            task: task.clone(),
            cancellation: registration.cancellation,
            status,
            channel: Arc::new(Mutex::new(Some(channel))),
            text: Arc::new(Mutex::new(String::new())),
            delivered_bytes: Arc::new(AtomicUsize::new(0)),
            event_lock: Arc::new(Mutex::new(())),
            extra_body_selections: Arc::new(request.extra_body_selections.clone()),
        };
        self.inner
            .active
            .lock()
            .insert(request.conversation_id.clone(), active.clone());
        reservation.commit();
        send_active(&active, AiChatStreamPayload::Started { task: task.clone() });
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            service.run_generation(ai, active, model.id).await;
        });
        Ok(task)
    }

    pub async fn subscribe(
        &self,
        request: SubscribeAiChatTaskRequest,
        channel: Channel<AiChatStreamEvent>,
    ) -> AppResult<AiChatTask> {
        let active = self
            .inner
            .active
            .lock()
            .get(&request.conversation_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("ai.chat_task_not_found", "该会话没有运行中的任务"))?;
        let mut task = active.task.clone();
        task.status = *active.status.borrow();
        let _event_guard = active.event_lock.lock();
        *active.channel.lock() = Some(channel);
        send_active_unlocked(&active, AiChatStreamPayload::Started { task: task.clone() });
        let snapshot = active.text.lock().clone();
        active
            .delivered_bytes
            .store(snapshot.len(), Ordering::Release);
        if !snapshot.is_empty() {
            send_active_unlocked(
                &active,
                AiChatStreamPayload::TextDelta {
                    delta: snapshot,
                    snapshot: true,
                },
            );
        }
        Ok(task)
    }

    pub async fn cancel_task(&self, task_id: &str) -> AppResult<AiChatTask> {
        let active = self
            .inner
            .active
            .lock()
            .values()
            .find(|active| active.task.task_id == task_id)
            .cloned();
        let Some(active) = active else {
            return self
                .inner
                .finished
                .lock()
                .get(task_id)
                .cloned()
                .ok_or_else(|| {
                    AppErrorDto::new("ai.chat_task_not_found", "生成任务不存在或已结束")
                });
        };
        let _ = active.status.send(AiChatTaskStatus::Cancelling);
        self.inner.tasks.cancel(task_id);
        active.cancellation.cancel();
        let mut receiver = active.status.subscribe();
        let terminal = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let status = *receiver.borrow_and_update();
                if status.is_terminal() {
                    break status;
                }
                if receiver.changed().await.is_err() {
                    break AiChatTaskStatus::Cancelled;
                }
            }
        })
        .await
        .map_err(|_| AppErrorDto::new("ai.chat_cancel_timeout", "生成任务未在规定时间内停止"))?;
        let mut task = active.task;
        task.status = terminal;
        Ok(task)
    }

    async fn cancel_conversation(&self, conversation_id: &str) -> AppResult<()> {
        let task_id = self
            .inner
            .active
            .lock()
            .get(conversation_id)
            .map(|active| active.task.task_id.clone());
        if let Some(task_id) = task_id {
            let _ = self.cancel_task(&task_id).await?;
        }
        Ok(())
    }

    async fn run_generation(&self, ai: Arc<AiService>, active: ActiveChatTask, model_id: String) {
        let outcome = self.execute_generation(&ai, &active, &model_id).await;
        match outcome {
            Ok(result) => {
                let usage = AiChatUsage {
                    input_tokens: result.usage.input_tokens,
                    output_tokens: result.usage.output_tokens,
                    context_limit: result.model.config.context_window,
                    trimmed_turns: self
                        .trimmed_turns(&active.task.assistant_message_id)
                        .await
                        .unwrap_or(0),
                };
                let _ = self
                    .complete_assistant(
                        &active.task.assistant_message_id,
                        &result.text,
                        &usage,
                        &result,
                    )
                    .await;
                if let Ok(message) = self.message(&active.task.assistant_message_id).await {
                    send_active(&active, AiChatStreamPayload::Usage { usage });
                    send_active(&active, AiChatStreamPayload::Completed { message });
                }
                let _ = active.status.send(AiChatTaskStatus::Completed);
                self.inner
                    .tasks
                    .set_state(&active.task.task_id, TaskState::Completed);
                let service = self.clone();
                let title_ai = ai.clone();
                let title_active = active.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = service
                        .maybe_generate_title(&title_ai, &title_active, &model_id)
                        .await;
                });
            }
            Err(error) if error.code == "ai.cancelled" => {
                let text = active.text.lock().clone();
                let _ = self
                    .finish_assistant(&active.task.assistant_message_id, &text, "cancelled")
                    .await;
                if let Ok(message) = self.message(&active.task.assistant_message_id).await {
                    send_active(&active, AiChatStreamPayload::Cancelled { message });
                }
                let _ = active.status.send(AiChatTaskStatus::Cancelled);
                self.inner
                    .tasks
                    .set_state(&active.task.task_id, TaskState::Cancelled);
            }
            Err(error) => {
                let text = active.text.lock().clone();
                let _ = self
                    .finish_assistant(&active.task.assistant_message_id, &text, "failed")
                    .await;
                send_active(
                    &active,
                    AiChatStreamPayload::Failed {
                        code: error.code,
                        message: error.message,
                        retryable: error.retryable,
                    },
                );
                let _ = active.status.send(AiChatTaskStatus::Failed);
                self.inner
                    .tasks
                    .set_state(&active.task.task_id, TaskState::Failed);
            }
        }
        let terminal = *active.status.borrow();
        let mut completed = active.task.clone();
        completed.status = terminal;
        let mut finished = self.inner.finished.lock();
        if finished.len() >= 64
            && let Some(oldest) = finished.keys().next().cloned()
        {
            finished.remove(&oldest);
        }
        finished.insert(completed.task_id.clone(), completed);
        drop(finished);
        self.inner
            .active
            .lock()
            .remove(&active.task.conversation_id);
        self.inner.tasks.remove(&active.task.task_id);
    }

    fn reserve_start(&self, conversation_id: &str) -> AppResult<StartReservation> {
        if self.inner.active.lock().contains_key(conversation_id) {
            return Err(AppErrorDto::new(
                "ai.chat_task_active",
                "该会话正在生成回复",
            ));
        }
        let mut starting = self.inner.starting.lock();
        if !starting.insert(conversation_id.to_string()) {
            return Err(AppErrorDto::new(
                "ai.chat_task_active",
                "该会话正在启动生成任务",
            ));
        }
        Ok(StartReservation {
            inner: self.inner.clone(),
            conversation_id: conversation_id.to_string(),
            committed: false,
        })
    }

    async fn execute_generation(
        &self,
        ai: &AiService,
        active: &ActiveChatTask,
        model_id: &str,
    ) -> AppResult<AiStreamResult> {
        let model = ai.resolve_chat_model(Some(model_id)).await?;
        let mut messages = self.request_history(&active.task.conversation_id).await?;
        let mut trimmed = trim_to_context(&mut messages, model.config.context_window)?;
        if trimmed > 0 {
            self.set_trimmed_turns(&active.task.assistant_message_id, trimmed)
                .await?;
            send_active(
                active,
                AiChatStreamPayload::ContextTrimmed { turns: trimmed },
            );
        }
        let mut retries = 0;
        loop {
            let request_messages: Vec<AiChatRequestMessage> =
                messages.iter().map(|value| value.request.clone()).collect();
            let active_for_delta = active.clone();
            let service = self.clone();
            let assistant_id = active.task.assistant_message_id.clone();
            let checkpoint = Arc::new(Mutex::new((Instant::now(), 0_usize)));
            let checkpoint_ref = checkpoint.clone();
            let event_batch = Arc::new(Mutex::new((Instant::now(), 0_usize)));
            let event_batch_ref = event_batch.clone();
            let result = ai
                .stream_chat(
                    Some(model_id),
                    &request_messages,
                    active.extra_body_selections.as_slice(),
                    &active.cancellation,
                    move |delta| {
                        {
                            let mut text = active_for_delta.text.lock();
                            text.push_str(delta);
                            if text.len() > MAX_ASSISTANT_MESSAGE_BYTES {
                                return Err(AppErrorDto::new(
                                    "ai.response_too_large",
                                    "模型回复超过 2MB 上限",
                                ));
                            }
                        }
                        let should_flush = {
                            let mut batch = event_batch_ref.lock();
                            batch.1 = batch.1.saturating_add(delta.len());
                            let flush = batch.0.elapsed() >= EVENT_FLUSH_INTERVAL
                                || batch.1 >= EVENT_FLUSH_BYTES;
                            if flush {
                                batch.0 = Instant::now();
                                batch.1 = 0;
                            }
                            flush
                        };
                        if should_flush {
                            send_unsent_text(&active_for_delta);
                        }
                        let mut state = checkpoint_ref.lock();
                        state.1 = state.1.saturating_add(delta.len());
                        if state.0.elapsed() >= CHECKPOINT_INTERVAL || state.1 >= CHECKPOINT_BYTES {
                            state.0 = Instant::now();
                            state.1 = 0;
                            let snapshot = active_for_delta.text.lock().clone();
                            let service = service.clone();
                            let assistant_id = assistant_id.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ =
                                    service.checkpoint_assistant(&assistant_id, &snapshot).await;
                            });
                        }
                        Ok(())
                    },
                )
                .await;
            send_unsent_text(active);
            match result {
                Err(error)
                    if error.code == "ai.context_length_exceeded"
                        && retries < 2
                        && active.text.lock().is_empty() =>
                {
                    retries += 1;
                    let removed = trim_one_turn(&mut messages);
                    if removed == 0 {
                        return Err(error);
                    }
                    trimmed += removed;
                    self.set_trimmed_turns(&active.task.assistant_message_id, trimmed)
                        .await?;
                    send_active(
                        active,
                        AiChatStreamPayload::ContextTrimmed { turns: trimmed },
                    );
                }
                Ok(mut result) => {
                    fill_missing_usage(&mut result.usage, &messages, &result.text);
                    return Ok(result);
                }
                Err(error) => return Err(error),
            }
        }
    }

    async fn maybe_generate_title(
        &self,
        ai: &AiService,
        active: &ActiveChatTask,
        model_id: &str,
    ) -> AppResult<()> {
        let row = sqlx::query("SELECT title,title_source FROM ai_chat_conversations WHERE id=?")
            .bind(&active.task.conversation_id)
            .fetch_optional(self.pool()?)
            .await
            .app_error("ai.chat_read_failed", "无法生成会话标题")?;
        let Some(row) = row else { return Ok(()) };
        let title: String = row
            .try_get("title")
            .app_error("ai.chat_invalid_data", "会话无效")?;
        let source: String = row
            .try_get("title_source")
            .app_error("ai.chat_invalid_data", "会话无效")?;
        if title != "新会话" || source != "automatic" {
            return Ok(());
        }
        let first = sqlx::query("SELECT id,content FROM ai_chat_messages WHERE conversation_id=? AND role='user' ORDER BY sequence LIMIT 1")
            .bind(&active.task.conversation_id).fetch_optional(self.pool()?).await
            .app_error("ai.chat_read_failed", "无法生成会话标题")?;
        let Some(first) = first else { return Ok(()) };
        let first_id: String = first
            .try_get("id")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let content: String = first
            .try_get("content")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let fallback = if content.trim().is_empty() {
            sqlx::query_scalar::<_, String>(
                "SELECT file_name FROM ai_chat_attachments WHERE message_id=? ORDER BY created_at LIMIT 1",
            )
            .bind(first_id)
            .fetch_optional(self.pool()?)
            .await
            .app_error("ai.chat_read_failed", "无法生成会话标题")?
            .map_or_else(|| "附件会话".to_string(), |name| auto_title(&name))
        } else {
            auto_title(&content)
        };
        let prompt = format!(
            "请为下面的对话生成不超过20个中文字符的简洁标题。只输出标题，不要引号和解释：\n{}",
            content
        );
        let generated = ai
            .invoke_title_text(model_id, &prompt)
            .await
            .ok()
            .and_then(|result| sanitize_auto_title(&result.text))
            .unwrap_or(fallback);
        let result = sqlx::query("UPDATE ai_chat_conversations SET title=?,updated_at=? WHERE id=? AND title_source='automatic' AND title='新会话'")
            .bind(&generated).bind(Utc::now().to_rfc3339()).bind(&active.task.conversation_id)
            .execute(self.pool()?).await.app_error("ai.chat_write_failed", "无法更新会话标题")?;
        if result.rows_affected() > 0 {
            send_active(
                active,
                AiChatStreamPayload::TitleUpdated { title: generated },
            );
        }
        Ok(())
    }

    async fn request_history(
        &self,
        conversation_id: &str,
    ) -> AppResult<Vec<RequestHistoryMessage>> {
        let rows = sqlx::query("SELECT id,role,content FROM ai_chat_messages WHERE conversation_id=? AND (status='completed' OR role='user') ORDER BY sequence")
            .bind(conversation_id).fetch_all(self.pool()?).await.app_error("ai.chat_read_failed", "无法恢复对话历史")?;
        let mut output = Vec::with_capacity(rows.len());
        for row in rows {
            let id: String = row
                .try_get("id")
                .app_error("ai.chat_invalid_data", "聊天记录无效")?;
            let role: String = row
                .try_get("role")
                .app_error("ai.chat_invalid_data", "聊天记录无效")?;
            let content: String = row
                .try_get("content")
                .app_error("ai.chat_invalid_data", "聊天记录无效")?;
            let attachments = self.attachments_for_message(&id).await?;
            let mut parts = Vec::new();
            if !content.trim().is_empty() {
                parts.push(AiChatRequestPart::Text(content.clone()));
            }
            for attachment in attachments {
                let bytes = tokio::fs::read(self.attachment_path(&attachment.storage_key)?)
                    .await
                    .app_error("ai.attachment_read_failed", "无法读取聊天附件")?;
                match attachment.public.kind {
                    AiChatAttachmentKind::Image => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                        parts.push(AiChatRequestPart::ImageDataUrl(format!(
                            "data:{};base64,{}",
                            attachment.public.media_type, encoded
                        )));
                    }
                    AiChatAttachmentKind::Text => {
                        let text = String::from_utf8(bytes).map_err(|_| {
                            AppErrorDto::new("ai.attachment_invalid_utf8", "文本附件不是有效 UTF-8")
                        })?;
                        parts.push(AiChatRequestPart::Text(format!(
                            "--- 附件：{} ---\n{}\n--- 附件结束 ---",
                            attachment.public.file_name, text
                        )));
                    }
                }
            }
            let token_estimate = estimate_parts(&parts);
            output.push(RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: if role == "assistant" {
                        "assistant"
                    } else {
                        "user"
                    },
                    parts,
                },
                token_estimate,
                is_user: role == "user",
            });
        }
        Ok(output)
    }

    async fn create_generation_messages(
        &self,
        request: &StartAiChatGenerationRequest,
        attachments: &[StoredAttachment],
    ) -> AppResult<(AiChatMessage, AiChatMessage)> {
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法开始生成任务")?;
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_messages WHERE conversation_id=?")
                .bind(&request.conversation_id)
                .fetch_one(&mut *transaction)
                .await
                .app_error("ai.chat_read_failed", "无法创建消息")?;
        if count.saturating_add(2) > MAX_MESSAGES_PER_CONVERSATION {
            return Err(AppErrorDto::new(
                "ai.chat_message_limit",
                "会话消息已达到上限",
            ));
        }
        let now = Utc::now().to_rfc3339();
        let user_id = uuid::Uuid::new_v4().to_string();
        let assistant_id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,content,created_at,updated_at) VALUES(?,?,?,'user','completed',?,?,?)")
            .bind(&user_id).bind(&request.conversation_id).bind(count).bind(&request.content).bind(&now).bind(&now)
            .execute(&mut *transaction).await.app_error("ai.chat_write_failed", "无法保存用户消息")?;
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,content,created_at,updated_at) VALUES(?,?,?,'assistant','streaming','',?,?)")
            .bind(&assistant_id).bind(&request.conversation_id).bind(count + 1).bind(&now).bind(&now)
            .execute(&mut *transaction).await.app_error("ai.chat_write_failed", "无法创建回复消息")?;
        for attachment in attachments {
            sqlx::query("UPDATE ai_chat_attachments SET message_id=?,state='attached' WHERE id=? AND state='staged'")
                .bind(&user_id).bind(&attachment.public.id).execute(&mut *transaction).await
                .app_error("ai.chat_write_failed", "无法绑定聊天附件")?;
        }
        sqlx::query("UPDATE ai_chat_conversations SET updated_at=? WHERE id=?")
            .bind(&now)
            .bind(&request.conversation_id)
            .execute(&mut *transaction)
            .await
            .app_error("ai.chat_write_failed", "无法更新会话")?;
        transaction
            .commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交生成任务")?;
        Ok((
            self.message(&user_id).await?,
            self.message(&assistant_id).await?,
        ))
    }

    async fn prepare_regeneration_message(
        &self,
        conversation_id: &str,
        assistant_id: &str,
    ) -> AppResult<(AiChatMessage, AiChatMessage)> {
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法开始重新生成")?;
        let row = sqlx::query(
            "SELECT u.id AS user_id FROM ai_chat_messages a \
             JOIN ai_chat_messages u ON u.conversation_id = a.conversation_id \
               AND u.sequence = a.sequence - 1 AND u.role = 'user' \
             WHERE a.id = ? AND a.conversation_id = ? AND a.role = 'assistant' \
               AND a.sequence = (SELECT MAX(sequence) FROM ai_chat_messages WHERE conversation_id = ?)",
        )
        .bind(assistant_id)
        .bind(conversation_id)
        .bind(conversation_id)
        .fetch_optional(&mut *transaction)
        .await
        .app_error("ai.chat_read_failed", "无法读取待重新生成的消息")?
        .ok_or_else(|| {
            AppErrorDto::new(
                "ai.chat_regeneration_not_latest",
                "只能重新生成会话中的最后一条模型回复",
            )
        })?;
        let user_id: String = row
            .try_get("user_id")
            .app_error("ai.chat_invalid_data", "聊天记录无效")?;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE ai_chat_messages SET status = 'streaming', content = '', model_snapshot = NULL, \
             input_tokens = NULL, output_tokens = NULL, context_limit = NULL, trimmed_turns = 0, \
             updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(assistant_id)
        .execute(&mut *transaction)
        .await
        .app_error("ai.chat_write_failed", "无法重置模型回复")?;
        sqlx::query("UPDATE ai_chat_conversations SET updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(conversation_id)
            .execute(&mut *transaction)
            .await
            .app_error("ai.chat_write_failed", "无法更新会话")?;
        transaction
            .commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交重新生成任务")?;
        Ok((
            self.message(&user_id).await?,
            self.message(assistant_id).await?,
        ))
    }

    async fn insert_message(
        &self,
        conversation_id: &str,
        role: AiChatRole,
        content: &str,
        status: &str,
    ) -> AppResult<AiChatMessage> {
        self.conversation(conversation_id).await?;
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_messages WHERE conversation_id=?")
                .bind(conversation_id)
                .fetch_one(self.pool()?)
                .await
                .app_error("ai.chat_read_failed", "无法保存消息")?;
        if count >= MAX_MESSAGES_PER_CONVERSATION {
            return Err(AppErrorDto::new(
                "ai.chat_message_limit",
                "会话消息已达到上限",
            ));
        }
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,content,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)")
            .bind(&id).bind(conversation_id).bind(count).bind(role.key()).bind(status).bind(content).bind(&now).bind(&now)
            .execute(self.pool()?).await.app_error("ai.chat_write_failed", "无法保存消息")?;
        sqlx::query("UPDATE ai_chat_conversations SET updated_at=? WHERE id=?")
            .bind(&now)
            .bind(conversation_id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法更新会话")?;
        self.message(&id).await
    }

    async fn message(&self, id: &str) -> AppResult<AiChatMessage> {
        let row = sqlx::query("SELECT id,conversation_id,sequence,role,status,content,input_tokens,output_tokens,context_limit,trimmed_turns,created_at,updated_at FROM ai_chat_messages WHERE id=?")
            .bind(id).fetch_optional(self.pool()?).await.app_error("ai.chat_read_failed", "无法读取消息")?
            .ok_or_else(|| AppErrorDto::new("ai.chat_message_not_found", "聊天消息不存在"))?;
        self.message_from_row(&row).await
    }

    async fn message_from_row(&self, row: &sqlx::sqlite::SqliteRow) -> AppResult<AiChatMessage> {
        let id: String = row
            .try_get("id")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let role: String = row
            .try_get("role")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let status: String = row
            .try_get("status")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let input_tokens: Option<i64> = row
            .try_get("input_tokens")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let output_tokens: Option<i64> = row
            .try_get("output_tokens")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        let context_limit: Option<i64> = row
            .try_get("context_limit")
            .app_error("ai.chat_invalid_data", "消息无效")?;
        Ok(AiChatMessage {
            attachments: self
                .attachments_for_message(&id)
                .await?
                .into_iter()
                .map(|value| value.public)
                .collect(),
            id,
            conversation_id: row
                .try_get("conversation_id")
                .app_error("ai.chat_invalid_data", "消息无效")?,
            sequence: bounded_u32(
                row.try_get("sequence")
                    .app_error("ai.chat_invalid_data", "消息无效")?,
            )?,
            role: AiChatRole::parse(&role)?,
            status: AiChatMessageStatus::parse(&status)?,
            content: row
                .try_get("content")
                .app_error("ai.chat_invalid_data", "消息无效")?,
            usage: AiChatUsage {
                input_tokens: input_tokens.map(bounded_u32).transpose()?,
                output_tokens: output_tokens.map(bounded_u32).transpose()?,
                context_limit: context_limit.map(bounded_u32).transpose()?,
                trimmed_turns: bounded_u32(
                    row.try_get("trimmed_turns")
                        .app_error("ai.chat_invalid_data", "消息无效")?,
                )?,
            },
            created_at: row
                .try_get("created_at")
                .app_error("ai.chat_invalid_data", "消息无效")?,
            updated_at: row
                .try_get("updated_at")
                .app_error("ai.chat_invalid_data", "消息无效")?,
        })
    }

    async fn attachment(&self, id: &str) -> AppResult<AiChatAttachment> {
        let row = sqlx::query("SELECT id,message_id,file_name,media_type,byte_size,kind,created_at FROM ai_chat_attachments WHERE id=?")
            .bind(id).fetch_optional(self.pool()?).await.app_error("ai.chat_read_failed", "无法读取附件")?
            .ok_or_else(|| AppErrorDto::new("ai.attachment_not_found", "附件不存在"))?;
        attachment_from_row(&row)
    }

    async fn attachments_for_message(&self, message_id: &str) -> AppResult<Vec<StoredAttachment>> {
        let rows = sqlx::query("SELECT id,message_id,storage_key,file_name,media_type,byte_size,kind,created_at FROM ai_chat_attachments WHERE message_id=? ORDER BY created_at")
            .bind(message_id).fetch_all(self.pool()?).await.app_error("ai.chat_read_failed", "无法读取消息附件")?;
        rows.iter().map(stored_attachment_from_row).collect()
    }

    async fn validate_staged_selection(
        &self,
        request: &StartAiChatGenerationRequest,
    ) -> AppResult<Vec<StoredAttachment>> {
        if request.attachment_ids.len() > usize::try_from(MAX_ATTACHMENTS_PER_MESSAGE).unwrap_or(8)
        {
            return Err(AppErrorDto::new(
                "ai.attachment_count_limit",
                "一条消息最多上传 8 个附件",
            ));
        }
        let mut unique = std::collections::HashSet::new();
        let mut values = Vec::with_capacity(request.attachment_ids.len());
        let mut total = 0_i64;
        for id in &request.attachment_ids {
            if !unique.insert(id) {
                return Err(AppErrorDto::new("ai.attachment_duplicate", "附件不能重复"));
            }
            let row = sqlx::query("SELECT id,message_id,storage_key,file_name,media_type,byte_size,kind,created_at FROM ai_chat_attachments WHERE id=? AND conversation_id=? AND state='staged'")
                .bind(id).bind(&request.conversation_id).fetch_optional(self.pool()?).await.app_error("ai.chat_read_failed", "无法读取暂存附件")?
                .ok_or_else(|| AppErrorDto::new("ai.attachment_not_found", "暂存附件不存在或不属于当前会话"))?;
            let value = stored_attachment_from_row(&row)?;
            total = total.saturating_add(i64::try_from(value.public.byte_size).unwrap_or(i64::MAX));
            values.push(value);
        }
        if total > MAX_MESSAGE_ATTACHMENT_BYTES {
            return Err(AppErrorDto::new(
                "ai.attachment_total_limit",
                "一条消息的附件总计不能超过 40MB",
            ));
        }
        Ok(values)
    }

    async fn checkpoint_assistant(&self, id: &str, content: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE ai_chat_messages SET content=?,updated_at=? WHERE id=? AND status='streaming'",
        )
        .bind(content)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(self.pool()?)
        .await
        .app_error("ai.chat_write_failed", "无法保存流式回复检查点")?;
        Ok(())
    }

    async fn finish_assistant(&self, id: &str, content: &str, status: &str) -> AppResult<()> {
        sqlx::query("UPDATE ai_chat_messages SET content=?,status=?,updated_at=? WHERE id=? AND status='streaming'")
            .bind(content).bind(status).bind(Utc::now().to_rfc3339()).bind(id).execute(self.pool()?).await
            .app_error("ai.chat_write_failed", "无法保存回复终态")?;
        Ok(())
    }

    async fn complete_assistant(
        &self,
        id: &str,
        content: &str,
        usage: &AiChatUsage,
        result: &AiStreamResult,
    ) -> AppResult<()> {
        let snapshot = serde_json::to_string(&result.model)
            .app_error("ai.chat_write_failed", "无法保存模型快照")?;
        sqlx::query("UPDATE ai_chat_messages SET content=?,status='completed',model_snapshot=?,input_tokens=?,output_tokens=?,context_limit=?,trimmed_turns=?,updated_at=? WHERE id=? AND status='streaming'")
            .bind(content).bind(snapshot).bind(usage.input_tokens).bind(usage.output_tokens).bind(usage.context_limit)
            .bind(usage.trimmed_turns).bind(Utc::now().to_rfc3339()).bind(id).execute(self.pool()?).await
            .app_error("ai.chat_write_failed", "无法保存模型回复")?;
        Ok(())
    }

    async fn set_trimmed_turns(&self, id: &str, turns: u32) -> AppResult<()> {
        sqlx::query("UPDATE ai_chat_messages SET trimmed_turns=? WHERE id=?")
            .bind(turns)
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("ai.chat_write_failed", "无法记录上下文裁剪")?;
        Ok(())
    }

    async fn trimmed_turns(&self, id: &str) -> AppResult<u32> {
        let value: i64 =
            sqlx::query_scalar("SELECT trimmed_turns FROM ai_chat_messages WHERE id=?")
                .bind(id)
                .fetch_one(self.pool()?)
                .await
                .app_error("ai.chat_read_failed", "无法读取上下文用量")?;
        bounded_u32(value)
    }

    async fn cleanup_expired_staged(&self) -> AppResult<()> {
        let cutoff = (Utc::now()
            - chrono::Duration::from_std(STAGED_ATTACHMENT_TTL).unwrap_or_default())
        .to_rfc3339();
        let rows = sqlx::query(
            "SELECT id,storage_key FROM ai_chat_attachments WHERE state='staged' AND created_at<?",
        )
        .bind(cutoff)
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.chat_read_failed", "无法清理过期附件")?;
        for row in rows {
            let id: String = row
                .try_get("id")
                .app_error("ai.chat_invalid_data", "附件记录无效")?;
            let key: String = row
                .try_get("storage_key")
                .app_error("ai.chat_invalid_data", "附件记录无效")?;
            sqlx::query("DELETE FROM ai_chat_attachments WHERE id=? AND state='staged'")
                .bind(id)
                .execute(self.pool()?)
                .await
                .app_error("ai.chat_write_failed", "无法清理过期附件")?;
            if let Ok(path) = self.attachment_path(&key) {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
        Ok(())
    }

    async fn cleanup_orphan_files(&self) -> AppResult<()> {
        if !tokio::fs::try_exists(&self.inner.attachment_root)
            .await
            .app_error("ai.attachment_read_failed", "无法检查附件目录")?
        {
            return Ok(());
        }
        let known: HashSet<String> =
            sqlx::query_scalar("SELECT storage_key FROM ai_chat_attachments")
                .fetch_all(self.pool()?)
                .await
                .app_error("ai.chat_read_failed", "无法检查附件记录")?
                .into_iter()
                .collect();
        let mut entries = tokio::fs::read_dir(&self.inner.attachment_root)
            .await
            .app_error("ai.attachment_read_failed", "无法读取附件目录")?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .app_error("ai.attachment_read_failed", "无法读取附件目录")?
        {
            let path = entry.path();
            let key = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            if path.extension().and_then(|value| value.to_str()) == Some("bin")
                && uuid::Uuid::parse_str(key).is_ok()
                && !known.contains(key)
            {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
        Ok(())
    }

    fn attachment_path(&self, storage_key: &str) -> AppResult<PathBuf> {
        uuid::Uuid::parse_str(storage_key)
            .map_err(|_| AppErrorDto::new("ai.attachment_invalid_path", "附件存储标识无效"))?;
        Ok(self
            .inner
            .attachment_root
            .join(format!("{storage_key}.bin")))
    }
}

#[derive(Debug, Clone)]
struct StoredAttachment {
    public: AiChatAttachment,
    storage_key: String,
}

#[derive(Debug, Clone)]
struct RequestHistoryMessage {
    request: AiChatRequestMessage,
    token_estimate: u64,
    is_user: bool,
}

fn send_active(active: &ActiveChatTask, payload: AiChatStreamPayload) {
    let _event_guard = active.event_lock.lock();
    send_active_unlocked(active, payload);
}

fn send_active_unlocked(active: &ActiveChatTask, payload: AiChatStreamPayload) {
    let event = AiChatStreamEvent {
        task_id: active.task.task_id.clone(),
        conversation_id: active.task.conversation_id.clone(),
        payload,
    };
    let mut channel = active.channel.lock();
    if channel
        .as_ref()
        .is_some_and(|value| value.send(event).is_err())
    {
        *channel = None;
    }
}

fn send_unsent_text(active: &ActiveChatTask) {
    let _event_guard = active.event_lock.lock();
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
    send_active_unlocked(active, AiChatStreamPayload::TextDelta { delta, snapshot });
}

fn trim_to_context(
    messages: &mut Vec<RequestHistoryMessage>,
    limit: Option<u32>,
) -> AppResult<u32> {
    let Some(limit) = limit else { return Ok(0) };
    let target = u64::from(limit).saturating_mul(9) / 10;
    let current = messages
        .last()
        .map(|value| value.token_estimate)
        .unwrap_or(0);
    if current > target {
        return Err(AppErrorDto::new(
            "ai.current_message_too_large",
            "当前消息本身已超过模型上下文窗口",
        ));
    }
    let mut turns = 0;
    while messages
        .iter()
        .map(|value| value.token_estimate)
        .sum::<u64>()
        > target
    {
        let removed = trim_one_turn(messages);
        if removed == 0 {
            return Err(AppErrorDto::new(
                "ai.current_message_too_large",
                "当前消息本身已超过模型上下文窗口",
            ));
        }
        turns += removed;
    }
    Ok(turns)
}

fn trim_one_turn(messages: &mut Vec<RequestHistoryMessage>) -> u32 {
    if messages.len() <= 1 {
        return 0;
    }
    let mut removed_user = 0;
    loop {
        if messages.len() <= 1 {
            break;
        }
        let removed = messages.remove(0);
        if removed.is_user {
            removed_user += 1;
        }
        if removed_user > 0 && messages.first().is_some_and(|value| value.is_user) {
            break;
        }
    }
    removed_user
}

fn estimate_parts(parts: &[AiChatRequestPart]) -> u64 {
    parts
        .iter()
        .map(|part| match part {
            AiChatRequestPart::Text(text) => estimate_text_tokens(text),
            AiChatRequestPart::ImageDataUrl(_) => 2_048,
        })
        .sum()
}

fn estimate_text_tokens(text: &str) -> u64 {
    u64::try_from(text.chars().count())
        .unwrap_or(u64::MAX)
        .div_ceil(3)
        .saturating_add(8)
}

fn fill_missing_usage(usage: &mut AiStreamUsage, messages: &[RequestHistoryMessage], output: &str) {
    usage.input_tokens.get_or_insert_with(|| {
        bounded_token_count(messages.iter().map(|message| message.token_estimate).sum())
    });
    usage
        .output_tokens
        .get_or_insert_with(|| bounded_token_count(estimate_text_tokens(output)));
}

fn bounded_token_count(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn validate_message(value: &str, limit: usize) -> AppResult<()> {
    if value.trim().is_empty() || value.len() > limit {
        return Err(AppErrorDto::new(
            "ai.chat_invalid_message",
            "消息内容不能为空或超过大小限制",
        ));
    }
    Ok(())
}

fn validate_message_or_attachments(value: &str, attachments: &[String]) -> AppResult<()> {
    if value.len() > MAX_USER_MESSAGE_BYTES || (value.trim().is_empty() && attachments.is_empty()) {
        return Err(AppErrorDto::new(
            "ai.chat_invalid_message",
            "消息不能为空且文本不能超过 64KB",
        ));
    }
    Ok(())
}

fn valid_name(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_TITLE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(AppErrorDto::new("ai.chat_invalid_name", "名称格式无效"));
    }
    Ok(value.to_string())
}

fn valid_search_query(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_SEARCH_QUERY_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(AppErrorDto::new(
            "ai.chat_invalid_search",
            "搜索内容格式无效",
        ));
    }
    Ok(value.to_string())
}

fn escape_like_pattern(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn valid_file_name(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 255
        || value.chars().any(char::is_control)
        || value.contains(['/', '\\'])
        || value == "."
        || value == ".."
    {
        return Err(AppErrorDto::new(
            "ai.attachment_invalid_name",
            "附件文件名无效",
        ));
    }
    Ok(value.to_string())
}

fn validate_attachment(
    media_type: &str,
    bytes: &[u8],
) -> AppResult<(AiChatAttachmentKind, String)> {
    let media_type = media_type.to_ascii_lowercase();
    if let Some(detected_media_type) = detect_image_media_type(bytes) {
        return Ok((AiChatAttachmentKind::Image, detected_media_type.to_string()));
    }
    let text_type = media_type.starts_with("text/")
        || matches!(
            media_type.as_str(),
            "application/json"
                | "application/typescript"
                | "application/javascript"
                | "application/yaml"
        );
    if text_type && std::str::from_utf8(bytes).is_ok() {
        return Ok((AiChatAttachmentKind::Text, media_type));
    }
    Err(AppErrorDto::new(
        "ai.attachment_invalid_type",
        "附件 MIME、文件签名或 UTF-8 内容无效",
    ))
}

fn detect_image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn normalized_attachment_media_type(file_name: &str, reported_media_type: &str) -> String {
    let reported = reported_media_type.trim().to_ascii_lowercase();
    if matches!(
        reported.as_str(),
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "text/plain"
            | "text/markdown"
            | "text/javascript"
            | "text/css"
            | "application/json"
            | "application/typescript"
            | "application/javascript"
            | "application/yaml"
    ) {
        return reported;
    }

    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    let inferred = match extension.as_deref() {
        Some("png") => Some("image/png"),
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        Some("gif") => Some("image/gif"),
        Some("webp") => Some("image/webp"),
        Some("json") => Some("application/json"),
        Some("ts" | "tsx") => Some("application/typescript"),
        Some("js" | "jsx") => Some("application/javascript"),
        Some("yaml" | "yml") => Some("application/yaml"),
        Some("css") => Some("text/css"),
        Some("txt" | "md" | "rs" | "py" | "java" | "go") => Some("text/plain"),
        _ => None,
    };
    inferred
        .unwrap_or(if reported.is_empty() {
            "application/octet-stream"
        } else {
            reported.as_str()
        })
        .to_string()
}

fn auto_title(value: &str) -> String {
    let compact = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = compact.chars().take(MAX_AUTO_TITLE_CHARS).collect();
    if title.is_empty() {
        "附件会话".to_string()
    } else {
        title
    }
}

fn sanitize_auto_title(value: &str) -> Option<String> {
    let value = value.trim().trim_matches(['"', '\'', '“', '”']);
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.chars().take(MAX_AUTO_TITLE_CHARS).collect())
}

fn bounded_u32(value: i64) -> AppResult<u32> {
    u32::try_from(value).map_err(|_| AppErrorDto::new("ai.chat_invalid_data", "聊天记录数值无效"))
}

fn group_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AiChatGroup> {
    Ok(AiChatGroup {
        id: row
            .try_get("id")
            .app_error("ai.chat_invalid_data", "会话分组无效")?,
        name: row
            .try_get("name")
            .app_error("ai.chat_invalid_data", "会话分组无效")?,
        sort_order: bounded_u32(
            row.try_get("sort_order")
                .app_error("ai.chat_invalid_data", "会话分组无效")?,
        )?,
        created_at: row
            .try_get("created_at")
            .app_error("ai.chat_invalid_data", "会话分组无效")?,
        updated_at: row
            .try_get("updated_at")
            .app_error("ai.chat_invalid_data", "会话分组无效")?,
    })
}

fn conversation_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AiChatConversation> {
    Ok(AiChatConversation {
        id: row
            .try_get("id")
            .app_error("ai.chat_invalid_data", "会话无效")?,
        group_id: row
            .try_get("group_id")
            .app_error("ai.chat_invalid_data", "会话无效")?,
        title: row
            .try_get("title")
            .app_error("ai.chat_invalid_data", "会话无效")?,
        model_config_id: row
            .try_get("model_config_id")
            .app_error("ai.chat_invalid_data", "会话无效")?,
        is_pinned: row
            .try_get::<i64, _>("is_pinned")
            .app_error("ai.chat_invalid_data", "会话无效")?
            != 0,
        message_count: bounded_u32(
            row.try_get("message_count")
                .app_error("ai.chat_invalid_data", "会话无效")?,
        )?,
        created_at: row
            .try_get("created_at")
            .app_error("ai.chat_invalid_data", "会话无效")?,
        updated_at: row
            .try_get("updated_at")
            .app_error("ai.chat_invalid_data", "会话无效")?,
    })
}

fn attachment_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AiChatAttachment> {
    let kind: String = row
        .try_get("kind")
        .app_error("ai.chat_invalid_data", "附件无效")?;
    Ok(AiChatAttachment {
        id: row
            .try_get("id")
            .app_error("ai.chat_invalid_data", "附件无效")?,
        message_id: row
            .try_get("message_id")
            .app_error("ai.chat_invalid_data", "附件无效")?,
        file_name: row
            .try_get("file_name")
            .app_error("ai.chat_invalid_data", "附件无效")?,
        media_type: row
            .try_get("media_type")
            .app_error("ai.chat_invalid_data", "附件无效")?,
        byte_size: u64::try_from(
            row.try_get::<i64, _>("byte_size")
                .app_error("ai.chat_invalid_data", "附件无效")?,
        )
        .map_err(|_| AppErrorDto::new("ai.chat_invalid_data", "附件大小无效"))?,
        kind: AiChatAttachmentKind::parse(&kind)?,
        created_at: row
            .try_get("created_at")
            .app_error("ai.chat_invalid_data", "附件无效")?,
    })
}

fn stored_attachment_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<StoredAttachment> {
    Ok(StoredAttachment {
        public: attachment_from_row(row)?,
        storage_key: row
            .try_get("storage_key")
            .app_error("ai.chat_invalid_data", "附件无效")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::{DataProtector, TestDataProtector};

    #[test]
    fn validates_real_image_signatures_and_utf8() {
        assert_eq!(
            validate_attachment("image/png", b"\x89PNG\r\n\x1a\nrest"),
            Ok((AiChatAttachmentKind::Image, "image/png".into()))
        );
        assert_eq!(
            validate_attachment("image/jpeg", b"\x89PNG\r\n\x1a\nrest"),
            Ok((AiChatAttachmentKind::Image, "image/png".into()))
        );
        assert!(validate_attachment("image/png", b"not png").is_err());
        assert_eq!(
            validate_attachment("text/plain", "你好".as_bytes()),
            Ok((AiChatAttachmentKind::Text, "text/plain".into()))
        );
        assert!(validate_attachment("text/plain", &[0xff]).is_err());
    }

    #[test]
    fn normalizes_browser_attachment_media_types_before_validation() {
        assert_eq!(
            normalized_attachment_media_type("message.ts", "video/mp2t"),
            "application/typescript"
        );
        assert_eq!(
            normalized_attachment_media_type("config.yaml", "application/x-yaml"),
            "application/yaml"
        );
        assert_eq!(
            normalized_attachment_media_type("image.webp", ""),
            "image/webp"
        );
        assert_eq!(
            normalized_attachment_media_type("archive.exe", "application/x-msdownload"),
            "application/x-msdownload"
        );
    }

    #[test]
    fn context_trimming_keeps_current_message() {
        let mut messages = vec![
            RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: "user",
                    parts: vec![],
                },
                token_estimate: 80,
                is_user: true,
            },
            RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: "assistant",
                    parts: vec![],
                },
                token_estimate: 80,
                is_user: false,
            },
            RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: "user",
                    parts: vec![],
                },
                token_estimate: 20,
                is_user: true,
            },
        ];
        assert_eq!(trim_to_context(&mut messages, Some(100)), Ok(1));
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].token_estimate, 20);
    }

    #[test]
    fn fills_missing_stream_usage_without_overwriting_provider_values() {
        let messages = vec![
            RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: "user",
                    parts: vec![],
                },
                token_estimate: 24,
                is_user: true,
            },
            RequestHistoryMessage {
                request: AiChatRequestMessage {
                    role: "assistant",
                    parts: vec![],
                },
                token_estimate: 16,
                is_user: false,
            },
        ];
        let mut usage = AiStreamUsage {
            input_tokens: Some(35),
            output_tokens: None,
        };

        fill_missing_usage(&mut usage, &messages, "这是回复");

        assert_eq!(usage.input_tokens, Some(35));
        assert_eq!(usage.output_tokens, Some(10));
    }

    #[tokio::test]
    async fn search_migration_backfills_existing_conversations_and_bounded_messages() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect sqlite");
        sqlx::raw_sql(include_str!("../../../migrations/0003_ai_chat.sql"))
            .execute(&pool)
            .await
            .expect("create pre-search schema");
        sqlx::query(
            "INSERT INTO ai_chat_conversations(\
             id,title,title_source,is_pinned,created_at,updated_at\
             ) VALUES('conversation-1','迁移前标题','manual',0,'2026-01-01','2026-01-01')",
        )
        .execute(&pool)
        .await
        .expect("insert conversation");
        let content = format!("迁移前消息{}范围外标记", "a".repeat(32_768));
        sqlx::query(
            "INSERT INTO ai_chat_messages(\
             id,conversation_id,sequence,role,status,content,created_at,updated_at\
             ) VALUES('message-1','conversation-1',0,'user','completed',?,'2026-01-01','2026-01-01')",
        )
        .bind(content)
        .execute(&pool)
        .await
        .expect("insert message");

        sqlx::raw_sql(include_str!("../../../migrations/0004_ai_chat_search.sql"))
            .execute(&pool)
            .await
            .expect("apply search migration");
        let title_hits: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ai_chat_search_documents \
             WHERE ai_chat_search_documents MATCH '\"迁移前\"' \
             AND document_id = 'conversation:conversation-1'",
        )
        .fetch_one(&pool)
        .await
        .expect("search backfilled title");
        let outside_hits: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ai_chat_search_documents \
             WHERE ai_chat_search_documents MATCH '\"范围外标\"'",
        )
        .fetch_one(&pool)
        .await
        .expect("search beyond bounded prefix");
        let indexed_message_bytes: i64 = sqlx::query_scalar(
            "SELECT length(CAST(content AS BLOB)) FROM ai_chat_search_documents \
             WHERE document_id = 'message:message-1'",
        )
        .fetch_one(&pool)
        .await
        .expect("read indexed prefix size");
        assert_eq!(title_hits, 1);
        assert_eq!(outside_hits, 0);
        assert_eq!(indexed_message_bytes, 32_768);
    }

    #[test]
    fn context_trimming_rejects_an_oversized_current_message() {
        let mut messages = vec![RequestHistoryMessage {
            request: AiChatRequestMessage {
                role: "user",
                parts: vec![],
            },
            token_estimate: 91,
            is_user: true,
        }];
        let error = trim_to_context(&mut messages, Some(100)).expect_err("must reject");
        assert_eq!(error.code, "ai.current_message_too_large");
        assert_eq!(messages.len(), 1);
    }

    #[tokio::test]
    async fn conversation_group_and_attachment_lifecycle_is_persistent() {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("chat.sqlite"), protector).await;
        let service = AiChatService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        );
        service.recover_interrupted().await.expect("recover");
        let group = service
            .create_group(CreateAiChatGroupRequest {
                name: "工作".into(),
            })
            .await
            .expect("create group");
        let grouped_conversation = service
            .create_conversation(CreateAiChatConversationRequest {
                title: None,
                group_id: Some(group.id.clone()),
                model_config_id: None,
            })
            .await
            .expect("create grouped conversation");
        assert_eq!(grouped_conversation.group_id, Some(group.id.clone()));
        let invalid_group = service
            .create_conversation(CreateAiChatConversationRequest {
                title: None,
                group_id: Some("missing-group".into()),
                model_config_id: None,
            })
            .await
            .expect_err("reject missing group");
        assert_eq!(invalid_group.code, "ai.chat_group_not_found");
        let conversation = service
            .create_conversation(CreateAiChatConversationRequest {
                title: None,
                group_id: None,
                model_config_id: None,
            })
            .await
            .expect("create conversation");
        let updated = service
            .update_conversation(
                &conversation.id,
                None,
                Some(Some(group.id.clone())),
                Some(true),
                Some(Some("model-a".into())),
            )
            .await
            .expect("move and pin");
        assert_eq!(updated.group_id, Some(group.id.clone()));
        assert!(updated.is_pinned);
        assert_eq!(updated.model_config_id.as_deref(), Some("model-a"));

        let attachment = service
            .upload_attachment(UploadAiChatAttachmentRequest {
                conversation_id: conversation.id.clone(),
                file_name: "notes.txt".into(),
                media_type: "text/plain".into(),
                data_base64: base64::engine::general_purpose::STANDARD.encode("hello"),
            })
            .await
            .expect("upload attachment");
        let selected = service
            .validate_staged_selection(&StartAiChatGenerationRequest {
                conversation_id: conversation.id.clone(),
                content: "read it".into(),
                attachment_ids: vec![attachment.id.clone()],
                regenerate_assistant_message_id: None,
                extra_body_selections: Vec::new(),
            })
            .await
            .expect("select attachment");
        service
            .create_generation_messages(
                &StartAiChatGenerationRequest {
                    conversation_id: conversation.id.clone(),
                    content: "read it".into(),
                    attachment_ids: vec![attachment.id],
                    regenerate_assistant_message_id: None,
                    extra_body_selections: Vec::new(),
                },
                &selected,
            )
            .await
            .expect("persist generation messages");
        let messages = service
            .messages(ListAiChatMessagesRequest {
                conversation_id: conversation.id.clone(),
                before_sequence: None,
                limit: 100,
            })
            .await
            .expect("list messages");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].attachments[0].file_name, "notes.txt");
        assert!(matches!(messages[1].status, AiChatMessageStatus::Streaming));

        service.delete_group(&group.id).await.expect("delete group");
        assert_eq!(
            service
                .conversation(&conversation.id)
                .await
                .unwrap()
                .group_id,
            None
        );
        service
            .delete_conversation(&conversation.id)
            .await
            .expect("delete conversation");
        let mut files = tokio::fs::read_dir(directory.path().join("ai-chat-attachments"))
            .await
            .expect("attachment directory");
        assert!(files.next_entry().await.expect("read directory").is_none());
    }

    #[tokio::test]
    async fn attached_image_can_be_read_for_preview() {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("preview.sqlite"), protector).await;
        let service = AiChatService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        );
        let conversation = service
            .create_conversation(CreateAiChatConversationRequest {
                title: None,
                group_id: None,
                model_config_id: None,
            })
            .await
            .expect("create conversation");
        let image_bytes = b"\x89PNG\r\n\x1a\npreview";
        let attachment = service
            .upload_attachment(UploadAiChatAttachmentRequest {
                conversation_id: conversation.id.clone(),
                file_name: "preview.png".into(),
                media_type: "image/png".into(),
                data_base64: base64::engine::general_purpose::STANDARD.encode(image_bytes),
            })
            .await
            .expect("upload image");
        let request = StartAiChatGenerationRequest {
            conversation_id: conversation.id,
            content: "describe it".into(),
            attachment_ids: vec![attachment.id.clone()],
            regenerate_assistant_message_id: None,
            extra_body_selections: Vec::new(),
        };
        let selected = service
            .validate_staged_selection(&request)
            .await
            .expect("select image");
        service
            .create_generation_messages(&request, &selected)
            .await
            .expect("attach image to message");

        let preview = service
            .read_attachment_preview(&attachment.id)
            .await
            .expect("read image preview");
        assert_eq!(preview.attachment_id, attachment.id);
        assert_eq!(preview.file_name, "preview.png");
        assert_eq!(preview.media_type, "image/png");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(preview.data_base64)
                .expect("decode preview"),
            image_bytes
        );
    }

    #[tokio::test]
    async fn regeneration_reuses_latest_assistant_message_without_duplicating_user_message() {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("regeneration.sqlite"), protector).await;
        let service = AiChatService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        );
        let conversation = service
            .create_conversation(CreateAiChatConversationRequest {
                title: None,
                group_id: None,
                model_config_id: None,
            })
            .await
            .expect("create conversation");
        let user = service
            .insert_message(
                &conversation.id,
                AiChatRole::User,
                "请再回答一次",
                "completed",
            )
            .await
            .expect("insert user");
        let assistant = service
            .insert_message(
                &conversation.id,
                AiChatRole::Assistant,
                "旧回复",
                "completed",
            )
            .await
            .expect("insert assistant");

        let (regeneration_user, regeneration_assistant) = service
            .prepare_regeneration_message(&conversation.id, &assistant.id)
            .await
            .expect("prepare regeneration");
        let messages = service
            .messages(ListAiChatMessagesRequest {
                conversation_id: conversation.id,
                before_sequence: None,
                limit: 100,
            })
            .await
            .expect("list messages");

        assert_eq!(messages.len(), 2);
        assert_eq!(regeneration_user.id, user.id);
        assert_eq!(regeneration_assistant.id, assistant.id);
        assert_eq!(regeneration_assistant.content, "");
        assert!(matches!(
            regeneration_assistant.status,
            AiChatMessageStatus::Streaming
        ));
    }

    #[tokio::test]
    async fn conversation_search_tracks_titles_messages_and_deletes() {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("search.sqlite"), protector).await;
        let service = AiChatService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        );
        let conversation = service
            .create_conversation(CreateAiChatConversationRequest {
                title: Some("Rust 搜索会话".into()),
                group_id: None,
                model_config_id: None,
            })
            .await
            .expect("create conversation");
        service
            .append_message(AppendAiChatMessageRequest {
                conversation_id: conversation.id.clone(),
                role: AiChatRole::User,
                content: "讨论中文异步任务以及流式通道".into(),
            })
            .await
            .expect("append message");

        let chinese = service
            .search_conversations(SearchAiChatConversationsRequest {
                query: "中文异".into(),
                limit: 200,
            })
            .await
            .expect("search trigram");
        assert_eq!(chinese[0].id, conversation.id);
        let short = service
            .search_conversations(SearchAiChatConversationsRequest {
                query: "异步".into(),
                limit: 200,
            })
            .await
            .expect("search short query");
        assert_eq!(short[0].id, conversation.id);

        service
            .update_conversation(
                &conversation.id,
                Some("百分比%_标题".into()),
                None,
                None,
                None,
            )
            .await
            .expect("rename conversation");
        let escaped = service
            .search_conversations(SearchAiChatConversationsRequest {
                query: "%_".into(),
                limit: 200,
            })
            .await
            .expect("search escaped like pattern");
        assert_eq!(escaped[0].id, conversation.id);

        let assistant = service
            .insert_message(&conversation.id, AiChatRole::Assistant, "", "streaming")
            .await
            .expect("insert assistant");
        service
            .checkpoint_assistant(&assistant.id, "检查点更新可被搜索")
            .await
            .expect("checkpoint assistant");
        assert_eq!(
            service
                .search_conversations(SearchAiChatConversationsRequest {
                    query: "检查点".into(),
                    limit: 200,
                })
                .await
                .expect("search checkpoint")[0]
                .id,
            conversation.id
        );

        let long = format!("{}索引范围外标记", "a".repeat(32_768));
        service
            .append_message(AppendAiChatMessageRequest {
                conversation_id: conversation.id.clone(),
                role: AiChatRole::User,
                content: long,
            })
            .await
            .expect("append long message");
        assert!(
            service
                .search_conversations(SearchAiChatConversationsRequest {
                    query: "范围外标".into(),
                    limit: 200,
                })
                .await
                .expect("search beyond prefix")
                .is_empty()
        );

        service
            .delete_conversation(&conversation.id)
            .await
            .expect("delete conversation");
        assert!(
            service
                .search_conversations(SearchAiChatConversationsRequest {
                    query: "中文异".into(),
                    limit: 200,
                })
                .await
                .expect("search after delete")
                .is_empty()
        );
    }
}
