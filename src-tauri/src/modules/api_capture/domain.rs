use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CapturePage {
    Debug,
    Favorites,
    Collections,
    Settings,
    History,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CaptureHistoryKind {
    Debug,
    Api,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureViewFilters {
    pub search: String,
    pub transport: String,
    pub protocol: String,
    pub content: String,
    pub status: String,
    pub methods: Vec<String>,
    pub statuses: Vec<String>,
    pub servers: Vec<String>,
    pub applications: Vec<String>,
    pub resources: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionViewPosition {
    pub owner_id: String,
    pub observer_id: String,
    pub selected: String,
    pub nodes: Vec<String>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub expanded: Vec<String>,
    #[serde(default)]
    pub sections: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub revisions: std::collections::BTreeMap<String, u32>,
    pub search: String,
    pub socket: Option<CollectionSocketPosition>,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionSocketPosition {
    pub session_id: String,
    pub before: Option<u32>,
    pub selected: u32,
    pub mode: String,
    pub offset: f64,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CaptureHistoryPositionTab {
    Debug {
        id: String,
        name: String,
    },
    Api {
        id: String,
        collection_id: String,
        name: String,
        method: crate::modules::api_collections::protocol::CollectionHttpMethod,
    },
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryRecordPosition {
    pub id: String,
    pub selected: Option<u32>,
    pub search: String,
    pub offset: f64,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureHistoryPosition {
    pub tabs: Vec<CaptureHistoryPositionTab>,
    pub selected: String,
    pub collapsed: Vec<String>,
    pub offset: f64,
    pub record: Option<HistoryRecordPosition>,
}

impl CaptureHistoryPosition {
    fn valid(&self) -> bool {
        // Only tab metadata is handed off, never request bodies, credentials or URLs.
        if !self.offset.is_finite() || self.offset < 0.0 {
            return false;
        }
        let valid_id = |id: &str| uuid::Uuid::parse_str(id).is_ok();
        let mut keys = std::collections::HashSet::new();
        for tab in &self.tabs {
            let key = match tab {
                CaptureHistoryPositionTab::Debug { id, .. } if valid_id(id) => {
                    format!("debug:{id}")
                }
                CaptureHistoryPositionTab::Api {
                    id, collection_id, ..
                } if valid_id(id) && valid_id(collection_id) => format!("api:{id}"),
                _ => return false,
            };
            if !keys.insert(key) {
                return false;
            }
        }
        (if keys.is_empty() {
            self.selected.is_empty()
        } else {
            keys.contains(&self.selected)
        }) && self.record.as_ref().is_none_or(|record| {
            keys.contains(&format!("debug:{}", record.id))
                && record.offset.is_finite()
                && record.offset >= 0.0
        })
    }
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureViewHandoff {
    #[serde(default)]
    pub history: Option<CaptureHistoryPosition>,
    #[serde(default)]
    pub previous: Option<CapturePage>,
    pub collections: Option<CollectionViewPosition>,
    pub page: CapturePage,
    pub history_kind: CaptureHistoryKind,
    pub ip: String,
    pub port: String,
    pub system_proxy: bool,
    pub search_open: bool,
    pub debug_filters: CaptureViewFilters,
    pub favorite_filters: CaptureViewFilters,
    pub selected: Option<u32>,
    pub checked: Vec<u32>,
    pub widths: std::collections::BTreeMap<String, u16>,
    pub offset: f64,
}

impl CaptureViewHandoff {
    pub(crate) fn valid(&self) -> bool {
        let valid_id = |id: &str| uuid::Uuid::parse_str(id).is_ok();
        matches!(
            self.previous,
            None | Some(CapturePage::Debug | CapturePage::Collections | CapturePage::Favorites)
        ) && self
            .history
            .as_ref()
            .is_none_or(CaptureHistoryPosition::valid)
            && self.collections.as_ref().is_none_or(|view| {
                let nodes: std::collections::HashSet<_> = view.nodes.iter().collect();
                valid_id(&view.owner_id)
                    && valid_id(&view.observer_id)
                    && view.nodes.iter().all(|node| valid_id(node))
                    && view.expanded.len() <= 32
                    && view.expanded.iter().all(|id| valid_id(id))
                    && view.sections.iter().all(|(id, name)| {
                        nodes.contains(id)
                            && matches!(
                                name.as_str(),
                                "message"
                                    | "parameters"
                                    | "headers"
                                    | "script"
                                    | "authorization"
                                    | "body"
                                    | "settings"
                            )
                    })
                    && view.revisions.keys().all(|id| nodes.contains(id))
                    && (view.selected.is_empty() || nodes.contains(&view.selected))
                    && view.socket.as_ref().is_none_or(|socket| {
                        valid_id(&socket.session_id)
                            && socket.offset.is_finite()
                            && socket.offset >= 0.0
                            && matches!(socket.mode.as_str(), "text" | "hex" | "base64")
                    })
            })
            && self.offset.is_finite()
            && self.offset >= 0.0
            && (self.ip.is_empty() || self.ip.parse::<std::net::Ipv4Addr>().is_ok())
            && self.widths.iter().all(|(key, width)| {
                matches!(
                    key.as_str(),
                    "id" | "methods"
                        | "url"
                        | "statuses"
                        | "servers"
                        | "applications"
                        | "duration"
                        | "size"
                ) && (48..=1200).contains(width)
            })
    }
}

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

#[cfg(test)]
mod handoff_tests {
    use super::{CaptureHistoryPosition, CaptureViewHandoff};
    use serde_json::json;

    #[test]
    fn collection_handoff_validates_tabs_beyond_the_first_path_batch() {
        let nodes: Vec<_> = (0..65).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let filters = json!({
            "search":"", "transport":"", "protocol":"", "content":"", "status":"",
            "methods":[], "statuses":[], "servers":[], "applications":[], "resources":[]
        });
        let mut view: CaptureViewHandoff = serde_json::from_value(json!({
            "collections":{
                "ownerId":uuid::Uuid::new_v4().to_string(), "observerId":uuid::Uuid::new_v4().to_string(),
                "nodes":nodes, "selected":nodes[64], "search":"",
                "sections":{(nodes[64].clone()):"headers"}, "revisions":{(nodes[64].clone()):1}
            },
            "page":"collections", "historyKind":"debug", "ip":"", "port":"",
            "systemProxy":false, "searchOpen":false, "debugFilters":filters, "favoriteFilters":filters,
            "checked":[], "widths":{}, "offset":0
        }))
        .unwrap();
        assert!(view.valid());
        view.collections.as_mut().unwrap().nodes.pop();
        assert!(!view.valid());
    }

    #[test]
    fn history_handoff_requires_matching_records_and_carries_no_request() {
        let log = uuid::Uuid::new_v4().to_string();
        let group = uuid::Uuid::new_v4().to_string();
        let tab = json!({"kind":"debug","id":log,"name":"调试"});
        let mut value = json!({
            "tabs":[tab, {"kind":"api","id":log,"collectionId":group,"method":"GET","name":"示例"}],
            "collapsed":[], "offset":0, "selected":format!("api:{log}"),
            "record":{"id":log,"selected":1,"search":"filter","offset":5.5}
        });
        let valid = |value: &serde_json::Value| {
            serde_json::from_value::<CaptureHistoryPosition>(value.clone()).is_ok_and(|x| x.valid())
        };
        let tabs = value["tabs"].as_array_mut().unwrap();
        for _ in 0..40 {
            tabs.push(json!({"kind":"debug","id":uuid::Uuid::new_v4().to_string(),"name":"历史"}));
        }
        assert!(valid(&value));
        let mut other = value.clone();
        other["tabs"][1]["url"] = json!("unused");
        assert!(!valid(&other));
        other = value.clone();
        other["record"]["id"] = json!(group);
        assert!(!valid(&other));
        other = value.clone();
        other["selected"] = json!(format!("debug:{group}"));
        assert!(!valid(&other));
        other = value.clone();
        other["tabs"][1] = tab;
        assert!(!valid(&other));
        value["record"]["offset"] = json!(-1);
        assert!(!valid(&value));
    }
}
