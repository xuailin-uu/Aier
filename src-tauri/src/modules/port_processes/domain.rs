use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SystemSourceKind {
    Windows,
    Wsl,
    Docker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ServiceCategory {
    Web,
    Database,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProbeState {
    NotApplicable,
    Pending,
    Reachable,
    Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SourceHealthState {
    Available,
    Stale,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum StopMode {
    Graceful,
    Force,
    ForceTree,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListPortProcessesRequest {
    pub force_refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SourceHealth {
    pub kind: SystemSourceKind,
    pub label: String,
    pub state: SourceHealthState,
    pub captured_at: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortProcessSummary {
    pub listening_ports: u32,
    pub development_processes: u32,
    pub reachable_services: u32,
    pub suspected_conflicts: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceProbe {
    pub state: ProbeState,
    pub resolved_url: Option<String>,
    pub status_code: Option<u16>,
    pub latency_ms: Option<u32>,
    pub content_type: Option<String>,
    pub certificate_untrusted: bool,
    pub message: Option<String>,
}

impl ServiceProbe {
    pub fn not_applicable() -> Self {
        Self {
            state: ProbeState::NotApplicable,
            resolved_url: None,
            status_code: None,
            latency_ms: None,
            content_type: None,
            certificate_untrusted: false,
            message: None,
        }
    }

    pub fn pending() -> Self {
        Self {
            state: ProbeState::Pending,
            resolved_url: None,
            status_code: None,
            latency_ms: None,
            content_type: None,
            certificate_untrusted: false,
            message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictOwner {
    pub row_id: String,
    pub process_name: String,
    pub pid: Option<u32>,
    pub source_label: String,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortConflict {
    pub group_id: String,
    pub reason: String,
    pub owners: Vec<ConflictOwner>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessActions {
    pub graceful_supported: bool,
    pub force_supported: bool,
    pub force_tree_supported: bool,
    pub graceful_unavailable_reason: Option<String>,
    pub force_unavailable_reason: Option<String>,
}

/// Rates need a previous sample of the same process. Missing data is not zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessUsage {
    pub read_bytes_per_second: Option<u64>,
    pub write_bytes_per_second: Option<u64>,
    pub gpu_percent: Option<f64>,
    pub network_bytes_per_second: Option<u64>,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub io_bytes_per_second: Option<u64>,
    pub established_tcp: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenProcessLocationRequest {
    pub row_id: String,
    pub process_fingerprint: String,
}

/// A deduplicated, display-only application icon referenced by process rows.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationIcon {
    pub key: String,
    pub data_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortProcessRow {
    pub application_name: Option<String>,
    pub usage: ProcessUsage,
    pub row_id: String,
    pub source_kind: SystemSourceKind,
    pub source_label: String,
    pub process_fingerprint: String,
    pub pid: Option<u32>,
    pub parent_pid: Option<u32>,
    pub container_id: Option<String>,
    pub process_name: String,
    pub command: Option<String>,
    pub executable_path: Option<String>,
    pub application_icon_key: Option<String>,
    pub project_path: Option<String>,
    pub project_path_source: Option<String>,
    pub access_limited: bool,
    pub is_development: bool,
    pub development_marked: bool,
    pub development_evidence: Vec<String>,
    pub port: Option<u16>,
    pub protocol: Option<TransportProtocol>,
    pub bind_addresses: Vec<String>,
    pub related_ports: Vec<u16>,
    pub service_category: ServiceCategory,
    pub service_name: Option<String>,
    pub service_inferred: bool,
    pub local_url: Option<String>,
    pub probe: ServiceProbe,
    pub conflict: Option<PortConflict>,
    pub actions: ProcessActions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortProcessSnapshot {
    pub memory_load_percent: Option<f64>,
    pub tcp_endpoints: std::collections::HashMap<String, Vec<String>>,
    pub revision: u64,
    pub captured_at: String,
    pub sources: Vec<SourceHealth>,
    pub summary: PortProcessSummary,
    pub truncated: bool,
    pub application_icons: Vec<ApplicationIcon>,
    pub rows: Vec<PortProcessRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessStopPreviewRequest {
    pub row_id: String,
    pub mode: StopMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessStopPreview {
    pub row_id: String,
    pub process_fingerprint: String,
    pub mode: StopMode,
    pub process_name: String,
    pub source_label: String,
    pub project_path: Option<String>,
    pub affected_ports: Vec<u16>,
    pub descendant_count: u32,
    pub strategy: String,
    pub warning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StopProcessRequest {
    pub row_id: String,
    pub process_fingerprint: String,
    pub mode: StopMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenLocalServiceRequest {
    pub row_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SetPortDevelopmentMarkerRequest {
    pub port: u16,
    pub marked: bool,
}

/// Changed static records are in snapshot.rows. Order is authoritative for removals.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortProcessChanges {
    pub base: Option<u64>,
    pub order: Vec<String>,
    pub usage: std::collections::HashMap<String, ProcessUsage>,
    pub icon_keys: Vec<String>,
    pub snapshot: PortProcessSnapshot,
}
