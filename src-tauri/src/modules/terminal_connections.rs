mod service;
pub use service::{
    RemoteProjectBinding, RemoteProjectCommand, RemoteProjectCommandResult,
    RemoteProjectConnection, RemoteProjectDirectoriesRequest, RemoteProjectDirectoryListing,
    TerminalConnectionService, TerminalEntryControlRequest, TerminalEntryProgress,
    TerminalEntryTransferRequest, TerminalEntryTransferResult, TerminalTransferSnapshot,
};

use super::terminal_assets::TerminalAssetInput;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::Arc;
use zeroize::Zeroizing;

pub enum PreparedAuthentication {
    None,
    Password(Zeroizing<String>),
    PrivateKey(Arc<russh::keys::PrivateKey>),
}

pub struct PreparedSshAsset {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub host_key_fingerprint: String,
    pub authentication: PreparedAuthentication,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestTerminalConnectionRequest {
    pub owner_id: String,
    pub input: TerminalAssetInput,
    pub password: Option<String>,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeTerminalAssetLatenciesRequest {
    pub owner_id: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAssetLatency {
    pub asset_id: String,
    pub latency_ms: Option<u32>,
}

#[derive(Serialize, Type)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConnectionTestResult {
    Connected {
        elapsed_ms: u32,
        fingerprint: Option<String>,
    },
    HostVerificationRequired {
        fingerprint: String,
    },
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrivateKeyMutation {
    pub expected_revision: u32,
    pub operation: String,
    pub id: Option<String>,
    pub name: String,
    pub file_token: Option<String>,
    pub passphrase: Option<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SelectedPrivateKeyFile {
    pub token: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum TerminalTransferProtocol {
    Xmodem,
    Xmodem1K,
    Ymodem,
}
