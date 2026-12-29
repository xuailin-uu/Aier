//! The only provider selection point for file management. Folder and WSL
//! requests keep opaque scope handles; global searches accept drive IDs only.
use crate::{
    contracts::{
        FileIndexStatus, FileSearchEngine, FileSearchRequest, FileSearchResponse, FileSearchResult,
    },
    error::{AppErrorDto, AppResult},
    modules::{everything::EverythingSearchService, file_browser::FileBrowserService},
    tasks::{TaskRegistry, TaskState},
};
use parking_lot::{Mutex, RwLock};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Instant};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use toolbox_file_index::{Index, Page, Query};

mod filters;
#[cfg(test)]
pub(crate) use filters::MAX_QUERY_UTF16_UNITS;
pub(crate) use filters::{file_extensions, validate_search_request};
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod worker;

pub(crate) const MAX_SEARCH_PAGE_SIZE: u16 = 256;
type Catalog = Arc<RwLock<Index>>;

#[derive(Default)]
struct Shared {
    state: Mutex<FileIndexStatus>,
    volumes: RwLock<BTreeMap<String, (u32, Catalog)>>,
    #[cfg(windows)]
    rebuild: std::sync::atomic::AtomicBool,
    #[cfg(windows)]
    admin: Mutex<Option<Arc<toolbox_file_index::AdminReader>>>,
    #[cfg(windows)]
    authorizing: Arc<tokio::sync::Mutex<()>>,
    stop: CancellationToken,
}

pub struct FileSearchService {
    #[cfg(windows)]
    cache: std::path::PathBuf,
    tasks: TaskRegistry,
    slots: Arc<Semaphore>,
    shared: Arc<Shared>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    query: Mutex<CancellationToken>,
}

impl FileSearchService {
    pub fn new(_app_data: &Path, tasks: TaskRegistry, slots: Arc<Semaphore>) -> Self {
        Self {
            #[cfg(windows)]
            cache: _app_data.join("native-search-v1"),
            tasks,
            slots,
            shared: Arc::default(),
            worker: Mutex::new(None),
            query: Mutex::new(CancellationToken::new()),
        }
    }

    pub fn status(&self, rebuild: bool) -> AppResult<FileIndexStatus> {
        #[cfg(windows)]
        self.start(rebuild)?;
        #[cfg(not(windows))]
        let _ = rebuild;
        Ok(self.shared.state.lock().clone())
    }

    #[cfg(not(windows))]
    pub async fn authorize_index(&self) -> AppResult<FileIndexStatus> {
        Err(AppErrorDto::new(
            "file.index_platform",
            "仅 Windows 支持管理员索引",
        ))
    }

