use super::ai_chat::ensure_project_browser_window;
use crate::{
    app::AppState,
    contracts::FilePreview,
    error::AppResult,
    modules::ai::agent::{AgentArtifacts, AgentDiffPage, AgentDiffText, AgentOutputRef},
};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_tool_output_page<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    reference: AgentOutputRef,
    page: u32,
) -> AppResult<String> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(
            &reference.conversation_id,
            &reference.message_id,
            &reference.call_id,
        )
        .await?
        .tool_output_page(&reference, page)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_diff_files<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    offset: u32,
) -> AppResult<AgentDiffPage> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_diff_files(conversation_id, message_id, call_id, offset)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_diff_text<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<Option<AgentDiffText>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_diff_text(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_diff_preview<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<Option<FilePreview>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_diff_preview(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_artifact_bytes<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<String> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_artifact_bytes(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_artifacts<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
) -> AppResult<AgentArtifacts> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_artifacts(conversation_id, message_id, call_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_image<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
) -> AppResult<Option<FilePreview>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .evidence_host(&conversation_id, &message_id, &call_id)
        .await?
        .agent_image(conversation_id, message_id, call_id)
        .await
}
