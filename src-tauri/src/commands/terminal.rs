use tauri::ipc::Channel;
use tauri::{Runtime, State, WebviewWindow};

use crate::app::AppState;
use crate::contracts::{
    AcknowledgeTerminalOutputRequest, ChangeTerminalDirectoryRequest, CommandBlock, EmptyResponse,
    ListSshProcessesRequest, ListTerminalCommandBlocksRequest, RecentTerminalCommand,
    RecordTerminalCommandRequest, ResizeTerminalSessionRequest, SaveTerminalCommandBlockRequest,
    SaveTerminalWorkspaceRequest, ShellProfile, SshProcessInfo, SshSessionMetrics,
    StartTerminalSessionRequest, StartTerminalSessionResponse, StopSshProcessRequest,
    TerminalSessionRequest, TerminalStreamEvent, TerminalWorkspaceSnapshot,
    WriteTerminalInputRequest,
};
use crate::error::AppResult;

#[tauri::command]
#[specta::specta]
pub fn list_terminal_profiles(state: State<'_, AppState>) -> AppResult<Vec<ShellProfile>> {
    Ok(state.terminal.list_profiles())
}

#[tauri::command]
#[specta::specta]
pub async fn restore_terminal_workspace(
    state: State<'_, AppState>,
) -> AppResult<Option<TerminalWorkspaceSnapshot>> {
    state.persistence.restore_workspace().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_terminal_workspace(
    state: State<'_, AppState>,
    request: SaveTerminalWorkspaceRequest,
) -> AppResult<EmptyResponse> {
    state.persistence.save_workspace(&request.snapshot).await?;
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub async fn start_terminal_session<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: StartTerminalSessionRequest,
    on_event: Channel<TerminalStreamEvent>,
) -> AppResult<StartTerminalSessionResponse> {
    if let Some(id) = request.database_connection_id.clone() {
        if window.label() != "main"
            || request.terminal_asset_id.is_some()
            || request.starting_directory.is_some()
        {
            return Err(crate::error::AppErrorDto::new(
                "database.permission_denied",
                "数据库命令行请求不合法",
            ));
        }
        let program = state
            .managed_databases
            .prepare_cli(
                window.label(),
                &id,
                request.database_cli_database.as_deref(),
            )
            .await?;
        let mut request = request;
        request.shell_kind = crate::contracts::ShellKind::Cmd;
        state
            .terminal
            .start_program(request, on_event, program)
            .await
    } else if request.terminal_asset_id.is_some() {
        state
            .terminal_connections
            .start_terminal(request, on_event)
            .await
    } else {
        state.terminal.start(request, on_event).await
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_ssh_session_metrics(
    state: State<'_, AppState>,
    request: TerminalSessionRequest,
) -> AppResult<SshSessionMetrics> {
    state
        .terminal_connections
        .ssh_session_metrics(&request.session_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ssh_processes(
    state: State<'_, AppState>,
    request: ListSshProcessesRequest,
) -> AppResult<Vec<SshProcessInfo>> {
    state.terminal_connections.list_ssh_processes(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn stop_ssh_process(
    state: State<'_, AppState>,
    request: StopSshProcessRequest,
) -> AppResult<EmptyResponse> {
    state.terminal_connections.stop_ssh_process(request).await?;
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub fn write_terminal_input(
    state: State<'_, AppState>,
    request: WriteTerminalInputRequest,
) -> AppResult<EmptyResponse> {
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        state.terminal_connections.write_terminal(request)
    } else {
        state.terminal.write(request)
    }
}

#[tauri::command]
#[specta::specta]
pub fn acknowledge_terminal_output(
    state: State<'_, AppState>,
    request: AcknowledgeTerminalOutputRequest,
) -> AppResult<EmptyResponse> {
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        state
            .terminal_connections
            .acknowledge_terminal_output(request)
    } else {
        state.terminal.acknowledge_output(request)
    }
}

#[tauri::command]
#[specta::specta]
pub fn resize_terminal_session(
    state: State<'_, AppState>,
    request: ResizeTerminalSessionRequest,
) -> AppResult<EmptyResponse> {
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        state.terminal_connections.resize_terminal(request)
    } else {
        state.terminal.resize(request)
    }
}

#[tauri::command]
#[specta::specta]
pub fn interrupt_terminal_command(
    state: State<'_, AppState>,
    request: TerminalSessionRequest,
) -> AppResult<EmptyResponse> {
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        state.terminal_connections.interrupt_terminal(request)
    } else {
        state.terminal.interrupt(request)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn change_terminal_directory(
    state: State<'_, AppState>,
    request: ChangeTerminalDirectoryRequest,
) -> AppResult<EmptyResponse> {
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        return state
            .terminal_connections
            .change_remote_directory(&request.session_id, &request.entry_ref)
            .await;
    }
    let files = state.files.clone();
    let permit = state
        .blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| crate::error::AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        files.change_terminal_directory(&request.entry_ref, &request.session_id)
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "change directory worker failed");
        crate::error::AppErrorDto::new("file.worker_failed", "无法切换终端目录")
    })??;
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub async fn close_terminal_session(
    state: State<'_, AppState>,
    request: TerminalSessionRequest,
) -> AppResult<EmptyResponse> {
    let session_id = request.session_id.clone();
    state.files.close_session_scopes(&session_id);
    if state
        .terminal_connections
        .owns_terminal_session(&request.session_id)
    {
        state.terminal_connections.close_terminal(request).await
    } else {
        state.terminal.close(request).await
    }
}

#[tauri::command]
#[specta::specta]
pub async fn save_terminal_command_blocks(
    state: State<'_, AppState>,
    request: SaveTerminalCommandBlockRequest,
) -> AppResult<CommandBlock> {
    state.persistence.save_command_block(&request.block).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_terminal_command_blocks(
    state: State<'_, AppState>,
    request: ListTerminalCommandBlocksRequest,
) -> AppResult<Vec<CommandBlock>> {
    state
        .persistence
        .list_command_blocks(&request.pane_id, request.limit)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_recent_terminal_commands(
    state: State<'_, AppState>,
) -> AppResult<Vec<RecentTerminalCommand>> {
    state.persistence.list_recent_commands().await
}

#[tauri::command]
#[specta::specta]
pub async fn record_terminal_command(
    state: State<'_, AppState>,
    request: RecordTerminalCommandRequest,
) -> AppResult<EmptyResponse> {
    state
        .persistence
        .save_recent_command(request.shell_kind, &request.command)
        .await?;
    Ok(EmptyResponse { ok: true })
}
