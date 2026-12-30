use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use tauri::State;
use tauri::ipc::Channel;
use tokio::sync::Semaphore;

use crate::app::AppState;
use crate::contracts::{
    CalculateDirectorySizeRequest, CreateEntryRequest, DirectoryEntry, DirectoryListing,
    DirectoryLocation, DirectoryScope, DirectorySize, EmptyResponse, EntryRefsRequest,
    FileMutationResult, FileOperationEvent, FileOperationKind, FileOperationPayload,
    FileOperationResponse, FileRecoveryEntry, FormatEntryForTerminalRequest, FormattedTerminalPath,
    ListDirectoryEntriesRequest, OpenDirectoryScopeRequest, ReadTextFileRequest,
    RemoteArchiveRequest, RemoteCreateEntryRequest, RemoteDirectoryRequest,
    RemoteEntryOperationRequest, RemoteFileOperationResult, RemoteReadTextFileRequest,
    RemoteRenameEntryRequest, RemoteSaveTextFileRequest, RemoteTransferEntryRequest,
    RemoteUploadRequest, RenameEntryRequest, ResolveDirectoryPathRequest,
    ResolveRemoteDirectoryPathRequest, RestoreTrashedEntryRequest, RevealEntryRequest,
    SaveTextFileRequest, SaveTextFileResponse, TextFileContent, TransferEntriesRequest,
};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::terminal_connections::{
    TerminalEntryControlRequest, TerminalEntryProgress, TerminalEntryTransferRequest,
    TerminalEntryTransferResult, TerminalTransferSnapshot,
};
use crate::tasks::TaskState;

async fn blocking<T, F>(slots: Arc<Semaphore>, message: &'static str, operation: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        operation()
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "file operation worker failed");
        AppErrorDto::new("file.worker_failed", message)
    })?
}

