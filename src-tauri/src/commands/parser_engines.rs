use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::parser_engines::domain::{
    MarkItDownSampleSuiteResult, MarkItDownSettings, MinerUSettings, ParserEngineSettings,
    ParserEngineTestResult, RunMarkItDownSamplesRequest, SaveMarkItDownConfigRequest,
    SaveMinerUConfigRequest, TestMarkItDownRequest, TestMinerURequest,
};

#[tauri::command]
#[specta::specta]
pub async fn get_parser_engine_settings(
    state: State<'_, AppState>,
) -> AppResult<ParserEngineSettings> {
    state.parser_engines.get_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_markitdown_config(
    state: State<'_, AppState>,
    request: SaveMarkItDownConfigRequest,
) -> AppResult<MarkItDownSettings> {
    state.parser_engines.save_markitdown(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn save_mineru_config(
    state: State<'_, AppState>,
    request: SaveMinerUConfigRequest,
) -> AppResult<MinerUSettings> {
    state.parser_engines.save_mineru(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_markitdown(
    state: State<'_, AppState>,
    request: TestMarkItDownRequest,
) -> AppResult<ParserEngineTestResult> {
    state.parser_engines.test_markitdown(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_mineru_connection(
    state: State<'_, AppState>,
    request: TestMinerURequest,
) -> AppResult<ParserEngineTestResult> {
    state.parser_engines.test_mineru(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn run_markitdown_sample_suite(
    state: State<'_, AppState>,
    request: RunMarkItDownSamplesRequest,
) -> AppResult<MarkItDownSampleSuiteResult> {
    state.parser_engines.run_markitdown_samples(request).await
}
