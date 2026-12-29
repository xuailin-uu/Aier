use super::ai_chat::{TeamInput, ensure_project_browser_window};
use crate::{
    app::AppState,
    error::AppResult,
    modules::ai::team::{TeamFileAction, TeamFileRequest, TeamFileResult},
};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn ai_team_file<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: TeamInput<TeamFileRequest>,
) -> AppResult<TeamFileResult> {
    ensure_project_browser_window(window.label())?;
    let request = request.validate()?;
    if let TeamFileAction::Download { file_id } = request.action {
        return state
            .ai_team
            .download_file(&window, &request.room_id, request.generation, &file_id)
            .await;
    }
    state.ai_team.file(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn team_file_command_authorizes_only_the_main_window() {
        assert!(ensure_project_browser_window("main").is_ok());
        for label in ["", "main-1", "main ", "side", "quick-chat", "external"] {
            assert_eq!(
                ensure_project_browser_window(label).unwrap_err().code,
                "ai.project_forbidden"
            );
        }
    }

    #[test]
    fn team_file_command_rejects_extra_path_and_window_overrides() {
        let request = json!({"roomId":"room","generation":1,
            "action":{"kind":"download","fileId":"file"}});
        assert!(serde_json::from_value::<TeamFileRequest>(request.clone()).is_ok());
        for key in ["path", "destination", "projectId", "window", "roomId"] {
            let mut invalid = request.clone();
            invalid["action"][key] = json!("unexpected");
            assert!(serde_json::from_value::<TeamFileRequest>(invalid).is_err());
        }
        let mut labelled = request;
        labelled["window"] = json!("main");
        assert!(serde_json::from_value::<TeamFileRequest>(labelled).is_err());
    }
}
