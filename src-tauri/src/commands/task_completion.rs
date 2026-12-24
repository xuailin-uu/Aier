use tauri::State;

use crate::{
    error::AppResult,
    tasks::{TaskCompletion, TaskCompletionNavigation},
};

#[tauri::command]
#[specta::specta]
pub fn take_task_completion_activation(
    navigation: State<'_, TaskCompletionNavigation>,
) -> AppResult<Option<TaskCompletion>> {
    Ok(navigation.take())
}
