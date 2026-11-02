use super::{
    http_domain::{CollectionHttpBodyEncoding, CollectionHttpHeader, CollectionHttpState},
    protocol::CollectionHttpMethod,
};
use serde::{Deserialize, Serialize};
use specta::Type;

pub const MAX_HISTORY_PER_COLLECTION: u32 = 1000;
pub const MAX_HISTORY_ENTRIES: u32 = 10_000;
pub const MAX_HISTORY_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_HISTORY_RECORD_BYTES: usize = 1024 * 1024;
pub const MAX_HISTORY_REQUEST_PREVIEW: usize = 64 * 1024;
pub const MAX_HISTORY_RESPONSE_PREVIEW: usize = 256 * 1024;

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListCollectionHistoryRequest {
    pub collection_id: String,
    pub offset: u32,
    pub limit: u16,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHistoryEntry {
    pub id: String,
    pub node_id: Option<String>,
    pub name: String,
    pub method: CollectionHttpMethod,
    pub target: String,
    pub state: CollectionHttpState,
    pub status: Option<u16>,
    pub started_at: String,
    pub duration_ms: u32,
    pub received_bytes: u32,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHistoryPage {
    pub items: Vec<CollectionHistoryEntry>,
    pub total: u32,
    pub next_offset: Option<u32>,
}
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionRequestHistoryEntry {
    pub collection_id: String,
    pub entry: CollectionHistoryEntry,
    pub url: String,
}
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionRequestHistoryPage {
    pub items: Vec<CollectionRequestHistoryEntry>,
    pub total: u32,
    pub next_offset: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHistoryDetail {
    pub entry: CollectionHistoryEntry,
    pub request_url: String,
    pub request_headers: Vec<CollectionHttpHeader>,
    pub request_body: String,
    pub request_truncated: bool,
    pub response_headers: Vec<CollectionHttpHeader>,
    pub response_body: String,
    pub response_encoding: CollectionHttpBodyEncoding,
    pub response_truncated: bool,
    pub failure: Option<String>,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionUrlSuggestion {
    pub url: String,
    pub last_used_at: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StoredHistoryHeader {
    pub name: String,
    pub value: String,
    pub secret: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StoredHistory {
    pub schema_version: u8,
    pub request_url: String,
    pub public_request_url: String,
    pub suggestion_url: Option<String>,
    pub request_headers: Vec<StoredHistoryHeader>,
    pub request_body: String,
    pub request_truncated: bool,
    pub response_headers: Vec<CollectionHttpHeader>,
    pub response_body: String,
    pub response_encoding: CollectionHttpBodyEncoding,
    pub response_truncated: bool,
    pub failure: Option<String>,
}

pub(crate) struct HistoryDraft {
    pub collection_id: String,
    pub node_id: String,
    pub name: String,
    pub payload: StoredHistory,
}

pub(crate) fn body_preview(body: &super::body::StoredRequestBody) -> (String, bool) {
    use super::body::CollectionBodyKind;
    if body.kind == CollectionBodyKind::Json {
        if body.text.json.len() > MAX_HISTORY_REQUEST_PREVIEW {
            return ("[JSON 正文超过历史预览预算]".into(), true);
        }
        if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&body.text.json) {
            fn mask(value: &mut serde_json::Value) {
                match value {
                    serde_json::Value::Object(map) => {
                        for (key, value) in map {
                            if super::configuration::sensitive_key(key) {
                                *value = serde_json::Value::String("<redacted>".into());
                            } else {
                                mask(value);
                            }
                        }
                    }
                    serde_json::Value::Array(items) => {
                        for value in items {
                            mask(value);
                        }
                    }
                    _ => {}
                }
            }
            mask(&mut json);
            return preview_text(
                &serde_json::to_string(&json).unwrap_or_default(),
                MAX_HISTORY_REQUEST_PREVIEW,
            );
        }
    }
    if let Some(text) = body.text.selected(body.kind) {
        return preview_text(text, MAX_HISTORY_REQUEST_PREVIEW + 32768);
    }
    match body.kind {
        CollectionBodyKind::FormData => preview_text(
            &body
                .form_data
                .iter()
                .filter(|row| row.enabled)
                .map(|row| {
                    format!(
                        "{}={}",
                        row.key,
                        if row.secret { "<redacted>" } else { &row.value }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            MAX_HISTORY_REQUEST_PREVIEW + 32768,
        ),
        CollectionBodyKind::File => body
            .file
            .as_ref()
            .map(|file| {
                (
                    format!("文件：{}（{} B）", file.selection.name, file.selection.size),
                    false,
                )
            })
            .unwrap_or_default(),
        _ => (String::new(), false),
    }
}

pub(crate) fn preview_text(value: &str, limit: usize) -> (String, bool) {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), end < value.len())
}
pub(crate) fn public_url(value: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(value) else {
        return "无效地址".into();
    };
    let pairs: Vec<_> = url
        .query_pairs()
        .map(|(key, value)| {
            let value = if super::configuration::sensitive_key(&key) {
                "<redacted>".to_owned()
            } else {
                value.into_owned()
            };
            (key.into_owned(), value)
        })
        .collect();
    if !pairs.is_empty() {
        url.set_query(None);
        url.query_pairs_mut().extend_pairs(pairs);
    }
    url.to_string()
}
