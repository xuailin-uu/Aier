use tauri::{State, Window};

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    modules::mcp_plugins::domain::*,
};

fn authorize_window<R: tauri::Runtime>(window: &Window<R>) -> AppResult<()> {
    authorize_label(window.label())
}

fn authorize_label(label: &str) -> AppResult<()> {
    if label != "main" {
        return Err(AppErrorDto::new(
            "mcp_plugin.forbidden",
            "当前窗口无权管理 MCP 插件",
        ));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn set_ai_chat_mcp_plugins<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    plugin_ids: Vec<String>,
    revision: u64,
) -> AppResult<()> {
    authorize_window(&window)?;
    state
        .mcp_plugins
        .set_chat_page_plugins(plugin_ids, revision, state.blocking_slots.clone())
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn prepare_mcp_plugin_install<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: PrepareMcpPluginInstallRequest,
) -> AppResult<McpInstallPlan> {
    authorize_window(&window)?;
    state.mcp_plugins.prepare_install(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn install_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: InstallMcpPluginRequest,
) -> AppResult<McpPluginDetail> {
    authorize_window(&window)?;
    state.mcp_plugins.install(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_agent_install_plans<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
) -> AppResult<Vec<McpInstallPlan>> {
    authorize_window(&window)?;
    Ok(state.mcp_plugins.pending_agent_plans())
}

#[tauri::command]
#[specta::specta]
pub async fn market_installations<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> AppResult<std::collections::BTreeMap<String, String>> {
    authorize_window(&window)?;
    state.mcp_plugins.market_installations(ids).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_plugins<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: ListMcpPluginsRequest,
) -> AppResult<McpPluginPage> {
    authorize_window(&window)?;
    state.mcp_plugins.list(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpPluginIdRequest,
) -> AppResult<McpPluginDetail> {
    authorize_window(&window)?;
    state.mcp_plugins.get(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: UpdateMcpPluginRequest,
) -> AppResult<McpPluginDetail> {
    authorize_window(&window)?;
    state.mcp_plugins.update(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_mcp_plugin_enabled<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: SetMcpPluginEnabledRequest,
) -> AppResult<McpPluginDetail> {
    authorize_window(&window)?;
    state.mcp_plugins.set_enabled(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_mcp_plugin_connection<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpPluginOperationRequest,
) -> AppResult<McpPluginTestResult> {
    authorize_window(&window)?;
    state.mcp_plugins.test_connection(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn authorize_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: AuthorizeMcpPluginRequest,
    on_link: tauri::ipc::Channel<McpAuthorizationLink>,
) -> AppResult<McpPluginDetail> {
    authorize_window(&window)?;
    state
        .mcp_plugins
        .authorize(
            request,
            Some(Box::new(move |link| on_link.send(link).is_ok())),
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn select_mcp_plugin_path<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: SelectMcpPluginPathRequest,
) -> AppResult<Option<String>> {
    authorize_window(&window)?;
    state.mcp_plugins.select_path(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_uninstall_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: PreviewUninstallMcpPluginRequest,
) -> AppResult<McpPluginUninstallPreview> {
    authorize_window(&window)?;
    state.mcp_plugins.preview_uninstall(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn uninstall_mcp_plugin<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: UninstallMcpPluginRequest,
) -> AppResult<()> {
    authorize_window(&window)?;
    state.mcp_plugins.uninstall(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_mcp_plugin_operation<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    owner_id: String,
) -> AppResult<()> {
    authorize_window(&window)?;
    state.mcp_plugins.cancel(&owner_id)
}

#[cfg(all(test, feature = "binding-export"))]
mod tests {
    use super::authorize_label;

    #[test]
    fn only_the_main_window_can_manage_plugins() {
        assert!(authorize_label("main").is_ok());
        assert_eq!(
            authorize_label("untrusted")
                .expect_err("deny other windows")
                .code,
            "mcp_plugin.forbidden"
        );
    }
}
