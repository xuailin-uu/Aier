use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentScope {
    WindowsUser,
    WindowsSystem,
    Wsl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentSourceState {
    Available,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentValueKind {
    String,
    ExpandableString,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSource {
    pub scope: EnvironmentScope,
    pub label: String,
    pub distribution: Option<String>,
    pub state: EnvironmentSourceState,
    pub message: Option<String>,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentVariableRow {
    pub row_id: String,
    pub scope: EnvironmentScope,
    pub source_label: String,
    pub distribution: Option<String>,
    pub name: String,
    pub value: String,
    pub value_kind: EnvironmentValueKind,
    pub is_path: bool,
    pub redacted: bool,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentVariableSnapshot {
    pub captured_at: String,
    pub truncated: bool,
    pub restore_available: bool,
    pub restore_label: Option<String>,
    pub sources: Vec<EnvironmentSource>,
    pub rows: Vec<EnvironmentVariableRow>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveEnvironmentVariableRequest {
    pub scope: EnvironmentScope,
    pub distribution: Option<String>,
    pub original_name: Option<String>,
    pub expected_value: Option<String>,
    pub name: String,
    pub value: String,
    pub value_kind: EnvironmentValueKind,
    pub path_entries: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteEnvironmentVariableRequest {
    pub scope: EnvironmentScope,
    pub distribution: Option<String>,
    pub name: String,
    pub expected_value: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenEnvironmentDirectoryRequest {
    pub scope: EnvironmentScope,
    pub distribution: Option<String>,
    pub variable_name: String,
    pub path: String,
}