#[tauri::command]
#[specta::specta]
pub async fn open_directory_scope(
    state: State<'_, AppState>,
    request: OpenDirectoryScopeRequest,
) -> AppResult<DirectoryScope> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法打开目录范围",
        move || service.open_scope(&request.session_id),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn open_remote_directory_scope(
    state: State<'_, AppState>,
    request: OpenDirectoryScopeRequest,
) -> AppResult<DirectoryScope> {
    state
        .terminal_connections
        .open_remote_directory_scope(&request.session_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_directory_page<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: crate::contracts::DirectoryPageRequest,
) -> AppResult<crate::contracts::DirectoryPage> {
    if window.label() != "main" {
        return Err(AppErrorDto::new("app.owner_mismatch", "仅主窗口可读取目录"));
    }
    let service = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法读取目录分页",
        move || service.directory_page(request),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_directory_entries(
    state: State<'_, AppState>,
    request: ListDirectoryEntriesRequest,
) -> AppResult<DirectoryListing> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法读取目录",
        move || service.list_entries(&request.directory_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_remote_directory_entries<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: RemoteDirectoryRequest,
) -> AppResult<DirectoryListing> {
    if request.accelerated && window.label() != "main" {
        return Err(AppErrorDto::new(
            "app.owner_mismatch",
            "仅主窗口可启用高速目录",
        ));
    }
    state
        .terminal_connections
        .list_remote_directory(&request.session_id, &request.path, request.accelerated)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_directory_path(
    state: State<'_, AppState>,
    request: ResolveDirectoryPathRequest,
) -> AppResult<DirectoryLocation> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法打开目录",
        move || service.resolve_directory_path(&request.directory_ref, &request.path),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_remote_directory_path(
    state: State<'_, AppState>,
    request: ResolveRemoteDirectoryPathRequest,
) -> AppResult<DirectoryLocation> {
    state
        .terminal_connections
        .resolve_remote_directory(&request.session_id, &request.directory_ref, &request.path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn download_remote_entry(
    state: State<'_, AppState>,
    request: RemoteEntryOperationRequest,
) -> AppResult<Option<RemoteFileOperationResult>> {
    state
        .terminal_connections
        .download_remote_entry(request, false)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn upload_remote_files(
    state: State<'_, AppState>,
    request: RemoteUploadRequest,
) -> AppResult<Option<RemoteFileOperationResult>> {
    state
        .terminal_connections
        .upload_remote_entries(request, false, false)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn upload_remote_directory(
    state: State<'_, AppState>,
    request: RemoteUploadRequest,
) -> AppResult<Option<RemoteFileOperationResult>> {
    state
        .terminal_connections
        .upload_remote_entries(request, true, false)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn scp_download_remote_entry(
    state: State<'_, AppState>,
    request: RemoteEntryOperationRequest,
) -> AppResult<Option<RemoteFileOperationResult>> {
    state
        .terminal_connections
        .download_remote_entry(request, true)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn scp_upload_remote_file(
    state: State<'_, AppState>,
    request: RemoteUploadRequest,
) -> AppResult<Option<RemoteFileOperationResult>> {
    state
        .terminal_connections
        .upload_remote_entries(request, false, true)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn compress_remote_entry(
    state: State<'_, AppState>,
    request: RemoteArchiveRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .archive_remote_entry(request, false)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn extract_remote_archive(
    state: State<'_, AppState>,
    request: RemoteArchiveRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .archive_remote_entry(request, true)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_remote_entry(
    state: State<'_, AppState>,
    request: RemoteCreateEntryRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .create_remote_entry(request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn rename_remote_entry(
    state: State<'_, AppState>,
    request: RemoteRenameEntryRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .rename_remote_entry(request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_remote_entry(
    state: State<'_, AppState>,
    request: RemoteEntryOperationRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .delete_remote_entry(request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn copy_remote_entry(
    state: State<'_, AppState>,
    request: RemoteTransferEntryRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .transfer_remote_entry(request, false)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn move_remote_entry(
    state: State<'_, AppState>,
    request: RemoteTransferEntryRequest,
) -> AppResult<RemoteFileOperationResult> {
    state
        .terminal_connections
        .transfer_remote_entry(request, true)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_remote_text_file(
    state: State<'_, AppState>,
    request: RemoteReadTextFileRequest,
) -> AppResult<TextFileContent> {
    state
        .terminal_connections
        .read_remote_text_file(request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_remote_text_file(
    state: State<'_, AppState>,
    request: RemoteSaveTextFileRequest,
) -> AppResult<SaveTextFileResponse> {
    state
        .terminal_connections
        .save_remote_text_file(request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn calculate_directory_size(
    state: State<'_, AppState>,
    request: CalculateDirectorySizeRequest,
) -> AppResult<DirectorySize> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法统计文件夹大小",
        move || service.calculate_directory_size(&request.entry_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_text_file(
    state: State<'_, AppState>,
    request: ReadTextFileRequest,
) -> AppResult<TextFileContent> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法读取文本文件",
        move || service.read_text_file(&request.entry_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_text_file(
    state: State<'_, AppState>,
    request: SaveTextFileRequest,
) -> AppResult<SaveTextFileResponse> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法保存文本文件",
        move || service.save_text_file(request),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_file(
    state: State<'_, AppState>,
    request: CreateEntryRequest,
) -> AppResult<DirectoryEntry> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法新建文件",
        move || service.create_file(&request.parent_ref, &request.name),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_directory(
    state: State<'_, AppState>,
    request: CreateEntryRequest,
) -> AppResult<DirectoryEntry> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法新建目录",
        move || service.create_directory(&request.parent_ref, &request.name),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn rename_entry(
    state: State<'_, AppState>,
    request: RenameEntryRequest,
) -> AppResult<DirectoryEntry> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法重命名项目",
        move || service.rename(&request.entry_ref, &request.new_name),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn copy_entries(
    state: State<'_, AppState>,
    request: TransferEntriesRequest,
    on_event: Channel<FileOperationEvent>,
) -> AppResult<FileOperationResponse> {
    run_transfer(state, request, FileOperationKind::Copy, on_event).await
}

#[tauri::command]
#[specta::specta]
pub async fn move_entries(
    state: State<'_, AppState>,
    request: TransferEntriesRequest,
    on_event: Channel<FileOperationEvent>,
) -> AppResult<FileOperationResponse> {
    run_transfer(state, request, FileOperationKind::Move, on_event).await
}

#[tauri::command]
#[specta::specta]
pub async fn trash_entries(
    state: State<'_, AppState>,
    request: EntryRefsRequest,
) -> AppResult<FileMutationResult> {
    let service = state.files.clone();
    let result = blocking(
        Arc::clone(&state.blocking_slots),
        "无法删除项目",
        move || service.trash(&request.entry_refs),
    )
    .await?;
    for recovery_id in &result.recovery_ids {
        if let Some(record) = state.files.recovery_record(recovery_id)
            && let Err(error) = state.persistence.save_file_recovery(&record).await
        {
            tracing::warn!(error_code = %error.code, request_id = %error.request_id, "failed to persist file recovery record");
        }
    }
    Ok(result)
}

#[tauri::command]
#[specta::specta]
pub async fn restore_trashed_entry(
    state: State<'_, AppState>,
    request: RestoreTrashedEntryRequest,
    on_event: Channel<FileOperationEvent>,
) -> AppResult<FileOperationResponse> {
    let task = state
        .tasks
        .register(request.recovery_id.clone(), "file-restore");
    state.tasks.set_state(&task.id, TaskState::Running);
    send_file_event(
        &on_event,
        &task.id,
        FileOperationKind::Restore,
        1,
        FileOperationPayload::Started { total_entries: 1 },
    );
    let service = state.files.clone();
    let recovery_id = request.recovery_id;
    let operation = if service.has_recovery(&recovery_id) {
        let restore_id = recovery_id.clone();
        blocking(
            Arc::clone(&state.blocking_slots),
            "无法恢复项目",
            move || service.restore(&restore_id),
        )
        .await
    } else {
        match state.persistence.load_file_recovery(&recovery_id).await {
            Ok(Some(record)) => {
                blocking(
                    Arc::clone(&state.blocking_slots),
                    "无法恢复项目",
                    move || service.restore_record(record),
                )
                .await
            }
            Ok(None) => Err(AppErrorDto::new(
                "file.recovery_not_found",
                "恢复记录不存在",
            )),
            Err(error) => Err(error),
        }
    };
    let result = match operation {
        Ok(result) => result,
        Err(error) => {
            return finish_file_failure(
                &state,
                &on_event,
                task.id,
                FileOperationKind::Restore,
                1,
                error,
            );
        }
    };
    if let Err(error) = state.persistence.delete_file_recovery(&recovery_id).await {
        tracing::warn!(error_code = %error.code, request_id = %error.request_id, "failed to remove restored recovery record");
    }
    send_file_event(
        &on_event,
        &task.id,
        FileOperationKind::Restore,
        2,
        FileOperationPayload::Completed {
            changed_entries: u32::try_from(result.changed_entries.len()).unwrap_or(u32::MAX),
            skipped: result.skipped,
        },
    );
    state.tasks.set_state(&task.id, TaskState::Completed);
    state.tasks.remove(&task.id);
    Ok(FileOperationResponse {
        task_id: task.id,
        result,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn list_file_recoveries(state: State<'_, AppState>) -> AppResult<Vec<FileRecoveryEntry>> {
    state.persistence.list_file_recoveries().await
}

#[tauri::command]
#[specta::specta]
pub async fn reveal_entry(
    state: State<'_, AppState>,
    request: RevealEntryRequest,
) -> AppResult<EmptyResponse> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法定位项目",
        move || service.reveal(&request.entry_ref, request.open_directory),
    )
    .await?;
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub async fn format_entry_for_terminal(
    state: State<'_, AppState>,
    request: FormatEntryForTerminalRequest,
) -> AppResult<FormattedTerminalPath> {
    let service = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法格式化终端路径",
        move || service.format_for_terminal(&request.entry_ref, &request.session_id),
    )
    .await
}

async fn run_transfer(
    state: State<'_, AppState>,
    request: TransferEntriesRequest,
    operation: FileOperationKind,
    on_event: Channel<FileOperationEvent>,
) -> AppResult<FileOperationResponse> {
    let task = state
        .tasks
        .register(request.target_directory_ref.clone(), "file-transfer");
    state.tasks.set_state(&task.id, TaskState::Running);
    let total_entries = u32::try_from(request.source_refs.len()).unwrap_or(u32::MAX);
    send_file_event(
        &on_event,
        &task.id,
        operation,
        1,
        FileOperationPayload::Started { total_entries },
    );

    let sequence = Arc::new(AtomicU32::new(1));
    let service = state.files.clone();
    let cancellation = task.cancellation.clone();
    let event_task_id = task.id.clone();
    let progress_channel = on_event.clone();
    let progress_sequence = Arc::clone(&sequence);
    let result = blocking(
        Arc::clone(&state.blocking_slots),
        "文件复制或移动失败",
        move || {
            let mut progress = |completed_entries, total_entries| {
                let next = progress_sequence.fetch_add(1, Ordering::AcqRel) + 1;
                send_file_event(
                    &progress_channel,
                    &event_task_id,
                    operation,
                    next,
                    FileOperationPayload::Progress {
                        completed_entries,
                        total_entries,
                    },
                );
            };
            match operation {
                FileOperationKind::Copy => {
                    service.copy_with_progress(request, &cancellation, &mut progress)
                }
                FileOperationKind::Move => {
                    service.move_with_progress(request, &cancellation, &mut progress)
                }
                FileOperationKind::Restore => unreachable!("restore has a dedicated command path"),
            }
        },
    )
    .await;

    match result {
        Ok(result) => {
            let next = sequence.fetch_add(1, Ordering::AcqRel) + 1;
            send_file_event(
                &on_event,
                &task.id,
                operation,
                next,
                FileOperationPayload::Completed {
                    changed_entries: u32::try_from(result.changed_entries.len())
                        .unwrap_or(u32::MAX),
                    skipped: result.skipped,
                },
            );
            state.tasks.set_state(&task.id, TaskState::Completed);
            state.tasks.remove(&task.id);
            Ok(FileOperationResponse {
                task_id: task.id,
                result,
            })
        }
        Err(error) => finish_file_failure(
            &state,
            &on_event,
            task.id,
            operation,
            sequence.load(Ordering::Acquire),
            error,
        ),
    }
}

fn send_file_event(
    channel: &Channel<FileOperationEvent>,
    task_id: &str,
    operation: FileOperationKind,
    sequence: u32,
    payload: FileOperationPayload,
) {
    let _ = channel.send(FileOperationEvent {
        task_id: task_id.to_string(),
        operation,
        sequence,
        payload,
    });
}

fn finish_file_failure<T>(
    state: &State<'_, AppState>,
    channel: &Channel<FileOperationEvent>,
    task_id: String,
    operation: FileOperationKind,
    sequence: u32,
    error: AppErrorDto,
) -> AppResult<T> {
    send_file_event(
        channel,
        &task_id,
        operation,
        sequence.saturating_add(1),
        FileOperationPayload::Failed {
            error: error.clone(),
        },
    );
    state.tasks.set_state(&task_id, TaskState::Failed);
    state.tasks.remove(&task_id);
    Err(error)
}

#[tauri::command]
#[specta::specta]
pub async fn transfer_terminal_entry<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: TerminalEntryTransferRequest,
    on_progress: Channel<TerminalEntryProgress>,
) -> AppResult<TerminalEntryTransferResult> {
    if window.label() != "main" {
        return Err(AppErrorDto::new("app.owner_mismatch", "仅主窗口可传输文件"));
    }
    state
        .terminal_connections
        .transfer_terminal_entry(state.files.clone(), request, on_progress)
        .await
}

#[tauri::command]
#[specta::specta]
pub fn control_terminal_entry<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: TerminalEntryControlRequest,
) -> AppResult<()> {
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "app.owner_mismatch",
            "仅主窗口可控制文件传输",
        ));
    }
    state.terminal_connections.control_terminal_entry(request)
}

#[tauri::command]
#[specta::specta]
pub async fn transfer_terminal_file(
    state: State<'_, AppState>,
    session_id: String,
    protocol: crate::modules::terminal_connections::TerminalTransferProtocol,
    receive: bool,
) -> AppResult<TerminalTransferSnapshot> {
    state
        .terminal_connections
        .transfer_terminal_file(&session_id, protocol, receive)
}

#[tauri::command]
#[specta::specta]
pub fn get_terminal_transfer(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<Option<TerminalTransferSnapshot>> {
    state
        .terminal_connections
        .get_terminal_transfer(&session_id)
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_terminal_transfer(
    state: State<'_, AppState>,
    session_id: String,
    transfer_id: String,
    subscription_id: String,
    on_progress: Channel<TerminalTransferSnapshot>,
) -> AppResult<TerminalTransferSnapshot> {
    state.terminal_connections.subscribe_terminal_transfer(
        &session_id,
        &transfer_id,
        &subscription_id,
        on_progress,
    )
}

#[tauri::command]
#[specta::specta]
pub fn unsubscribe_terminal_transfer(
    state: State<'_, AppState>,
    session_id: String,
    transfer_id: String,
    subscription_id: String,
) -> AppResult<()> {
    state.terminal_connections.unsubscribe_terminal_transfer(
        &session_id,
        &transfer_id,
        &subscription_id,
    )
}

#[tauri::command]
#[specta::specta]
pub fn cancel_terminal_transfer(
    state: State<'_, AppState>,
    session_id: String,
    transfer_id: String,
) -> AppResult<()> {
    state
        .terminal_connections
        .cancel_terminal_transfer(&session_id, &transfer_id)
}
