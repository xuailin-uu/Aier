use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::parser_engines::domain::{
    MarkItDownSampleSuiteResult, MarkItDownSettings, MinerUSampleProgressEvent,
    MinerUSampleTestResult, MinerUSettings, ParserEngineSettings, ParserEngineTestResult,
    RunMarkItDownSamplesRequest, SaveMarkItDownConfigRequest, SaveMinerUConfigRequest,
    TestMarkItDownRequest, TestMinerURequest, TestMinerUSampleRequest,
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
pub async fn install_and_test_markitdown<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: State<'_, AppState>,
    request: TestMarkItDownRequest,
) -> AppResult<ParserEngineTestResult> {
    use crate::{error::AppErrorDto, tasks::TaskState};
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "parser_engine.install_window",
            "请在主窗口安装解析引擎",
        ));
    }
    let task = state.tasks.register(window.label(), "markitdown_install");
    state.tasks.set_state(&task.id, TaskState::Running);
    let result = state
        .parser_engines
        .install_and_test_markitdown(request, &task.cancellation)
        .await;
    state.tasks.set_state(
        &task.id,
        if task.cancellation.is_cancelled() {
            TaskState::Cancelled
        } else if result.as_ref().is_ok_and(|outcome| {
            outcome.status
                == crate::modules::parser_engines::domain::ParserEngineTestStatus::Healthy
        }) {
            TaskState::Completed
        } else {
            TaskState::Failed
        },
    );
    state.tasks.remove(&task.id);
    result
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
pub async fn test_mineru_sample<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: State<'_, AppState>,
    request: TestMinerUSampleRequest,
    on_progress: tauri::ipc::Channel<MinerUSampleProgressEvent>,
) -> AppResult<MinerUSampleTestResult> {
    use crate::{error::AppErrorDto, tasks::TaskState};
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "parser_engine.sample_window",
            "请在主窗口执行 MinerU 简单文件测试",
        ));
    }
    let task = state.tasks.register(window.label(), "mineru_sample_test");
    state.tasks.set_state(&task.id, TaskState::Running);
    let result = state
        .parser_engines
        .test_mineru_sample(request, &task.cancellation, move |event| {
            let _ = on_progress.send(event);
        })
        .await;
    state.tasks.set_state(
        &task.id,
        if task.cancellation.is_cancelled() {
            TaskState::Cancelled
        } else if result.as_ref().is_ok_and(|outcome| {
            outcome.status
                == crate::modules::parser_engines::domain::ParserEngineTestStatus::Healthy
        }) {
            TaskState::Completed
        } else {
            TaskState::Failed
        },
    );
    state.tasks.remove(&task.id);
    result
}

#[tauri::command]
#[specta::specta]
pub async fn run_markitdown_sample_suite(
    state: State<'_, AppState>,
    request: RunMarkItDownSamplesRequest,
) -> AppResult<MarkItDownSampleSuiteResult> {
    state.parser_engines.run_markitdown_samples(request).await
}
