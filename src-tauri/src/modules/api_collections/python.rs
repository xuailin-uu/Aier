//! Python editor/environment contract. Executable paths stay backend-owned;
//! the WebView can select only short-lived discovered candidate IDs.
use serde::{Deserialize, Serialize};
use specta::Type;

#[cfg(windows)]
mod discovery;
pub mod environment;
pub(crate) mod execution;
pub(crate) mod process;
pub(crate) mod script_files;
#[cfg(test)]
mod tests;

pub const MAX_ENVIRONMENTS: usize = 64;
pub const MAX_ENVIRONMENT_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_RUNTIME_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPythonCandidate {
    pub id: String,
    pub path: String,
    pub version: Option<String>,
    pub architecture: Option<String>,
    pub usable: bool,
    pub problem: Option<crate::error::AppErrorDto>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionUvStatus {
    pub path: Option<String>,
    pub version: Option<String>,
    pub usable: bool,
    pub problem: Option<crate::error::AppErrorDto>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPythonDiscovery {
    pub candidates: Vec<CollectionPythonCandidate>,
    pub uv: CollectionUvStatus,
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPythonEnvironment {
    pub collection_id: String,
    pub candidate_id: Option<String>,
    pub python_version: String,
    pub uv_version: String,
    pub bytes: u32,
    pub ready: bool,
    pub revision: u32,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareCollectionPythonRequest {
    pub owner_id: String,
    pub node_id: String,
    pub candidate_id: String,
    pub rebuild: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionScriptFileAction {
    Import,
    Export,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionScriptFileRequest {
    pub owner_id: String,
    pub node_id: String,
    pub action: CollectionScriptFileAction,
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionScriptFileResult {
    pub code: Option<String>,
    pub exported: bool,
}

pub const PROBE: &str = r#"import sys, json, struct, ssl, hashlib, urllib.parse
assert sys.implementation.name == 'cpython'
assert sys.flags.isolated and sys.flags.ignore_environment
assert json.loads(json.dumps({'value': '\u4e2d\u6587'}))['value'] == '\u4e2d\u6587'
assert hashlib.sha256(b'abc').hexdigest() == 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
print(json.dumps({'schemaVersion': 1, 'executable': sys.executable, 'version': '.'.join(map(str, sys.version_info[:3])), 'architecture': str(struct.calcsize('P') * 8), 'isolated': sys.flags.isolated == 1, 'environment': sys.prefix != sys.base_prefix}))
"#;
