use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ShellKind {
    PowerShell7,
    WindowsPowerShell,
    Cmd,
    Bash,
    WslDefault,
}

impl ShellKind {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::PowerShell7 => "powerShell7",
            Self::WindowsPowerShell => "windowsPowerShell",
            Self::Cmd => "cmd",
            Self::Bash => "bash",
            Self::WslDefault => "wslDefault",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellCapabilities {
    pub command_blocks: bool,
    pub cwd_tracking: bool,
    pub exit_code: bool,
    pub bracketed_paste: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellProfile {
    pub id: String,
    pub kind: ShellKind,
    pub display_name: String,
    pub available: bool,
    pub capabilities: ShellCapabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SessionColor {
    None,
    Blue,
    Cyan,
    Green,
    Amber,
    Purple,
    Rose,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSplit {
    pub source_id: String,
    pub pane_id: String,
    pub down: bool,
    pub ratio: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalPaneSnapshot {
    #[serde(default)]
    #[specta(optional)]
    pub local_asset_id: Option<String>,
    pub id: String,
    pub shell_kind: ShellKind,
    pub last_known_cwd: Option<String>,
    #[serde(default)]
    pub terminal_asset_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalTabSnapshot {
    #[serde(default)]
    #[specta(optional)]
    pub splits: Option<Vec<TerminalSplit>>,
    pub id: String,
    pub title: String,
    pub custom_title: bool,
    pub color: SessionColor,
    pub active_pane_id: String,
    pub split_ratio: u16,
    pub panes: Vec<TerminalPaneSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalWorkspaceSnapshot {
    pub schema_version: u32,
    pub active_tab_id: String,
    pub file_tree_width: u16,
    pub tabs: Vec<TerminalTabSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveTerminalWorkspaceRequest {
    pub snapshot: TerminalWorkspaceSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StartTerminalSessionRequest {
    #[serde(default)]
    pub database_connection_id: Option<String>,
    #[serde(default)]
    pub database_cli_database: Option<String>,
    pub pane_id: String,
    pub shell_kind: ShellKind,
    pub starting_directory: Option<String>,
    #[serde(default)]
    pub separate_wsl_prompt: bool,
    #[serde(default)]
    pub terminal_asset_id: Option<String>,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StartTerminalSessionResponse {
    pub session_id: String,
    pub task_id: String,
    pub initial_cwd: Option<String>,
    pub capabilities: ShellCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshSessionMetrics {
    pub username: String,
    pub host: String,
    pub port: u16,
    pub metrics_available: bool,
    pub uptime_seconds: Option<u64>,
    pub system_version: Option<String>,
    pub cpu_cores: Option<u32>,
    pub cpu_usage_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub disk_used_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SshProcessSortBy {
    Cpu,
    Memory,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListSshProcessesRequest {
    pub session_id: String,
    pub sort_by: SshProcessSortBy,
    pub descending: bool,
    pub limit: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshProcessInfo {
    pub pid: u32,
    pub name: String,
    pub cpu_usage_percent: Option<f32>,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StopSshProcessRequest {
    pub session_id: String,
    pub pid: u32,
    pub expected_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WriteTerminalInputRequest {
    pub session_id: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AcknowledgeTerminalOutputRequest {
    pub session_id: String,
    pub char_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResizeTerminalSessionRequest {
    pub session_id: String,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ShellPhase {
    Prompt,
    CommandInput,
    Running,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WindowsPtyBackend {
    Conpty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowsPtyRendererTraits {
    pub backend: WindowsPtyBackend,
    pub build_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalRendererTraits {
    pub windows_pty: Option<WindowsPtyRendererTraits>,
    pub reflow_cursor_line: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TerminalStreamPayload {
    Started {
        cwd: Option<String>,
        renderer_traits: TerminalRendererTraits,
    },
    Output {
        data: String,
    },
    ShellState {
        phase: ShellPhase,
        command: Option<String>,
        cwd: Option<String>,
        exit_code: Option<i32>,
    },
    Exited {
        exit_code: Option<i32>,
    },
    Failed {
        error: crate::error::AppErrorDto,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalStreamEvent {
    pub task_id: String,
    pub session_id: String,
    pub sequence: u32,
    #[serde(flatten)]
    pub payload: TerminalStreamPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CommandBlockState {
    Running,
    Succeeded,
    Failed,
    Interrupted,
    CompletedUnknown,
}

impl CommandBlockState {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::CompletedUnknown => "completedUnknown",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "interrupted" => Some(Self::Interrupted),
            "completedUnknown" => Some(Self::CompletedUnknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CommandBlock {
    pub id: String,
    pub pane_id: String,
    pub sequence: u32,
    pub shell_kind: ShellKind,
    pub state: CommandBlockState,
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub exit_code: Option<i32>,
    pub snapshot: Option<String>,
    pub truncated: bool,
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveTerminalCommandBlockRequest {
    pub block: CommandBlock,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordTerminalCommandRequest {
    pub shell_kind: ShellKind,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListTerminalCommandBlocksRequest {
    pub pane_id: String,
    pub limit: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentTerminalCommand {
    pub id: String,
    pub shell_kind: ShellKind,
    pub command: String,
    pub used_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileProviderKind {
    Windows,
    Wsl,
    Ssh,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenDirectoryScopeRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryScope {
    pub id: String,
    pub root_ref: String,
    pub initial_ref: String,
    pub display_path: String,
    pub provider_kind: FileProviderKind,
    pub synchronized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListDirectoryEntriesRequest {
    pub directory_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolveDirectoryPathRequest {
    pub directory_ref: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDirectoryRequest {
    #[serde(default)]
    pub accelerated: bool,
    pub session_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolveRemoteDirectoryPathRequest {
    pub session_id: String,
    pub directory_ref: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteEntryOperationRequest {
    pub session_id: String,
    pub entry_path: String,
    pub is_directory: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteUploadRequest {
    pub session_id: String,
    pub target_directory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteArchiveRequest {
    pub session_id: String,
    pub entry_path: String,
    pub is_directory: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteCreateEntryRequest {
    pub session_id: String,
    pub target_directory: String,
    pub name: String,
    pub is_directory: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteRenameEntryRequest {
    pub session_id: String,
    pub entry_path: String,
    pub new_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteTransferEntryRequest {
    pub session_id: String,
    pub entry_path: String,
    pub is_directory: bool,
    pub target_directory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteReadTextFileRequest {
    pub session_id: String,
    pub entry_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteSaveTextFileRequest {
    pub session_id: String,
    pub entry_path: String,
    pub content: String,
    pub encoding: TextFileEncoding,
    pub expected_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFileOperationResult {
    pub changed_entries: u32,
    pub output_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryLocation {
    pub directory_ref: String,
    pub display_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CalculateDirectorySizeRequest {
    pub entry_ref: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TextFileEncoding {
    Utf8,
    Utf8Bom,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadTextFileRequest {
    pub entry_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TextFileContent {
    pub content: String,
    pub encoding: TextFileEncoding,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveTextFileRequest {
    pub entry_ref: String,
    pub content: String,
    pub encoding: TextFileEncoding,
    pub expected_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveTextFileResponse {
    pub revision: String,
    pub modified_at: Option<String>,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectorySize {
    pub size_bytes: i64,
    pub skipped_entries: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub created_at: Option<String>,
    pub entry_ref: String,
    pub name: String,
    pub display_path: String,
    pub is_directory: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size_bytes: Option<i64>,
    pub modified_at: Option<String>,
    pub permissions: Option<u32>,
    pub user_id: Option<u32>,
    pub group_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    pub entries: Vec<DirectoryEntry>,
    pub parent: Option<DirectoryLocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileArchiveFormat {
    Zip,
    Rar,
    Tar,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FileEntryAction {
    Extract {
        choose_directory: bool,
    },
    Archive {
        format: FileArchiveFormat,
    },
    OpenTerminal {
        shell: ShellKind,
    },
    DeletePermanently {
        confirmed: bool,
        display_path: String,
        is_directory: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileItemDetails {
    pub type_name: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ChangeFileFavoriteRequest {
    Pin { entry_ref: String },
    Unpin { path: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileDrive {
    pub id: String,
    pub label: String,
    pub display_path: String,
    pub kind: FileLocationKind,
    pub free_bytes: Option<i64>,
    pub total_bytes: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileLocationKind {
    Disk,
    Profile,
    Favorite,
    Wsl,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinItem {
    pub id: String,
    pub name: String,
    pub original_location: String,
    pub deleted_at: Option<String>,
    pub size_bytes: Option<i64>,
    pub is_directory: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RecycleBinAction {
    Restore,
    Purge,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeRecycleBinRequest {
    pub ids: Vec<String>,
    pub action: RecycleBinAction,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct EverythingStatusChanged {
    pub sequence: u64,
    pub status: EverythingStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct CloudDocumentsAutoSynced {
    pub uploaded: u32,
    pub downloaded: u32,
    pub conflicts: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingAvailability {
    Checking,
    NotInstalled,
    ClientStopped,
    Starting,
    DatabaseLoading,
    Ready,
    UnsupportedVersion,
    UnsupportedEdition,
    UntrustedInstallation,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingServiceState {
    NotInstalled,
    Stopped,
    Running,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingTransport {
    None,
    Sdk2,
    Sdk3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EverythingStatus {
    pub availability: EverythingAvailability,
    pub service_state: EverythingServiceState,
    pub transport: EverythingTransport,
    pub version: Option<String>,
    pub can_search: bool,
    pub can_retry: bool,
    pub cleanup_warning: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenFileManagerScopeRequest {
    pub drive_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileSearchEngine {
    Native,
    Everything,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileIndexPhase {
    Queued,
    LoadingSnapshot,
    ReplayingJournal,
    EnumeratingMft,
    Scanning,
    Saving,
    Ready,
    Partial,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileIndexVolumeProgress {
    pub drive_id: String,
    pub phase: FileIndexPhase,
    pub scanned_directories: u64,
    pub estimated_directories: Option<u64>,
    pub rebuilding: bool,
    pub pending_directories: u64,
    pub catalog_directories: u64,
    pub saved_directories: u64,
    pub writing_directories: u64,
    pub save_failed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileIndexStatus {
    pub administrator: bool,
    pub building: bool,
    pub indexed: u64,
    pub skipped: u64,
    pub revision: u64,
    pub warning: Option<String>,
    pub volumes: Vec<FileIndexVolumeProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchRequest {
    pub query: String,
    pub drive_ids: Vec<String>,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default)]
    pub file_type: Option<FileSearchType>,
    pub limit: u16,
    #[serde(default)]
    pub offset: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileSearchType {
    Document,
    Image,
    Audio,
    Video,
    Code,
    Archive,
    Executable,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchResult {
    pub drive_id: String,
    pub name: String,
    pub display_path: String,
    pub parent_path: String,
    pub is_directory: bool,
    pub is_symlink: bool,
    pub size_bytes: Option<i64>,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchResponse {
    pub partial: bool,
    pub request_id: String,
    pub items: Vec<FileSearchResult>,
    pub total_count: u64,
    pub offset: u64,
    pub has_more: bool,
    pub elapsed_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FilePreviewKind {
    Directory,
    Text,
    Webpage,
    OfficeText,
    Spreadsheet,
    Image,
    Pdf,
    Audio,
    Video,
    Unsupported,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadFilePreviewRequest {
    pub entry_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub kind: FilePreviewKind,
    pub mime_type: Option<String>,
    pub text: Option<String>,
    pub data_url: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateEntryRequest {
    pub parent_ref: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RenameEntryRequest {
    pub entry_ref: String,
    pub new_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileConflictStrategy {
    Skip,
    KeepBoth,
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TransferEntriesRequest {
    pub source_refs: Vec<String>,
    pub target_directory_ref: String,
    pub conflict_strategy: FileConflictStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryRefsRequest {
    pub entry_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RestoreTrashedEntryRequest {
    pub recovery_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileRecoveryEntry {
    pub id: String,
    pub provider_kind: FileProviderKind,
    pub display_path: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevealEntryRequest {
    pub entry_ref: String,
    #[serde(default)]
    pub open_directory: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FormatEntryForTerminalRequest {
    pub entry_ref: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeTerminalDirectoryRequest {
    pub entry_ref: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FormattedTerminalPath {
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileMutationResult {
    pub changed_entries: Vec<DirectoryEntry>,
    pub skipped: u32,
    pub recovery_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileOperationKind {
    Copy,
    Move,
    Restore,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FileOperationPayload {
    Started {
        total_entries: u32,
    },
    Progress {
        completed_entries: u32,
        total_entries: u32,
    },
    Completed {
        changed_entries: u32,
        skipped: u32,
    },
    Failed {
        error: crate::error::AppErrorDto,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileOperationEvent {
    pub task_id: String,
    pub operation: FileOperationKind,
    pub sequence: u32,
    #[serde(flatten)]
    pub payload: FileOperationPayload,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileOperationResponse {
    pub task_id: String,
    pub result: FileMutationResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EmptyResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Type)]
#[serde(rename_all = "camelCase")]
pub enum DirectoryOrder {
    NameAsc,
    NameDesc,
    SizeAsc,
    SizeDesc,
    ModifiedAsc,
    ModifiedDesc,
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectoryPageRequest {
    pub directory_ref: String,
    pub sort: DirectoryOrder,
    pub show_hidden: bool,
    pub folders_only: bool,
    pub limit: u16,
    pub cursor: Option<String>,
}
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryPage {
    pub entries: Vec<DirectoryEntry>,
    pub parent: Option<DirectoryLocation>,
    pub next_cursor: Option<String>,
    pub total: u32,
}
