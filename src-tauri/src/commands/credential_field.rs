use tauri::{Runtime, State, WebviewWindow};

use crate::{app::AppState, error::AppResult, modules::credential_field::CredentialField};

#[tauri::command]
#[specta::specta]
pub async fn read_credential_field<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    field: CredentialField,
    preview: bool,
) -> AppResult<String> {
    field.read(&state, window.label(), preview).await
}
