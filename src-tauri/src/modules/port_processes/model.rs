use std::time::Instant;

use super::domain::{SourceHealthState, SystemSourceKind, TransportProtocol};

#[derive(Debug, Clone)]
pub struct ProcessRecord {
    pub key: String,
    pub source_kind: SystemSourceKind,
    pub source_label: String,
    pub fingerprint: String,
    pub pid: Option<u32>,
    pub parent_pid: Option<u32>,
    pub container_id: Option<String>,
    pub name: String,
    pub command: Option<String>,
    pub executable_path: Option<String>,
    pub application_icon_key: Option<String>,
    pub project_path: Option<String>,
    pub project_path_source: Option<String>,
    pub access_limited: bool,
    pub has_top_level_window: bool,
}

#[derive(Debug, Clone)]
pub struct ListenerRecord {
    pub owner_key: String,
    pub protocol: TransportProtocol,
    pub port: u16,
    pub bind_address: String,
    pub forwarded: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SourceCollection {
    pub processes: Vec<ProcessRecord>,
    pub listeners: Vec<ListenerRecord>,
    pub application_icons: std::collections::HashMap<String, String>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct CachedSource {
    pub kind: SystemSourceKind,
    pub label: String,
    pub collection: SourceCollection,
    pub state: SourceHealthState,
    pub captured_at: Option<String>,
    pub captured_instant: Option<Instant>,
    pub attempted_instant: Option<Instant>,
    pub message: Option<String>,
}

impl CachedSource {
    pub fn empty(kind: SystemSourceKind, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            collection: SourceCollection::default(),
            state: SourceHealthState::Unavailable,
            captured_at: None,
            captured_instant: None,
            attempted_instant: None,
            message: Some("尚未采集".to_string()),
        }
    }
}