    pub async fn search(
        &self,
        files: &FileBrowserService,
        everything: &EverythingSearchService,
        engine: FileSearchEngine,
        entry_ref: Option<String>,
        request: Option<FileSearchRequest>,
    ) -> AppResult<Option<FileSearchResponse>> {
        if let Some(entry) = entry_ref {
            return files
                .search_folder(entry, request, self.tasks.clone(), self.slots.clone())
                .await;
        }
        let token = {
            let mut active = self.query.lock();
            active.cancel();
            *active = self.shared.stop.child_token();
            active.clone()
        };
        let Some(request) = request else {
            return Ok(None);
        };
        if engine == FileSearchEngine::Native {
            self.status(false)?;
        }
        let permit = tokio::select! {
            _=token.cancelled()=>return Err(cancel_error()),
            result=self.slots.clone().acquire_owned()=>result.map_err(|_|cancel_error())?,
        };
        let shared = self.shared.clone();
        let tasks = self.tasks.clone();
        let task = tasks.register("file-manager", "file-query");
        let job_id = task.id.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let stop = || token.is_cancelled() || task.cancellation.is_cancelled();
            tasks.set_state(&task.id, TaskState::Running);
            if stop() {
                return Err(cancel_error());
            }
            let drives = super::file_browser::available_computer_drives();
            let ids: Vec<_> = drives.iter().map(|d| d.id.clone()).collect();
            validate_search_request(&request, &ids)?;
            if engine == FileSearchEngine::Everything {
                return Ok(Err((request, ids)));
            }
            let mut selected = Vec::new();
            let mut partial = false;
            for disk in drives {
                if !request.drive_ids.is_empty()
                    && !request
                        .drive_ids
                        .iter()
                        .any(|id| id.eq_ignore_ascii_case(&disk.id))
                {
                    continue;
                }
                let current = shared.volumes.read().get(&disk.id).cloned();
                let Some((_serial, index)) = current else {
                    partial = true;
                    continue;
                };
                #[cfg(windows)]
                if toolbox_file_index::volume(&disk.root).ok() != Some(_serial) {
                    partial = true;
                    continue;
                }
                selected.push((disk.id, index));
            }
            let state = shared.state.lock().clone();
            let page = native(
                &request,
                &selected,
                partial || state.building || state.warning.is_some(),
                &stop,
            )?;
            Ok(Ok(page))
        })
        .await;
        self.tasks.remove(&job_id);
        match result.map_err(|_| AppErrorDto::new("file.search_failed", "文件检索任务异常"))??
        {
            Ok(page) => Ok(Some(page)),
            Err((request, ids)) => everything.search(request, ids).await.map(Some),
        }
    }

    pub fn shutdown(&self) {
        self.shared.stop.cancel();
        self.query.lock().cancel();
        if let Some(worker) = self.worker.lock().as_ref() {
            worker.thread().unpark();
        }
    }
    pub async fn wait_for_shutdown(&self) {
        let worker = self.worker.lock().take();
        if let Some(worker) = worker {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }
}
impl Drop for FileSearchService {
    fn drop(&mut self) {
        self.shutdown();
    }
}
fn cancel_error() -> AppErrorDto {
    AppErrorDto::new("file.operation_cancelled", "搜索已取消")
}

fn native(
    request: &FileSearchRequest,
    selected: &[(String, Catalog)],
    mut partial: bool,
    stop: &dyn Fn() -> bool,
) -> AppResult<FileSearchResponse> {
    let started = Instant::now();
    let query = Query::parse(
        &request.query,
        request.match_case,
        request.regex,
        request.file_type.as_ref().map(file_extensions),
    )
    .map_err(|message| AppErrorDto::new("file.search_syntax", message))?;
    let mut page = Page::default();
    let mut items = Vec::new();
    for (id, index) in selected {
        let guard = index.read();
        partial |= guard.missed() > 0;
        query
            .append(
                &guard,
                request.offset,
                usize::from(request.limit) - items.len(),
                &mut page,
                stop,
            )
            .map_err(|_| cancel_error())?;
        drop(guard);
        for hit in page.hits.drain(..) {
            let path = hit.path;
            items.push(FileSearchResult {
                drive_id: id.clone(),
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                display_path: path.to_string_lossy().into_owned(),
                parent_path: path
                    .parent()
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned(),
                is_directory: hit.directory,
                is_symlink: false,
                size_bytes: (!hit.directory)
                    .then(|| i64::try_from(hit.size).ok())
                    .flatten(),
                modified_at: (hit.modified_ms >= 0)
                    .then(|| chrono::DateTime::from_timestamp_millis(hit.modified_ms))
                    .flatten()
                    .map(|t| t.to_rfc3339()),
            });
        }
    }
    Ok(FileSearchResponse {
        request_id: uuid::Uuid::new_v4().to_string(),
        partial: partial || selected.is_empty(),
        total_count: page.total,
        offset: request.offset,
        has_more: request.offset.saturating_add(items.len() as u64) < page.total,
        items,
        elapsed_ms: started.elapsed().as_millis() as i64,
    })
}
