use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureListenRequest {
    pub ip: String,
    pub port: u16,
    #[serde(default)]
    pub system_proxy: bool,
}
#[derive(Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    pub running: bool,
    pub paused: bool,
    pub system_proxy: bool,
    pub error: Option<String>,
    pub address: String,
    pub count: u32,
    pub evicted: u32,
    pub revision: u32,
}
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureNotice {
    pub session_id: String,
    pub sequence: u32,
    pub status: CaptureStatus,
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureHeader {
    pub name: String,
    pub value: String,
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureSummary {
    pub collection_source: Option<CollectionCaptureSource>,
    pub id: u32,
    pub method: String,
    pub url: String,
    pub protocol: String,
    pub status: Option<u16>,
    pub state: String,
    pub server_address: String,
    pub application: Option<String>,
    pub duration_ms: u32,
    pub size: u32,
    pub content_type: String,
    pub started_at: String,
    pub favorite: bool,
    pub highlight: CaptureHighlight,
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureRecord {
    pub summary: CaptureSummary,
    pub request_protocol: String,
    pub request_headers: Vec<CaptureHeader>,
    pub response_headers: Vec<CaptureHeader>,
    pub request_body: String,
    pub response_body: String,
    pub request_truncated: bool,
    pub response_truncated: bool,
    pub request_binary: bool,
    pub response_binary: bool,
    pub error: Option<String>,
}
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureCertificateStatus {
    pub available: bool,
    pub installed: bool,
    pub fingerprint: String,
    pub subject: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CaptureHighlight {
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Cyan,
    Purple,
}
#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum CaptureMutation {
    Favorite(bool),
    Highlight(CaptureHighlight),
    Delete,
}
#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureMutationRequest {
    pub ids: Vec<u32>,
    pub action: CaptureMutation,
}

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureReplayOptions {
    pub times: u16,
    pub delay_ms: u32,
    pub interval_ms: u32,
}

/// Only the backend can attach a source, through the registered local socket.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionCaptureSource {
    pub execution_id: String,
    pub node_id: String,
}

#[cfg(test)]
mod color_tests {
    use super::CaptureHighlight;

    #[test]
    fn highlight_colors_round_trip_and_preserve_legacy_values() {
        for name in [
            "none", "blue", "cyan", "green", "purple", "red", "orange", "yellow",
        ] {
            let value = serde_json::Value::String(name.into());
            let color: CaptureHighlight = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(color).unwrap(), value);
        }
        assert!(serde_json::from_str::<CaptureHighlight>("\"invalid\"").is_err());
    }
}
