use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::ai::chat::prediction::PredictionRequest;
use crate::modules::ai::chat::*;
use crate::modules::ai::memory::{AiMemoryChange, AiMemoryPage, AiMemoryScope};
use crate::modules::ai::transient_chat::*;
use crate::modules::ai::{AiScheduleChange, AiSchedules};
use crate::modules::terminal_connections::{
    RemoteProjectConnection, RemoteProjectDirectoriesRequest, RemoteProjectDirectoryListing,
};
use tauri::State;
use tauri::ipc::Channel;

#[tauri::command]
#[specta::specta]
pub async fn list_ai_memories(state: State<'_, AppState>, offset: u32, scope: Option<AiMemoryScope>) -> AppResult<AiMemoryPage> {
    state.ai_chat.memory_page(offset, scope).await
}
#[tauri::command]
#[specta::specta]
pub async fn prepare_ai_chat_memory(state: State<'_, AppState>, conversation_id: Option<String>) -> AppResult<()> {
    state.ai_chat.preload_memory(conversation_id.as_deref()).await
}
#[tauri::command]
#[specta::specta]
pub async fn change_ai_memory(
    state: State<'_, AppState>,
    request: AiMemoryChange,
) -> AppResult<()> {
    state.ai_chat.change_memory(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn detach_ai_project_directory(
    state: State<'_, AppState>,
    request: AiChatGroupIdRequest,
) -> AppResult<AiChatGroup> {
    state
        .ai_chat
        .detach_project_directory(&request.group_id)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn set_ai_chat_work_directory<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    clear: bool,
) -> AppResult<AiChatConversation> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "ai.project_forbidden",
            "当前窗口无权选择目录",
        ));
    }
    state
        .ai_chat
        .set_work_directory(&window, &conversation_id, clear)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn pick_ai_agent_scope<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
) -> AppResult<Option<AiChatGroup>> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "ai.project_forbidden",
            "当前窗口无权选择工作目录",
        ));
    }
    state.ai_chat.pick_scope(&window).await
}
#[tauri::command]
#[specta::specta]
pub async fn prepare_ai_chat_project(
    state: State<'_, AppState>,
    request: PrepareAiProjectRequest,
) -> AppResult<AiProjectEntry> {
    state.ai_chat.prepare_project(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn release_ai_chat_project(
    state: State<'_, AppState>,
    view_id: String,
) -> AppResult<EmptyResponse> {
    state.ai_chat.release_project(&view_id).await;
    Ok(EmptyResponse { ok: true })
}
#[tauri::command]
#[specta::specta]
pub async fn pick_ai_project_parent<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    existing: Option<bool>,
) -> AppResult<Option<String>> {
    use crate::error::AppErrorDto;
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "ai.project_forbidden",
            "当前窗口无权选择项目目录",
        ));
    }
    state
        .ai_chat
        .pick_project_parent(&window, existing.unwrap_or(false))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_remote_project_connections(state: State<'_, AppState>) -> AppResult<Vec<RemoteProjectConnection>> {
    state.terminal_connections.remote_project_connections().await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_remote_project_directories(
    state: State<'_, AppState>,
    request: RemoteProjectDirectoriesRequest,
) -> AppResult<RemoteProjectDirectoryListing> {
    state.terminal_connections.remote_project_directories(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_chat_groups(state: State<'_, AppState>) -> AppResult<Vec<AiChatGroup>> {
    state.ai_chat.groups().await
}
#[tauri::command]
#[specta::specta]
pub async fn create_ai_chat_group(
    state: State<'_, AppState>,
    request: CreateAiChatGroupRequest,
) -> AppResult<AiChatGroup> {
    state.ai_chat.create_group(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn rename_ai_chat_group(
    state: State<'_, AppState>,
    request: RenameAiChatGroupRequest,
) -> AppResult<AiChatGroup> {
    state.ai_chat.rename_group(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn delete_ai_chat_group(
    state: State<'_, AppState>,
    request: AiChatGroupIdRequest,
) -> AppResult<EmptyResponse> {
    state.ai_chat.delete_group(&request.group_id).await
}
#[tauri::command]
#[specta::specta]
pub async fn list_ai_chat_conversations(
    state: State<'_, AppState>,
    request: ListAiChatConversationsRequest,
) -> AppResult<AiChatConversationPage> {
    state.ai_chat.conversation_page(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn search_ai_chat_conversations(
    state: State<'_, AppState>,
    request: SearchAiChatConversationsRequest,
) -> AppResult<Vec<AiChatConversation>> {
    state.ai_chat.search_conversations(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn create_ai_chat_conversation(
    state: State<'_, AppState>,
    request: CreateAiChatRequest,
) -> AppResult<AiChatConversation> {
    match request {
        CreateAiChatRequest::Branch(request) => state.ai_chat.branch_conversation(request).await,
        CreateAiChatRequest::Empty(request) => {
            if request.model_config_id.is_some() {
                state
                    .ai
                    .resolve_chat_model(request.model_config_id.as_deref())
                    .await?;
            }
            state.ai_chat.open_empty_conversation(request).await
        }
    }
}
#[tauri::command]
#[specta::specta]
pub async fn rename_ai_chat_conversation(
    state: State<'_, AppState>,
    request: RenameAiChatConversationRequest,
) -> AppResult<AiChatConversation> {
    state
        .ai_chat
        .update_conversation(
            &request.conversation_id,
            Some(request.title),
            None,
            None,
            None,
        )
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn move_ai_chat_conversation(
    state: State<'_, AppState>,
    request: MoveAiChatConversationRequest,
) -> AppResult<AiChatConversation> {
    state
        .ai_chat
        .update_conversation(
            &request.conversation_id,
            None,
            Some(request.group_id),
            None,
            None,
        )
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn set_ai_chat_conversation_pinned(
    state: State<'_, AppState>,
    request: SetAiChatConversationPinnedRequest,
) -> AppResult<AiChatConversation> {
    state
        .ai_chat
        .update_conversation(
            &request.conversation_id,
            None,
            None,
            Some(request.is_pinned),
            None,
        )
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn set_ai_chat_conversation_model(
    state: State<'_, AppState>,
    request: SetAiChatConversationModelRequest,
) -> AppResult<AiChatConversation> {
    if request.model_config_id.is_some() {
        state
            .ai
            .resolve_chat_model(request.model_config_id.as_deref())
            .await?;
    }
    state
        .ai_chat
        .update_conversation(
            &request.conversation_id,
            None,
            None,
            None,
            Some(request.model_config_id),
        )
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn delete_ai_chat_conversation(
    state: State<'_, AppState>,
    request: AiChatConversationIdRequest,
) -> AppResult<EmptyResponse> {
    state
        .ai_chat
        .delete_conversation(&request.conversation_id)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn control_ai_subagent<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    operation: AiSubagentOperation,
) -> AppResult<AiSubagentReply> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "ai.project_forbidden",
            "仅主窗口可管理子智能体",
        ));
    }
    state.ai_chat.subagent_operation(&conversation_id, operation).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_chat_messages(
    state: State<'_, AppState>,
    request: ListAiChatMessagesRequest,
) -> AppResult<AiChatMessagePage> {
    let mut page = state.ai_chat.messages(request).await?;
    for m in &mut page.items {
        for c in &mut m.tool_calls {
            c.project_output(&m.conversation_id, &m.id);
        }
    }
    Ok(page)
}
#[tauri::command]
#[specta::specta]
pub async fn read_ai_tool_output_page(
    state: State<'_, AppState>,
    reference: crate::modules::ai::agent::AgentOutputRef,
    page: u32,
) -> AppResult<String> {
    state.ai_chat.tool_output_page(&reference, page).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_settings_skills<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    group_id: Option<String>,
) -> AppResult<Vec<InstalledSkill>> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "ai.project_forbidden",
            "仅主窗口可查看已安装的技能",
        ));
    }
    state.ai_chat.settings_skills(group_id.as_deref()).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_installed_skills(
    state: State<'_, AppState>,
    conversation_id: String,
) -> AppResult<Vec<InstalledSkill>> {
    state.ai_chat.list_installed_skills(&conversation_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_reply_screenshot(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
) -> AppResult<Option<String>> {
    state
        .ai_chat
        .agent_reply_screenshot(&conversation_id, &message_id, &call_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_diff_files(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    offset: u32,
) -> AppResult<crate::modules::ai::agent::AgentDiffPage> {
    state
        .ai_chat
        .agent_diff_files(conversation_id, message_id, call_id, offset)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_diff_preview(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<Option<crate::contracts::FilePreview>> {
    state
        .ai_chat
        .agent_diff_preview(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn expand_ai_archive<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    name: String,
    data_base64: String,
) -> AppResult<Vec<(String, String)>> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.expand_archive(name, data_base64).await
}

#[tauri::command]
#[specta::specta]
pub async fn available_ai_reply_files<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    paths: Vec<String>,
) -> AppResult<Vec<String>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_chat
        .available_reply_files(conversation_id, paths)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ai_chat_artifact<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: Option<String>,
    path: String,
) -> AppResult<bool> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_chat
        .save_artifact(&window, conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_artifact_bytes<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<String> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_chat
        .agent_artifact_bytes(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_artifacts(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
) -> AppResult<crate::modules::ai::agent::AgentArtifacts> {
    state
        .ai_chat
        .agent_artifacts(conversation_id, message_id, call_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_image(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
) -> AppResult<Option<crate::contracts::FilePreview>> {
    state
        .ai_chat
        .agent_image(conversation_id, message_id, call_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_agent_diff_text(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    call_id: String,
    path: String,
) -> AppResult<Option<crate::modules::ai::agent::AgentDiffText>> {
    state
        .ai_chat
        .agent_diff_text(conversation_id, message_id, call_id, path)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_generated_images(
    state: State<'_, AppState>,
    request: ListAiGeneratedImagesRequest,
) -> AppResult<AiGeneratedImagePage> {
    state.ai_chat.generated_images(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn append_ai_chat_message(
    state: State<'_, AppState>,
    request: AppendAiChatMessageRequest,
) -> AppResult<AiChatMessage> {
    state.ai_chat.append_message(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn upload_ai_chat_attachment(
    state: State<'_, AppState>,
    request: UploadAiChatAttachmentRequest,
) -> AppResult<AiChatAttachment> {
    state.ai_chat.upload_attachment(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn remove_ai_chat_attachment(
    state: State<'_, AppState>,
    request: RemoveAiChatAttachmentRequest,
) -> AppResult<EmptyResponse> {
    state
        .ai_chat
        .remove_attachment(&request.attachment_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ai_generated_image<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: ReadAiChatAttachmentRequest,
) -> AppResult<bool> {
    if window.label() != "main" {
        return Err(crate::error::AppErrorDto::new(
            "ai.image_export_forbidden",
            "当前窗口无权保存生成图片",
        ));
    }
    state
        .ai_chat
        .save_generated_image(&window, &request.attachment_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_chat_attachment(
    state: State<'_, AppState>,
    request: ReadAiChatAttachmentRequest,
) -> AppResult<AiChatAttachmentPreview> {
    state
        .ai_chat
        .read_attachment_preview(&request.attachment_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ai_chat_view(
    state: State<'_, AppState>,
    id: String,
    revision: u32,
    value: Option<view::AiChatView>,
) -> AppResult<()> {
    let services = QueueServices {
        ai: state.ai.clone(), search: Some(state.web_search.clone()), translation: Some(state.translation.clone()),
    };
    state.ai_chat.save_view(services, id.clone(), revision, value, || state.window_close_guard.owns(&id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_chat_view(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<Option<view::AiChatView>> {
    state.ai_chat.read_view(|| state.window_close_guard.owns(&id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn start_ai_chat_generation(
    state: State<'_, AppState>,
    request: StartAiChatGenerationRequest,
    on_event: Channel<AiChatStreamEvent>,
) -> AppResult<AiChatTask> {
    state
        .ai_chat
        .start_desktop_generation(
            state.ai.clone(),
            Some(state.web_search.clone()),
            request,
            on_event,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn subscribe_ai_chat_task(
    state: State<'_, AppState>,
    request: SubscribeAiChatTaskRequest,
    on_event: Channel<AiChatStreamEvent>,
) -> AppResult<AiChatTask> {
    state.ai_chat.subscribe(request, on_event).await
}

#[tauri::command]
#[specta::specta]
pub async fn detach_ai_chat_task(
    state: State<'_, AppState>,
    request: DetachAiChatTaskRequest,
) -> AppResult<()> {
    state.ai_chat.detach(request)
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_ai_chat_task(
    state: State<'_, AppState>,
    request: CancelAiChatTaskRequest,
) -> AppResult<EmptyResponse> {
    state
        .ai_chat
        .cancel_conversation(&request.conversation_id)
        .await?;
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub async fn predict_ai_message(
    state: State<'_, AppState>,
    request: PredictionRequest,
) -> AppResult<Option<String>> {
    state.ai_chat.predict_message(&state.ai, request).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_ai_prediction(state: State<'_, AppState>, request_id: String) -> AppResult<()> {
    state.ai_chat.cancel_prediction(&request_id)
}

#[tauri::command]
#[specta::specta]
pub async fn start_ai_transient_chat(
    state: State<'_, AppState>,
    request: StartAiTransientChatRequest,
    on_event: Channel<AiTransientChatStreamEvent>,
) -> AppResult<AiTransientChatTask> {
    state
        .ai_transient_chat
        .start(state.ai.clone(), request, on_event)
}

#[tauri::command]
#[specta::specta]
pub async fn subscribe_ai_transient_chat(
    state: State<'_, AppState>,
    request: AiTransientChatIdentity,
    on_event: Channel<AiTransientChatStreamEvent>,
) -> AppResult<AiTransientChatTask> {
    state.ai_transient_chat.subscribe(request, on_event)
}

#[tauri::command]
#[specta::specta]
pub async fn detach_ai_transient_chat(
    state: State<'_, AppState>,
    request: DetachAiTransientChatRequest,
) -> AppResult<()> {
    state.ai_transient_chat.detach(request)
}

#[tauri::command]
#[specta::specta]
pub async fn close_ai_transient_chat(
    state: State<'_, AppState>,
    request: AiTransientChatIdentity,
) -> AppResult<()> {
    state.ai_transient_chat.close(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_ai_transient_chat(
    state: State<'_, AppState>,
    request: CancelAiTransientChatRequest,
) -> AppResult<EmptyResponse> {
    state
        .ai_transient_chat
        .cancel_session(&request.session_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn control_ai_agent_task(
    state: State<'_, AppState>,
    request: crate::modules::ai::agent::ControlAgentRequest,
) -> AppResult<AiChatTask> {
    state.ai_chat.control_agent(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_ai_chat_conversation_mode(
    state: State<'_, AppState>,
    request: SetAiChatConversationModeRequest,
) -> AppResult<AiChatConversation> {
    state.ai_chat.set_conversation_mode(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_ai_side_browser<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    tab_id: String,
    action: crate::infrastructure::platform::windows::side_browser::SideBrowserAction,
) -> AppResult<Option<crate::infrastructure::platform::windows::side_browser::SideBrowserLocation>>
{
    crate::infrastructure::platform::windows::side_browser::update(window, tab_id, action).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_ai_agent_settings<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
) -> AppResult<crate::modules::ai::agent_settings::AiAgentSettings> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.agent_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ai_agent_settings<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: crate::modules::ai::agent_settings::AiAgentSettings,
) -> AppResult<crate::modules::ai::agent_settings::AiAgentSettings> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.save_agent_settings(&state.ai, request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_ai_message_file<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    conversation_id: String,
    path: String,
    target: crate::modules::ai::message_links::ReplyFileTarget,
) -> AppResult<Option<AiReplyPreview>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_chat
        .open_message_file(conversation_id, path, target)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_ai_message_link<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    url: String,
    preview_id: String,
) -> AppResult<crate::modules::ai::link_preview::MessageLinkPreview> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    state
        .link_previews
        .preview(&state.tasks, state.blocking_slots.clone(), preview_id, url)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn close_ai_web_preview<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    url: String,
) -> AppResult<EmptyResponse> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    Ok(state.ai_chat.close_web_preview(&url).await)
}

#[tauri::command]
#[specta::specta]
pub fn cancel_ai_message_link_preview<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    preview_id: String,
) -> AppResult<()> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    state.link_previews.cancel(&preview_id);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn open_ai_message_link<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    url: String,
) -> AppResult<()> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    crate::modules::ai::message_links::open_link(url, state.blocking_slots.clone()).await
}

#[tauri::command]
#[specta::specta]
pub async fn search_ai_project_files<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: AiProjectPathRequest,
    names: Vec<String>,
    term: String,
) -> AppResult<Vec<AiProjectSearchHit>> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_chat
        .search_project_files(request, names, term)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_project_files<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: AiProjectPathRequest,
) -> AppResult<Vec<AiProjectFileEntry>> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.list_project_files(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ai_file_source<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: SaveAiFileSourceRequest,
) -> AppResult<String> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.save_file_source(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_drop_image<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    url: String,
    preview_id: String,
) -> AppResult<Option<String>> {
    ensure_project_browser_window(window.label())?;
    Ok(state
        .link_previews
        .load_registered(
            &state.tasks,
            state.blocking_slots.clone(),
            preview_id,
            url,
            true,
        )
        .await?
        .image_data_url)
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_drop_file<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    source: AiFileSource,
) -> AppResult<String> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.read_drop_file(source).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_project_file<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: AiProjectPathRequest,
) -> AppResult<AiProjectFileContent> {
    ensure_project_browser_window(window.label())?;
    state.ai_chat.read_project_file(request).await
}

pub(super) fn ensure_project_browser_window(label: &str) -> AppResult<()> {
    if label == "main" {
        Ok(())
    } else {
        Err(crate::error::AppErrorDto::new(
            "ai.project_forbidden",
            "当前窗口无权浏览项目目录",
        ))
    }
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_schedules(state: State<'_, AppState>) -> AppResult<AiSchedules> {
    state.ai_chat.schedules().await
}

#[tauri::command]
#[specta::specta]
pub async fn change_ai_schedule(
    state: State<'_, AppState>,
    change: AiScheduleChange,
) -> AppResult<AiSchedules> {
    state.ai_chat.change_schedule(&state.ai, change).await
}

pub struct TeamInput<T>(AppResult<T>);

impl<T: specta::Type> specta::Type for TeamInput<T> {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        T::definition(types)
    }
}
impl<'de, T: serde::de::DeserializeOwned> serde::Deserialize<'de> for TeamInput<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(T::deserialize(deserializer).map_err(|_| {
            crate::error::AppErrorDto::new(
                "ai.team_invalid",
                "群组请求格式无效，请检查必填项和字段类型",
            )
        })))
    }
}
impl<T> TeamInput<T> {
    pub(super) fn validate(self) -> AppResult<T> {
        self.0
    }
}

fn project_team_outputs(
    mut data: crate::modules::ai::team::TeamState,
) -> crate::modules::ai::team::TeamState {
    let grants: std::collections::HashMap<_, _> = data
        .rooms
        .iter()
        .map(|r| (r.id.as_str(), r.generation))
        .collect();
    let visible = |id: &str, generation: u32| grants.get(id) == Some(&generation);
    let projects: std::collections::HashMap<_, _> = data
        .rooms
        .iter()
        .map(|r| (r.id.as_str(), &r.project_id))
        .collect();
    data.turns.retain(|t| {
        visible(&t.room_id, t.generation)
            && projects.get(t.room_id.as_str()) == Some(&&t.project_id)
    });
    data.messages.retain(|m| visible(&m.room_id, m.generation));
    data.message_watermarks.clear();
    for message in &data.messages {
        data.message_watermarks
            .insert(message.room_id.clone(), message.seq);
    }
    data.files.retain(|f| {
        visible(&f.room_id, f.generation)
            && projects.get(f.room_id.as_str()) == Some(&&f.project_id)
    });
    data.removed_artifacts.clear();
    data.notes
        .retain(|n| !n.deleted && visible(&n.room_id, n.generation));
    data.rates.retain(|r| visible(&r.room_id, r.generation));
    for turn in &mut data.turns {
        turn.history.clear();
        turn.consumed_notes.clear();
        turn.pending_usage.clear();
        turn.indexed_artifact_runs.clear();
    }
    for message in data
        .turns
        .iter_mut()
        .flat_map(|turn| &mut turn.jobs)
        .flat_map(|job| &mut job.attempts)
    {
        for call in &mut message.tool_calls {
            call.project_output(&message.conversation_id, &message.id);
        }
    }
    data
}

#[tauri::command]
#[specta::specta]
pub async fn read_ai_team_messages<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    query: TeamInput<crate::modules::ai::team::TeamMessageQuery>,
) -> AppResult<crate::modules::ai::team::TeamMessagePage> {
    ensure_project_browser_window(window.label())?;
    state.ai_team.messages(query.validate()?).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_ai_team<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
) -> AppResult<crate::modules::ai::team::TeamState> {
    ensure_project_browser_window(window.label())?;
    state.ai_team.snapshot(None).await.map(project_team_outputs)
}

#[tauri::command]
#[specta::specta]
pub async fn subscribe_ai_team<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    channel: Channel<u32>,
) -> AppResult<crate::modules::ai::team::TeamState> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .snapshot(Some(channel))
        .await
        .map(project_team_outputs)
}

#[tauri::command]
#[specta::specta]
pub async fn unsubscribe_ai_team<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    id: u32,
) -> AppResult<()> {
    ensure_project_browser_window(window.label())?;
    state.ai_team.unsubscribe(id).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn change_ai_team<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    action: TeamInput<crate::modules::ai::team::TeamAction>,
) -> AppResult<crate::modules::ai::team::TeamState> {
    ensure_project_browser_window(window.label())?;
    state
        .ai_team
        .change(action.validate()?)
        .await
        .map(project_team_outputs)
}

#[cfg(test)]
mod team_input_tests {
    use super::TeamInput;
    use crate::modules::ai::team::TeamAction;
    use serde_json::json;

    #[test]
    fn team_input_normalizes_missing_outer_payload() {
        use serde::Deserialize;
        let mut missing = serde_json::Deserializer::from_str("");
        let input = TeamInput::<TeamAction>::deserialize(&mut missing).unwrap();
        let Err(error) = input.validate() else {
            panic!("missing payload was accepted")
        };
        assert_eq!(error.code, "ai.team_invalid");
        assert!(!error.request_id.is_empty());
    }

    #[test]
    fn team_input_rejects_unknown_fields_with_typed_redacted_error() {
        for value in [
            json!({"kind":"send","roomId":"room","id":"message","text":"private marker","mentions":[],"materials":[],"unexpected":true}),
            json!({"kind":"saveMember","member":{"name":"private marker","unexpected":"value"}}),
            json!(null),
        ] {
            let input = serde_json::from_value::<TeamInput<TeamAction>>(value).unwrap();
            let Err(error) = input.validate() else {
                panic!("unknown fields were accepted")
            };
            assert_eq!(error.code, "ai.team_invalid");
            let body = serde_json::to_value(error).unwrap();
            assert!(!body.to_string().contains("private marker"));
            assert!(body["requestId"].as_str().is_some_and(|r| !r.is_empty()));
        }
    }
}
