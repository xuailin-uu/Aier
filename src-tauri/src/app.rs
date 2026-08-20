use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::error::AppResult;
use crate::infrastructure::ai_repository::AiRepository;
use crate::infrastructure::database::Persistence;
use crate::modules::ai::AiService;
use crate::modules::ai::chat::AiChatService;
use crate::modules::file_browser::FileBrowserService;
use crate::modules::terminal::TerminalService;
use crate::tasks::TaskRegistry;

const APP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BLOCKING_OPERATIONS: usize = 4;

pub struct AppState {
    pub persistence: Persistence,
    pub ai: Arc<AiService>,
    pub ai_chat: AiChatService,
    pub terminal: TerminalService,
    pub files: FileBrowserService,
    pub tasks: TaskRegistry,
    pub blocking_slots: Arc<Semaphore>,
    shutdown_started: AtomicBool,
}

impl AppState {
    pub fn new(persistence: Persistence, app_data: &Path) -> AppResult<Self> {
        let tasks = TaskRegistry::default();
        let terminal = TerminalService::new(tasks.clone())?;
        let files = FileBrowserService::new(terminal.clone());
        let blocking_slots = Arc::new(Semaphore::new(MAX_BLOCKING_OPERATIONS));
        let ai = Arc::new(AiService::new(AiRepository::from_persistence(
            &persistence,
        ))?);
        let ai_chat = AiChatService::new(
            &persistence,
            app_data,
            tasks.clone(),
            blocking_slots.clone(),
        );
        Ok(Self {
            persistence,
            ai,
            ai_chat,
            terminal,
            files,
            tasks,
            blocking_slots,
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
        self.ai_chat.shutdown();
        self.ai.shutdown();
        self.terminal.shutdown();
        self.tasks.cancel_all();
        let remaining = deadline.saturating_duration_since(Instant::now());
        let close_result = (!remaining.is_zero()).then(|| {
            tauri::async_runtime::block_on(tokio::time::timeout(remaining, async {
                self.ai_chat.wait_for_shutdown().await;
                self.persistence.close().await;
            }))
        });
        if close_result.is_none_or(|result| result.is_err()) {
            tracing::error!("chat tasks or database exceeded application shutdown deadline");
        }
    }
}
