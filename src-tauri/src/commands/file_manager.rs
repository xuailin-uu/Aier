use std::sync::Arc;

use tauri::State;
use tokio::sync::Semaphore;

use crate::app::AppState;
use crate::contracts::{
    ChangeFileFavoriteRequest, ChangeRecycleBinRequest, DirectoryScope, EverythingStatus,
    FileDrive, FileEntryAction, FileItemDetails, FilePreview, FileSearchRequest,
    FileSearchResponse, OpenFileManagerScopeRequest, ReadFilePreviewRequest, RecycleBinItem,
};
use crate::error::{AppErrorDto, AppResult};

pub(super) async fn blocking<T, F>(slots: Arc<Semaphore>, message: &'static str, operation: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        operation()
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "file manager worker failed");
        AppErrorDto::new("file.worker_failed", message)
    })?
}

#[tauri::command]
#[specta::specta]
pub async fn list_file_drives(state: State<'_, AppState>) -> AppResult<Vec<FileDrive>> {
    // Browsing drives and Everything use no native catalogue. The native
    // status query, explicit rebuild or native search starts its sole worker.
    let files = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法读取本机位置",
        move || Ok(files.list_file_drives()),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_file_favorites(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let files = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法读取 Windows 收藏夹",
        move || files.file_favorites(None),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn change_file_favorite(
    state: State<'_, AppState>,
    request: ChangeFileFavoriteRequest,
) -> AppResult<Vec<String>> {
    let files = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法同步 Windows 收藏夹",
        move || files.file_favorites(Some(request)),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_file_item_details(
    state: State<'_, AppState>,
    entry_ref: String,
) -> AppResult<FileItemDetails> {
    let files = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法读取文件属性",
        move || files.file_item_details(&entry_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_wsl_drive_space(state: State<'_, AppState>) -> AppResult<Vec<FileDrive>> {
    #[cfg(windows)]
    {
        use crate::infrastructure::platform::windows::file_manager::{
            read_capacity, special_locations,
        };
        let running = state.port_processes.running_wsl_distributions().await?;
        blocking(
            state.blocking_slots.clone(),
            "无法读取 WSL 容量",
            move || {
                let mut drives = special_locations()
                    .into_iter()
                    .filter(|item| {
                        item.kind == crate::contracts::FileLocationKind::Wsl
                            && running.contains(&item.label)
                    })
                    .collect::<Vec<_>>();
                for drive in &mut drives {
                    read_capacity(drive);
                }
                Ok(drives)
            },
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Ok(Vec::new())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn recycle_page(
    state: State<'_, AppState>,
    version: Option<String>,
    offset: u32,
    sort: String,
    descending: bool,
) -> AppResult<(String, u32, Vec<RecycleBinItem>)> {
    if offset as usize >= crate::modules::recycle_bin::MAX_ITEMS
        || !offset.is_multiple_of(500)
        || !matches!(
            sort.as_str(),
            "name" | "originalLocation" | "deletedAt" | "sizeBytes"
        )
    {
        return Err(crate::modules::recycle_bin::stale());
    }
    let cache = state.files.bin_page.clone();
    if version.is_none() && offset == 0 {
        let mut items = list_recycle_bin(state.clone()).await?;
        let key = uuid::Uuid::new_v4().to_string();
        return blocking(
            state.blocking_slots.clone(),
            "回收站排序失败",
            move || {
                items.sort_by(|a, b| {
                    let ord = match sort.as_str() {
                        "sizeBytes" => a.size_bytes.cmp(&b.size_bytes),
                        "originalLocation" => a.original_location.cmp(&b.original_location),
                        "deletedAt" => a.deleted_at.cmp(&b.deleted_at),
                        _ => a.name.cmp(&b.name),
                    };
                    (if descending { ord.reverse() } else { ord })
                        .then_with(|| a.name.cmp(&b.name))
                        .then_with(|| a.id.cmp(&b.id))
                });
                let total = items.len() as u32;
                let page = items.iter().take(500).cloned().collect();
                *cache.lock() = (total > 500).then(|| (key.clone(), items));
                Ok((key, total, page))
            },
        )
        .await;
    }
    let guard = cache.lock();
    let (key, items) = guard
        .as_ref()
        .filter(|(k, v)| Some(k) == version.as_ref() && (offset as usize) < v.len())
        .ok_or_else(crate::modules::recycle_bin::stale)?;
    Ok((
        key.clone(),
        items.len() as u32,
        items
            .iter()
            .skip(offset as usize)
            .take(500)
            .cloned()
            .collect(),
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn list_recycle_bin(state: State<'_, AppState>) -> AppResult<Vec<RecycleBinItem>> {
    let mut records = if state.persistence.is_available() {
        state.persistence.load_file_recoveries(None).await?
    } else {
        Vec::new()
    };
    let files = state.files.clone();
    blocking(
        state.blocking_slots.clone(),
        "无法读取回收站",
        move || {
            files.include_session_recoveries(&mut records);
            crate::modules::recycle_bin::list(records)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn change_recycle_bin(
    state: State<'_, AppState>,
    request: ChangeRecycleBinRequest,
) -> AppResult<()> {
    state.files.bin_page.lock().take();
    crate::modules::recycle_bin::change(
        request,
        state.files.clone(),
        state.persistence.clone(),
        state.blocking_slots.clone(),
        state.tasks.clone(),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn open_file_manager_scope(
    state: State<'_, AppState>,
    request: OpenFileManagerScopeRequest,
) -> AppResult<DirectoryScope> {
    let files = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法打开磁盘目录",
        move || files.open_computer_scope(&request.drive_id),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_file_preview(
    state: State<'_, AppState>,
    request: ReadFilePreviewRequest,
) -> AppResult<FilePreview> {
    let files = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法读取文件预览",
        move || files.read_preview(&request.entry_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_everything_status(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> AppResult<EverythingStatus> {
    state.everything.start_initialization();
    if refresh.unwrap_or(false) {
        state.everything.recheck().await
    } else {
        Ok(state.everything.status().await)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn retry_everything_connection(
    state: State<'_, AppState>,
) -> AppResult<EverythingStatus> {
    state.everything.retry().await
}

#[tauri::command]
#[specta::specta]
pub async fn open_everything_download_page(state: State<'_, AppState>) -> AppResult<()> {
    state.everything.open_download_page().await
}

#[tauri::command]
#[specta::specta]
pub async fn get_file_index_status<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    rebuild: Option<bool>,
    administrator: Option<bool>,
) -> AppResult<crate::contracts::FileIndexStatus> {
    check_manager_window(&window)?;
    if administrator == Some(true) {
        if rebuild == Some(true) {
            return Err(AppErrorDto::new("file.index_conflict", "请分别执行重建和管理员授权"));
        }
        return state.file_search.authorize_index().await;
    }
    state.file_search.status(rebuild.unwrap_or(false))
}

#[tauri::command]
#[specta::specta]
pub async fn search_files<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    engine: crate::contracts::FileSearchEngine,
    entry_ref: Option<String>,
    request: Option<FileSearchRequest>,
) -> AppResult<Option<FileSearchResponse>> {
    check_manager_window(&window)?;
    state
        .file_search
        .search(&state.files, &state.everything, engine, entry_ref, request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn search_everything_files(
    state: State<'_, AppState>,
    request: FileSearchRequest,
) -> AppResult<FileSearchResponse> {
    let files = state.files.clone();
    let drives = blocking(
        state.blocking_slots.clone(),
        "无法读取搜索盘符",
        move || {
            Ok(files
                .list_computer_drives()
                .into_iter()
                .map(|drive| drive.id)
                .collect())
        },
    )
    .await?;
    state.everything.search(request, drives).await
}

#[tauri::command]
#[specta::specta]
pub async fn run_file_entry_action<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    entry_ref: String,
    action: FileEntryAction,
) -> AppResult<()> {
    check_manager_window(&window)?;
    state
        .files
        .run_entry_action(
            &window,
            entry_ref,
            action,
            state.tasks.clone(),
            state.blocking_slots.clone(),
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn search_file_folder<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    entry_ref: String,
    request: Option<FileSearchRequest>,
) -> AppResult<Option<FileSearchResponse>> {
    check_manager_window(&window)?;
    state
        .files
        .search_folder(
            entry_ref,
            request,
            state.tasks.clone(),
            state.blocking_slots.clone(),
        )
        .await
}

fn check_manager_window<R: tauri::Runtime>(window: &tauri::Window<R>) -> AppResult<()> {
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "file.window_denied",
            "当前窗口无法操作文件",
        ));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn show_native_file_menu<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    entry_ref: String,
) -> AppResult<bool> {
    check_manager_window(&window)?;
    let files = state.files.clone();
    let path = blocking(
        state.blocking_slots.clone(),
        "无法打开系统菜单",
        move || files.action_path(&entry_ref),
    )
    .await?;
    #[cfg(windows)]
    return crate::infrastructure::platform::windows::file_actions::show_menu(window, path).await;
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(AppErrorDto::new(
            "platform.windows_required",
            "此操作仅支持 Windows",
        ))
    }
}
