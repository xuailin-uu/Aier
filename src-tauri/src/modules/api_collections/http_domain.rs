use serde::{Deserialize, Serialize};
use specta::Type;

use super::{configuration::CollectionConfiguration, protocol::CollectionHttpMethod};
use crate::error::AppErrorDto;

pub const MAX_HTTP_REQUESTS: usize = 4;
pub const MAX_HTTP_RESULTS: usize = 32;
pub const MAX_HTTP_CACHE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_HTTP_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_HTTP_READ_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_HTTP_HEADERS: usize = 128;
pub const MAX_HTTP_HEADER_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartCollectionHttpRequest {
    pub owner_id: String,
    pub execution_id: String,
    pub node_id: String,
    pub expected_revision: u32,
    pub method: CollectionHttpMethod,
    pub url: String,
    pub configuration: CollectionConfiguration,
    #[serde(default)]
    pub http: Option<super::body::CollectionHttpConfiguration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionHttpState {
    Preparing,
    Sending,
    Receiving,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}

impl CollectionHttpState {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHttpExecution {
    pub execution_id: String,
    pub node_id: String,
    pub method: CollectionHttpMethod,
    pub state: CollectionHttpState,
    pub started_at: String,
    pub version: u32,
    pub status: Option<u16>,
    pub protocol: Option<String>,
    pub received_bytes: u32,
    pub duration_ms: u32,
    pub truncated: bool,
    pub response_available: bool,
    pub error: Option<AppErrorDto>,
    pub warning: Option<AppErrorDto>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHttpNotice {
    pub session_id: String,
    pub sequence: u32,
    pub executions: Vec<CollectionHttpExecution>,
    pub websockets: Vec<super::websocket::CollectionWsSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionHttpBodyEncoding {
    Text,
    Hex,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHttpResponse {
    pub execution: CollectionHttpExecution,
    pub headers: Vec<CollectionHttpHeader>,
    pub body: String,
    pub encoding: CollectionHttpBodyEncoding,
    pub note: Option<String>,
    pub redacted: bool,
    pub script_output: Option<String>,
}
