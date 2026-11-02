use super::domain::CaptureRecord;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureHistorySettings {
    pub retention_days: u16,
}
impl Default for CaptureHistorySettings {
    fn default() -> Self {
        Self { retention_days: 7 }
    }
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureHistoryEntry {
    pub id: String,
    pub name: String,
    pub started_at: String,
    pub count: u32,
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureHistorySession {
    pub entry: CaptureHistoryEntry,
    pub records: Vec<CaptureRecord>,
}
#[derive(Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum CaptureHistoryMutation {
    Rename { id: String, name: String },
    Delete { ids: Vec<String> },
}
