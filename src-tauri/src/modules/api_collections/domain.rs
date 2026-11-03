use serde::{Deserialize, Serialize};
use specta::Type;

use super::body::{CollectionHttpConfiguration, StoredHttpConfiguration};
use super::configuration::{CollectionConfiguration, StoredConfiguration, validate_configuration};
use super::protocol::CollectionHttpMethod;
use crate::error::{AppErrorDto, AppResult};

pub const MAX_COLLECTIONS: i64 = 100;
pub const MAX_NODES: i64 = 10_000;
pub const MAX_DEPTH: usize = 32;
pub const MAX_PAGE: u16 = 200;

pub fn error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("collection.{code}"), message)
}

pub fn validate_id(id: &str) -> AppResult<()> {
    if id.len() != 36 || uuid::Uuid::parse_str(id).is_err() {
        return Err(error("invalid_id", "集合节点标识无效"));
    }
    Ok(())
}

pub fn validate_name(name: &str) -> AppResult<()> {
    if name.len() > 512
        || name.trim() != name
        || name.is_empty()
        || name.chars().count() > 128
        || name.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_name",
            "名称须为 1–128 个字符，不能包含首尾空白或控制字符",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionNodeKind {
    Collection,
    Folder,
    Http,
    Websocket,
}

impl CollectionNodeKind {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Collection => "collection",
            Self::Folder => "folder",
            Self::Http => "http",
            Self::Websocket => "websocket",
        }
    }
    pub fn is_container(self) -> bool {
        matches!(self, Self::Collection | Self::Folder)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionNode {
    pub id: String,
    pub collection_id: String,
    pub parent_id: Option<String>,
    pub kind: CollectionNodeKind,
    pub name: String,
    pub method: Option<CollectionHttpMethod>,
    pub position: u32,
    pub revision: u32,
    pub child_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionNodePage {
    pub items: Vec<CollectionNode>,
    pub total: u32,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListCollectionNodesRequest {
    pub parent_id: Option<String>,
    pub offset: u32,
    pub limit: u16,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCollectionNodeRequest {
    /// Caller-generated UUID also makes repeated creation idempotent.
    pub id: String,
    pub parent_id: Option<String>,
    pub kind: CollectionNodeKind,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionDefinition {
    pub node: CollectionNode,
    pub ancestors: Vec<CollectionNode>,
    pub method: CollectionHttpMethod,
    pub url: String,
    pub configuration: CollectionConfiguration,
    pub http: Option<CollectionHttpConfiguration>,
    #[serde(default)]
    pub websocket: Option<super::websocket::CollectionWsConfiguration>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveCollectionDefinitionRequest {
    pub node_id: String,
    pub expected_revision: u32,
    pub name: String,
    pub method: CollectionHttpMethod,
    pub url: String,
    pub configuration: CollectionConfiguration,
    #[serde(default)]
    pub http: Option<CollectionHttpConfiguration>,
    #[serde(default)]
    pub websocket: Option<super::websocket::CollectionWsConfiguration>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefinitionPayload {
    pub method: CollectionHttpMethod,
    pub url: String,
    #[serde(default)]
    pub configuration: Option<StoredConfiguration>,
    #[serde(default)]
    pub http: Option<StoredHttpConfiguration>,
    #[serde(default)]
    pub websocket: Option<super::websocket::StoredWsConfiguration>,
}

impl Default for DefinitionPayload {
    fn default() -> Self {
        Self {
            method: CollectionHttpMethod::Get,
            url: String::new(),
            configuration: None,
            http: None,
            websocket: None,
        }
    }
}

pub fn validate_definition(kind: CollectionNodeKind, payload: &DefinitionPayload) -> AppResult<()> {
    if kind.is_container() && !payload.url.is_empty() {
        return Err(error("invalid_definition", "集合和文件夹不支持请求地址"));
    }
    if !payload.url.is_empty() {
        super::environment::validate_template_target(
            &payload.url,
            kind == CollectionNodeKind::Websocket,
        )?;
    }
    if let Some(configuration) = &payload.configuration {
        validate_configuration(kind, &configuration.view())?;
    }
    if let Some(http) = &payload.http {
        if kind != CollectionNodeKind::Http {
            return Err(error("invalid_data", "非 HTTP 节点包含请求体配置"));
        }
        http.validate()?;
    }
    if let Some(ws) = &payload.websocket {
        if kind != CollectionNodeKind::Websocket {
            return Err(error("invalid_data", "非 WebSocket 节点包含消息配置"));
        }
        ws.validate()?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CollectionNavigationAction {
    Rename {
        name: String,
    },
    Copy {
        id: String,
    },
    Delete {
        expected_count: u32,
    },
    Move {
        target_id: String,
        placement: CollectionPlacement,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionPlacement {
    Before,
    After,
    Inside,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutateCollectionNavigationRequest {
    pub mutation_id: String,
    pub node_id: String,
    pub expected_revision: u32,
    pub action: CollectionNavigationAction,
    /// Only open tabs are watched; never return an unbounded descendant list.
    pub watched_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionNavigationResult {
    pub node: Option<CollectionNode>,
    pub previous_revision: u32,
    pub deleted_count: u32,
    pub deleted_tabs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionNodePath {
    pub node: CollectionNode,
    pub ancestors: Vec<CollectionNode>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchCollectionNodesRequest {
    pub query: String,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionSearchPage {
    pub items: Vec<CollectionNodePath>,
    pub next_cursor: Option<String>,
    pub scanned: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionDeletionPreview {
    pub node: CollectionNode,
    pub count: u32,
}
