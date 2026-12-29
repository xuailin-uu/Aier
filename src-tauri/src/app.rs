use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::error::AppResult;
use crate::infrastructure::ai_repository::AiRepository;
use crate::infrastructure::database::Persistence;
use crate::infrastructure::knowledge_repository::KnowledgeRepository;
use crate::infrastructure::mcp_plugin_repository::McpPluginRepository;
use crate::infrastructure::network_site_repository::NetworkSiteRepository;
use crate::infrastructure::parser_engine_repository::ParserEngineRepository;
use crate::infrastructure::port_marker_repository::PortMarkerRepository;
use crate::infrastructure::prompt_repository::PromptRepository;
use crate::infrastructure::quick_draft_repository::QuickDraftRepository;
use crate::infrastructure::terminal_asset_repository::TerminalAssetRepository;
use crate::infrastructure::translation_repository::TranslationRepository;
use crate::infrastructure::vector_database_repository::VectorDatabaseRepository;
use crate::infrastructure::web_search_repository::WebSearchRepository;
use crate::modules::ai::AiService;
use crate::modules::ai::chat::AiChatService;
use crate::modules::ai::transient_chat::AiTransientChatService;
use crate::modules::environment_variables::EnvironmentVariableService;
use crate::modules::everything::EverythingSearchService;
use crate::modules::file_browser::FileBrowserService;
use crate::modules::knowledge::KnowledgeService;
use crate::modules::network::NetworkService;
use crate::modules::parser_engines::ParserEngineService;
use crate::modules::port_processes::PortProcessService;
use crate::modules::prompts::PromptService;
use crate::modules::quick_drafts::QuickDraftService;
use crate::modules::terminal::TerminalService;
use crate::modules::translation::TranslationService;
use crate::modules::vector_databases::VectorDatabaseService;
use crate::modules::web_search::WebSearchService;
use crate::tasks::TaskRegistry;

const APP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BLOCKING_OPERATIONS: usize = 4;
const MAX_TERMINAL_SESSIONS: usize = 8;

fn block_on_with_timeout<F>(
    timeout: Duration,
    future: F,
) -> Result<F::Output, tokio::time::error::Elapsed>
where
    F: Future,
{
    tauri::async_runtime::block_on(async move { tokio::time::timeout(timeout, future).await })
}

pub struct AppState {
    pub collection_python:
        crate::modules::api_collections::python::environment::PythonEnvironmentService,
    pub collection_http: crate::modules::api_collections::http_service::CollectionHttpService,
    pub api_collections: crate::infrastructure::api_collection_repository::ApiCollectionRepository,
    pub api_capture: crate::modules::api_capture::CaptureService,
    pub persistence: Persistence,
    pub managed_databases: crate::modules::managed_databases::ManagedDatabaseService,
    pub ai: Arc<AiService>,
    pub mcp_market: crate::modules::mcp_market::McpMarketService,
    pub mcp_plugins: crate::modules::mcp_plugins::McpPluginService,
    pub ai_team: crate::modules::ai::team::TeamService,
    pub ai_chat: AiChatService,
    pub ai_transient_chat: AiTransientChatService,
    pub translation: Arc<TranslationService>,
    pub vector_databases: Arc<VectorDatabaseService>,
    pub web_search: Arc<WebSearchService>,
    pub terminal: TerminalService,
    pub terminal_assets: TerminalAssetRepository,
    pub terminal_connections: crate::modules::terminal_connections::TerminalConnectionService,
    pub files: FileBrowserService,
    pub everything: EverythingSearchService,
    pub file_search: crate::modules::file_search::FileSearchService,
    pub environment_variables: EnvironmentVariableService,
    pub network: NetworkService,
    pub parser_engines: Arc<ParserEngineService>,
    pub knowledge: KnowledgeService,
    pub knowledge_documents:
        Arc<crate::modules::knowledge::document_service::KnowledgeDocumentService>,
    pub prompts: PromptService,
    pub quick_drafts: QuickDraftService,
    pub cloud_documents: crate::modules::cloud_documents::service::CloudDocumentService,
    pub port_processes: PortProcessService,
    pub link_previews: crate::modules::ai::link_preview::LinkPreviews,
    pub view_handoffs: crate::modules::view_handoffs::ViewHandoffs,
    pub settings_operations: crate::modules::settings_operations::SettingsOperations,
    pub tasks: TaskRegistry,
    pub(crate) notifications: Arc<crate::infrastructure::task_notification_settings::NotificationSettingsFile>,
    pub blocking_slots: Arc<Semaphore>,
    pub(crate) tray_theme: Arc<crate::infrastructure::appearance_package::TrayTheme>,
    pub window_close_guard: crate::app_lifecycle::WindowCloseGuard,
    pub ui_performance: crate::modules::ui_performance::UiPerformanceService,
    #[cfg(feature = "desktop")]
    pub(crate) restoration_review: bool,
    #[cfg(feature = "desktop")]
    pub(crate) release_checks: crate::release_updates::ReleaseChecks,
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) recovery_copies: crate::recovery_copies::RecoveryCopies,
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) restore_tasks: Arc<crate::recovery_restore::RestoreTasks>,
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) portable_transfers: crate::portable_transfers::PortableTransfers,
    shutdown_started: AtomicBool,
}

