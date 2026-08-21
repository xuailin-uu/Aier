use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::prompts::domain::{
    CreatePromptCategoryRequest, CreatePromptRequest, CreatePromptTagRequest, PromptCategory,
    PromptCategoryIdRequest, PromptEntry, PromptIdRequest, PromptLibrary, PromptTag,
    PromptTagIdRequest, ReorderPromptsRequest, UpdatePromptCategoryRequest, UpdatePromptRequest,
    UpdatePromptTagRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn list_prompt_library(state: State<'_, AppState>) -> AppResult<PromptLibrary> {
    state.prompts.list_library().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_prompt(
    state: State<'_, AppState>,
    request: CreatePromptRequest,
) -> AppResult<PromptEntry> {
    state.prompts.create_prompt(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_prompt(
    state: State<'_, AppState>,
    request: UpdatePromptRequest,
) -> AppResult<PromptEntry> {
    state.prompts.update_prompt(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn clone_prompt(
    state: State<'_, AppState>,
    request: PromptIdRequest,
) -> AppResult<PromptEntry> {
    state.prompts.clone_prompt(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_prompt(
    state: State<'_, AppState>,
    request: PromptIdRequest,
) -> AppResult<EmptyResponse> {
    state.prompts.delete_prompt(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn reorder_prompts(
    state: State<'_, AppState>,
    request: ReorderPromptsRequest,
) -> AppResult<EmptyResponse> {
    state.prompts.reorder_prompts(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn create_prompt_category(
    state: State<'_, AppState>,
    request: CreatePromptCategoryRequest,
) -> AppResult<PromptCategory> {
    state.prompts.create_category(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_prompt_category(
    state: State<'_, AppState>,
    request: UpdatePromptCategoryRequest,
) -> AppResult<PromptCategory> {
    state.prompts.update_category(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_prompt_category(
    state: State<'_, AppState>,
    request: PromptCategoryIdRequest,
) -> AppResult<EmptyResponse> {
    state.prompts.delete_category(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn create_prompt_tag(
    state: State<'_, AppState>,
    request: CreatePromptTagRequest,
) -> AppResult<PromptTag> {
    state.prompts.create_tag(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_prompt_tag(
    state: State<'_, AppState>,
    request: UpdatePromptTagRequest,
) -> AppResult<PromptTag> {
    state.prompts.update_tag(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_prompt_tag(
    state: State<'_, AppState>,
    request: PromptTagIdRequest,
) -> AppResult<EmptyResponse> {
    state.prompts.delete_tag(request).await
}
