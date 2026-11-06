use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::network::domain::{
    DeleteNetworkLatencySiteRequest, DeleteSpeedTestSiteRequest, GetNetworkDetailsRequest,
    NetworkDetailsSnapshot, NetworkLatencyResult, NetworkLatencySite, NetworkTrafficSnapshot,
    RunNetworkLatencyTestsRequest, RunSpeedTestsRequest, SaveNetworkLatencySiteRequest,
    SaveSpeedTestSiteRequest, SavedWifiProfile, ShowWifiPasswordRequest, SpeedTestResult,
    SpeedTestSite,
};

#[tauri::command]
#[specta::specta]
pub async fn get_network_snapshot(state: State<'_, AppState>) -> AppResult<NetworkTrafficSnapshot> {
    state.network.snapshot().await
}

#[tauri::command]
#[specta::specta]
pub async fn get_network_details(
    state: State<'_, AppState>,
    request: GetNetworkDetailsRequest,
) -> AppResult<NetworkDetailsSnapshot> {
    state.network.details(request.source).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_network_speed_sites(state: State<'_, AppState>) -> AppResult<Vec<SpeedTestSite>> {
    state.network.list_sites()
}

#[tauri::command]
#[specta::specta]
pub async fn save_network_speed_site(
    state: State<'_, AppState>,
    request: SaveSpeedTestSiteRequest,
) -> AppResult<Vec<SpeedTestSite>> {
    state.network.save_site(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_network_speed_site(
    state: State<'_, AppState>,
    request: DeleteSpeedTestSiteRequest,
) -> AppResult<Vec<SpeedTestSite>> {
    state.network.delete_site(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn run_network_speed_tests(
    state: State<'_, AppState>,
    request: RunSpeedTestsRequest,
) -> AppResult<Vec<SpeedTestResult>> {
    state.network.run_speed_tests(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn run_network_latency_tests(
    state: State<'_, AppState>,
    request: RunNetworkLatencyTestsRequest,
) -> AppResult<Vec<NetworkLatencyResult>> {
    state.network.run_latency_tests(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_network_latency_sites(
    state: State<'_, AppState>,
) -> AppResult<Vec<NetworkLatencySite>> {
    state.network.list_latency_sites()
}

#[tauri::command]
#[specta::specta]
pub async fn save_network_latency_site(
    state: State<'_, AppState>,
    request: SaveNetworkLatencySiteRequest,
) -> AppResult<Vec<NetworkLatencySite>> {
    state.network.save_latency_site(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_network_latency_site(
    state: State<'_, AppState>,
    request: DeleteNetworkLatencySiteRequest,
) -> AppResult<Vec<NetworkLatencySite>> {
    state.network.delete_latency_site(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_saved_wifi_profiles(
    state: State<'_, AppState>,
) -> AppResult<Vec<SavedWifiProfile>> {
    state.network.list_wifi().await
}

#[tauri::command]
#[specta::specta]
pub async fn show_saved_wifi_password(
    state: State<'_, AppState>,
    request: ShowWifiPasswordRequest,
) -> AppResult<EmptyResponse> {
    state.network.show_wifi_password(request).await
}