impl AppState {
    pub fn new(persistence: Persistence, app_data: &Path) -> AppResult<Self> {
        let tasks = TaskRegistry::default();
        let blocking_slots = Arc::new(Semaphore::new(MAX_BLOCKING_OPERATIONS));
        let terminal_assets = TerminalAssetRepository::new(app_data);
        let managed_databases =
            crate::modules::managed_databases::ManagedDatabaseService::with_terminal_assets(
                crate::infrastructure::managed_database_repository::ManagedDatabaseRepository::new(
                    &persistence,
                    blocking_slots.clone(),
                ),
                tasks.clone(),
                blocking_slots.clone(),
                terminal_assets.clone(),
            );
        let terminal_slots = Arc::new(Semaphore::new(MAX_TERMINAL_SESSIONS));
        let terminal = TerminalService::with_session_slots(tasks.clone(), terminal_slots.clone())?;
        let terminal_connections =
            crate::modules::terminal_connections::TerminalConnectionService::with_session_slots(
                terminal_assets.clone(),
                blocking_slots.clone(),
                tasks.clone(),
                terminal_slots,
            );
        let files = FileBrowserService::new(terminal.clone());
        let everything = EverythingSearchService::new(app_data)?;
        let environment_variables = EnvironmentVariableService::new(blocking_slots.clone());
        let network = NetworkService::new(
            blocking_slots.clone(),
            NetworkSiteRepository::open(app_data),
        );
        let port_processes = PortProcessService::new(
            terminal.clone(),
            blocking_slots.clone(),
            PortMarkerRepository::open(app_data),
        )?;
        let ai = Arc::new(AiService::new(AiRepository::from_persistence(
            &persistence,
        ))?);
        let web_search = Arc::new(WebSearchService::new(
            WebSearchRepository::from_persistence(&persistence),
        )?);
        let translation = Arc::new(TranslationService::new(
            TranslationRepository::from_persistence(&persistence),
        )?);
        let vector_databases = Arc::new(VectorDatabaseService::new(
            VectorDatabaseRepository::from_persistence(&persistence),
        )?);
        let parser_engines = Arc::new(ParserEngineService::new(
            ParserEngineRepository::from_persistence(&persistence),
            app_data,
            blocking_slots.clone(),
        )?);
        let mcp_market = crate::modules::mcp_market::McpMarketService::new(
            tasks.clone(),
            blocking_slots.clone(),
            app_data,
        )?;
        let mcp_plugins = crate::modules::mcp_plugins::McpPluginService::new(
            McpPluginRepository::from_persistence(&persistence, blocking_slots.clone()),
            tasks.clone(),
            app_data,
        )?;
        let knowledge_documents =
            crate::modules::knowledge::document_service::KnowledgeDocumentService::new(
                &persistence,
                app_data,
                tasks.clone(),
                blocking_slots.clone(),
            )?;
        let ai_chat = AiChatService::new(
            &persistence,
            app_data,
            tasks.clone(),
            blocking_slots.clone(),
            Some(mcp_plugins.clone()),
        )
        .with_knowledge_documents(knowledge_documents.clone())
        .with_mcp_catalog(mcp_market.clone())
        .with_terminal_connections(terminal_connections.clone());
        ai_chat.start_memory(ai.clone());
        let ai_transient_chat = AiTransientChatService::new(tasks.clone(), blocking_slots.clone())
            .with_knowledge_documents(knowledge_documents.clone());
        let knowledge = KnowledgeService::new(
            KnowledgeRepository::from_persistence(&persistence),
            AiRepository::from_persistence(&persistence),
            VectorDatabaseRepository::from_persistence(&persistence),
            blocking_slots.clone(),
        );
        let prompts = PromptService::new(PromptRepository::from_persistence(&persistence));
        let quick_drafts = QuickDraftService::new(
            QuickDraftRepository::from_persistence(&persistence),
            blocking_slots.clone(),
        );
        let api_capture = crate::modules::api_capture::CaptureService::new(
            app_data,
            tasks.clone(),
            blocking_slots.clone(),
        );
        let api_collections =
            crate::infrastructure::api_collection_repository::ApiCollectionRepository::new(
                &persistence,
                blocking_slots.clone(),
            )
            .with_environment_path(app_data);
        let collection_python =
            crate::modules::api_collections::python::environment::PythonEnvironmentService::new(
                app_data,
                tasks.clone(),
                blocking_slots.clone(),
            );
        let collection_http =
            crate::modules::api_collections::http_service::CollectionHttpService::new(
                api_collections.clone(),
                tasks.clone(),
                blocking_slots.clone(),
                Some(api_capture.clone()),
                Some(collection_python.clone()),
            );
        Ok(Self {
            api_collections,
            collection_http,
            collection_python,
            api_capture,
            cloud_documents: crate::modules::cloud_documents::service::CloudDocumentService::new(
                app_data,
                blocking_slots.clone(),
                tasks.clone(),
            ),
            mcp_market,
            mcp_plugins,
            ai_team: crate::modules::ai::team::TeamService::new(&persistence,blocking_slots.clone(),tasks.clone(),ai_chat.clone(),ai.clone(),web_search.clone()),
            persistence,
            managed_databases,
            ai,
            ai_chat,
            ai_transient_chat,
            translation,
            vector_databases,
            web_search,
            terminal,
            terminal_assets,
            terminal_connections,
            files,
            file_search: crate::modules::file_search::FileSearchService::new(
                app_data,
                tasks.clone(),
                blocking_slots.clone(),
            ),
            everything,
            environment_variables,
            network,
            parser_engines,
            knowledge,
            prompts,
            quick_drafts,
            port_processes,
            link_previews: Default::default(),
            notifications: crate::infrastructure::task_notification_settings::NotificationSettingsFile::open(app_data),
            view_handoffs: Default::default(),
            settings_operations: Default::default(),
            tasks,
            blocking_slots,
            knowledge_documents,
            tray_theme: crate::infrastructure::appearance_package::TrayTheme::open(app_data),
            window_close_guard: crate::app_lifecycle::WindowCloseGuard::default(),
            ui_performance: crate::modules::ui_performance::UiPerformanceService::default(),
            #[cfg(feature = "desktop")]
            restoration_review: false,
            #[cfg(feature = "desktop")]
            release_checks: crate::release_updates::ReleaseChecks::default(),
            #[cfg(all(windows, feature = "desktop"))]
            recovery_copies: crate::recovery_copies::RecoveryCopies::default(),
            #[cfg(all(windows, feature = "desktop"))]
            restore_tasks: Arc::default(),
            #[cfg(all(windows, feature = "desktop"))]
            portable_transfers: crate::portable_transfers::PortableTransfers::default(),
            shutdown_started: AtomicBool::new(false),
        })
    }

