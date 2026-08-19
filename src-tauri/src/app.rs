use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::error::AppResult;
use crate::infrastructure::database::Persistence;
use crate::modules::file_browser::FileBrowserService;
use crate::modules::terminal::TerminalService;
use crate::tasks::TaskRegistry;

const APP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BLOCKING_OPERATIONS: usize = 4;

pub struct AppState {
    pub persistence: Persistence,
    pub terminal: TerminalService,
    pub files: FileBrowserService,
    pub tasks: TaskRegistry,
    pub blocking_slots: Arc<Semaphore>,
    shutdown_started: AtomicBool,
}

impl AppState {
    pub fn new(persistence: Persistence) -> AppResult<Self> {
        let tasks = TaskRegistry::default();
        let terminal = TerminalService::new(tasks.clone())?;
        let files = FileBrowserService::new(terminal.clone());
        Ok(Self {
            persistence,
            terminal,
            files,
            tasks,
            blocking_slots: Arc::new(Semaphore::new(MAX_BLOCKING_OPERATIONS)),
            shutdown_started: AtomicBool::new(false),
        })
    }

    pub fn shutdown(&self) {
        if self.shutdown_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let deadline = Instant::now() + APP_SHUTDOWN_TIMEOUT;
        self.blocking_slots.close();
        self.files.shutdown();
        self.terminal.shutdown();
        self.tasks.cancel_all();
        let remaining = deadline.saturating_duration_since(Instant::now());
        let close_result = (!remaining.is_zero()).then(|| {
            tauri::async_runtime::block_on(tokio::time::timeout(
                remaining,
                self.persistence.close(),
            ))
        });
        if close_result.is_none_or(|result| result.is_err()) {
            tracing::error!("database pool exceeded application shutdown deadline");
        }
    }
}
