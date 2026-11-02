//! WebSocket definitions and wire budgets. Stored paths never cross IPC.
use super::{
    body::{CollectionBodyFile, StoredBodyFile},
    configuration::{CollectionConfiguration, MAX_VALUE_BYTES},
    domain::{error, validate_id},
    http_domain::CollectionHttpHeader,
};
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;

pub const MAX_WS_SESSIONS: usize = 4;
pub const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
pub const MAX_WS_DRAFT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WS_MESSAGES: usize = 500;
pub const MAX_WS_RING_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_WS_QUEUE_ITEMS: usize = 16;
pub const MAX_WS_QUEUE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionWsFormat {
    #[default]
    Text,
    Json,
    Xml,
    BinaryBase64,
    BinaryHex,
    BinaryFile,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionWsText {
    pub text: String,
    pub json: String,
    pub xml: String,
    pub binary_base64: String,
    pub binary_hex: String,
}
impl CollectionWsText {
    pub fn selected(&self, kind: CollectionWsFormat) -> &str {
        match kind {
            CollectionWsFormat::Text => &self.text,
            CollectionWsFormat::Json => &self.json,
            CollectionWsFormat::Xml => &self.xml,
            CollectionWsFormat::BinaryBase64 => &self.binary_base64,
            CollectionWsFormat::BinaryHex => &self.binary_hex,
            CollectionWsFormat::BinaryFile => "",
        }
    }
    fn bytes(&self) -> usize {
        [
            &self.text,
            &self.json,
            &self.xml,
            &self.binary_base64,
            &self.binary_hex,
        ]
        .iter()
        .map(|value| value.len())
        .sum()
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionWsMessageDraft {
    pub format: CollectionWsFormat,
    pub text: CollectionWsText,
    pub file: Option<CollectionBodyFile>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionWsConfiguration {
    pub follow_debug: bool,
    pub message: CollectionWsMessageDraft,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredWsConfiguration {
    pub follow_debug: bool,
    pub format: CollectionWsFormat,
    pub text: CollectionWsText,
    pub file: Option<StoredBodyFile>,
}
impl StoredWsConfiguration {
    pub fn view(&self) -> CollectionWsConfiguration {
        CollectionWsConfiguration {
            follow_debug: self.follow_debug,
            message: CollectionWsMessageDraft {
                format: self.format,
                text: self.text.clone(),
                file: self.file.as_ref().map(|file| file.selection.clone()),
            },
        }
    }
    pub fn validate(&self) -> AppResult<()> {
        validate_configuration(&self.view())
    }
}
pub fn validate_configuration(value: &CollectionWsConfiguration) -> AppResult<()> {
    if value.message.text.bytes() > MAX_WS_DRAFT_BYTES {
        return Err(error(
            "ws_draft_limit",
            "WebSocket 各格式草稿合计最多 2 MiB",
        ));
    }
    if let Some(file) = &value.message.file {
        validate_id(&file.id)?;
        if file.name.is_empty()
            || file.name.len() > 512
            || file.size as usize > MAX_WS_MESSAGE_BYTES
        {
            return Err(error("ws_file_limit", "WebSocket 文件消息最多 1 MiB"));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartCollectionWsRequest {
    pub owner_id: String,
    pub session_id: String,
    pub node_id: String,
    pub expected_revision: u32,
    pub url: String,
    pub configuration: CollectionConfiguration,
    pub follow_debug: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionWsState {
    Connecting,
    Connected,
    Closing,
    Disconnected,
    Failed,
}
impl CollectionWsState {
    pub fn active(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected | Self::Closing)
    }
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsSession {
    pub session_id: String,
    pub node_id: String,
    pub state: CollectionWsState,
    pub version: u32,
    pub started_at: String,
    pub duration_ms: u32,
    pub sent_messages: u32,
    pub received_messages: u32,
    pub retained_messages: u32,
    pub dropped_messages: u32,
    pub retained_bytes: u32,
    pub error: Option<AppErrorDto>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionWsDirection {
    Sent,
    Received,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionWsFrame {
    Text,
    Binary,
    Ping,
    Pong,
    Close,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsMessage {
    pub sequence: u32,
    pub direction: CollectionWsDirection,
    pub frame: CollectionWsFrame,
    pub timestamp: String,
    pub bytes: u32,
    pub preview: String,
    pub redacted: bool,
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendCollectionWsRequest {
    pub owner_id: String,
    pub session_id: String,
    pub message_id: String,
    pub message: CollectionWsOutgoing,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionWsOutgoing {
    pub format: CollectionWsFormat,
    pub content: String,
    pub file: Option<CollectionBodyFile>,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionWsContentFormat {
    Text,
    Hex,
    Base64,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetCollectionWsContentRequest {
    pub owner_id: String,
    pub session_id: String,
    pub sequence: u32,
    pub format: CollectionWsContentFormat,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsSendReceipt {
    pub message_id: String,
    pub accepted: bool,
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListCollectionWsMessagesRequest {
    pub owner_id: String,
    pub session_id: String,
    pub before_sequence: Option<u32>,
    pub limit: u16,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsMessagePage {
    pub items: Vec<CollectionWsMessage>,
    pub next_before: Option<u32>,
    pub retained: u32,
    pub dropped: u32,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsMessageContent {
    pub message: CollectionWsMessage,
    pub text: Option<String>,
    pub hex: Option<String>,
    pub base64: Option<String>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWsHandshake {
    pub headers: Vec<CollectionHttpHeader>,
    pub script_output: Option<String>,
}

pub(super) fn managed_header(name: &str) -> bool {
    super::http_body::managed_header(name)
        || name.eq_ignore_ascii_case("connection")
        || [
            "sec-websocket-key",
            "sec-websocket-version",
            "sec-websocket-accept",
            "sec-websocket-extensions",
        ]
        .iter()
        .any(|key| name.eq_ignore_ascii_case(key))
}

pub(super) fn validate_handshake_rows(configuration: &CollectionConfiguration) -> AppResult<()> {
    for row in configuration
        .headers
        .iter()
        .filter(|row| row.enabled && !row.key.is_empty())
    {
        if managed_header(&row.key) {
            return Err(error(
                "ws_managed_header",
                "WebSocket 的连接、升级和握手标识由客户端生成",
            ));
        }
        if row.value.len() > MAX_VALUE_BYTES {
            return Err(error("invalid_header", "请求头值超过上限"));
        }
    }
    Ok(())
}