    pub fn shutdown(&self) {
        self.drain_for_shutdown();
    }

    pub(crate) fn drain_for_shutdown(&self) -> bool {
        if self.shutdown_started.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.tasks.begin_shutdown();
        let deadline = Instant::now() + APP_SHUTDOWN_TIMEOUT;
        #[cfg(all(windows, feature = "desktop"))]
        self.tasks.clear_completion_sink();
        #[cfg(feature = "desktop")]
        self.release_checks.cancel();
        self.settings_operations.shutdown();
        self.link_previews.shutdown();
        self.collection_http.shutdown();
        self.collection_python.shutdown();
        self.api_collections.shutdown();
        self.api_capture.shutdown();
        self.managed_databases.shutdown();
        self.mcp_market.shutdown();
        self.mcp_plugins.shutdown();
        self.knowledge_documents.shutdown();
        self.cloud_documents.shutdown();
        self.terminal_connections.shutdown();
        self.port_processes.shutdown();
        self.network.shutdown();
        self.file_search.shutdown();
        self.everything.shutdown();
        self.files.shutdown();
        self.ai_team.shutdown();
        self.ai_chat.shutdown();
        self.ai_transient_chat.shutdown();
        self.translation.shutdown();
        self.web_search.shutdown();
        self.ai.shutdown();
        let terminals_drained = self.terminal.drain_for_shutdown();
        self.tasks.cancel_all();
        let remaining = deadline.saturating_duration_since(Instant::now());
        let close_result = (!remaining.is_zero()).then(|| {
            block_on_with_timeout(remaining, async {
                #[cfg(feature = "desktop")]
                self.release_checks.wait_for_shutdown().await;
                #[cfg(all(windows, feature = "desktop"))]
                self.recovery_copies.wait_for_shutdown().await;
                #[cfg(all(windows, feature = "desktop"))]
                self.restore_tasks.wait_for_shutdown().await;
                #[cfg(all(windows, feature = "desktop"))]
                self.portable_transfers.wait_for_shutdown().await;
                self.link_previews.wait_for_shutdown().await;
                self.collection_http.wait_for_shutdown().await;
                self.collection_python.wait_for_shutdown().await;
                self.api_collections.wait_for_shutdown().await;
                tokio::join!(
                    self.api_capture.wait_for_shutdown(),
                    self.settings_operations.wait_for_idle(),
                );
                self.blocking_slots.close();
                self.mcp_market.wait_for_shutdown().await;
                self.mcp_plugins.wait_for_shutdown().await;
                self.port_processes.wait_for_shutdown().await;
                self.terminal_connections.wait_for_shutdown().await;
                self.network.wait_for_shutdown().await;
                self.file_search.wait_for_shutdown().await;
                self.everything.wait_for_shutdown().await;
                self.ai_team.join().await;
                self.ai_chat.wait_for_shutdown().await;
                self.ai_transient_chat.wait_for_shutdown().await;
                self.knowledge_documents.wait_for_shutdown().await;
                self.cloud_documents.wait_for_shutdown().await;
                self.managed_databases.wait_for_shutdown().await;
                self.tasks.wait_for_shutdown().await;
                self.persistence.close().await;
            })
        });
        self.blocking_slots.close();
        let drained = terminals_drained && close_result.is_some_and(|result| result.is_ok())
            && self.tasks.active_counts().is_empty();
        if !drained {
            tracing::error!(
                active = ?self.tasks.active_counts(),
                "background tasks, port/process collectors, or database exceeded application shutdown deadline"
            );
        }
        drained
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_timeout_is_created_inside_the_tauri_runtime() {
        let result = block_on_with_timeout(Duration::from_secs(1), async { 42 });

        assert_eq!(result.expect("immediate future should finish"), 42);
    }
}
