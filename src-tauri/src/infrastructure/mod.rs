pub(crate) mod ai_agent_repository;
pub(crate) mod ai_agent_settings;
pub(crate) mod ai_chat_branch_repository;
pub(crate) mod ai_memory_repository;
pub mod ai_repository;
pub(crate) mod ai_schedule_file;
pub(crate) mod ai_team_repository;
pub(crate) mod ai_scope_repository;
pub mod api_collection_repository;
pub(crate) mod appearance_package;
pub mod capture_history_repository;
pub mod cloud_document_files;
pub mod cloud_document_repository;
pub(crate) mod cloud_document_transfer;
pub(crate) mod cloud_document_upload;
pub(crate) mod cloud_sync_rate_limit;
pub(crate) mod cloud_sync_settings;
mod credential_tests;
pub mod database;
#[cfg(any(feature = "desktop", test))]
pub(crate) mod desktop_profile;
pub mod knowledge_document_repository;
pub mod knowledge_repository;
pub mod knowledge_vector_repository;
#[cfg(any(feature = "desktop", test))]
pub mod logging;
pub mod developer_diagnostics;
#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) mod storage_startup_diagnostics;
pub mod managed_database_repository;
pub mod mcp_market_cache;
pub mod mcp_market_http;
pub mod mcp_plugin_repository;
pub mod network_site_repository;
pub mod parser_engine_repository;
pub mod platform;
pub mod port_marker_repository;
pub mod process_job;
pub mod prompt_repository;
pub mod protection;
pub mod quick_draft_repository;
pub mod ssh;
pub(crate) mod task_notification_settings;
pub mod terminal_asset_repository;
pub mod translation_repository;
pub mod vector_database_repository;
pub mod web_search_repository;

pub mod cloud_document_activity;
