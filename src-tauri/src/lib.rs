pub mod app;
mod app_lifecycle;
pub mod commands;
pub mod contracts;
pub mod error;
pub mod infrastructure;
pub mod modules;
pub mod tasks;

/// Pick the provider already used by russh before TLS clients are created.
pub fn install_rustls_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[cfg(feature = "binding-export")]
use std::path::Path;

#[cfg(feature = "binding-export")]
use specta_typescript::Typescript;
#[cfg(feature = "desktop")]
use tauri::Manager;
use tauri::Runtime;
use tauri_specta::{Builder, collect_commands, collect_events};

#[cfg(feature = "desktop")]
use app::AppState;
use commands::ai::{
    authorize_ai_provider, available_ai_oauth_services, cancel_ai_provider_oauth, create_ai_model,
    create_ai_provider, create_ai_provider_api_key, delete_ai_model, delete_ai_provider,
    delete_ai_provider_api_key, fetch_ai_provider_models,
    get_ai_general_settings, list_ai_models, list_ai_providers, preview_delete_ai_provider,
    probe_ai_agent_toolchain, probe_ai_provider, reorder_ai_models, reveal_ai_provider_api_key, test_ai_model,
    update_ai_general_settings, update_ai_model, update_ai_provider, update_ai_provider_api_key,
};
use commands::ai_analytics::{
    get_ai_usage_analytics, get_ai_usage_log_detail, list_ai_usage_logs, list_tray_chat_tasks,
    set_tray_chat_task_paused, stop_tray_chat_task,
};
use commands::ai_team_files::ai_team_file;
use commands::ai_team_evidence::{
    read_ai_team_tool_output_page,
    read_ai_team_diff_files,
    read_ai_team_diff_text,
    read_ai_team_diff_preview,
    read_ai_team_artifact_bytes,
    read_ai_team_artifacts,
    read_ai_team_image,
};
use commands::ai_chat::{
    append_ai_chat_message, available_ai_reply_files, cancel_ai_chat_task,
    cancel_ai_message_link_preview, cancel_ai_prediction, cancel_ai_transient_chat,
    change_ai_memory, change_ai_schedule, close_ai_web_preview, control_ai_agent_task, create_ai_chat_conversation,
    create_ai_chat_group, delete_ai_chat_conversation, delete_ai_chat_group,
    detach_ai_project_directory, expand_ai_archive, get_ai_agent_settings,
    control_ai_subagent, list_ai_chat_conversations, list_ai_chat_groups, list_ai_chat_messages,
    list_ai_generated_images, list_ai_installed_skills, list_ai_memories, list_ai_project_files,
    subscribe_ai_team, unsubscribe_ai_team, get_ai_team, read_ai_team_messages, change_ai_team,
    list_ai_remote_project_connections, list_ai_remote_project_directories,
    list_ai_schedules, list_ai_settings_skills, move_ai_chat_conversation, open_ai_message_file,
    open_ai_message_link, pick_ai_agent_scope, pick_ai_project_parent, predict_ai_message,
    prepare_ai_chat_memory, prepare_ai_chat_project, preview_ai_message_link, read_ai_agent_artifact_bytes,
    read_ai_agent_artifacts, read_ai_agent_diff_files, read_ai_agent_diff_preview,
    read_ai_agent_diff_text, read_ai_agent_image, read_ai_agent_reply_screenshot,
    read_ai_chat_attachment, read_ai_drop_file, read_ai_drop_image, read_ai_project_file,
    read_ai_tool_output_page, release_ai_chat_project, remove_ai_chat_attachment,
    rename_ai_chat_conversation, rename_ai_chat_group, save_ai_agent_settings,
    save_ai_chat_artifact, save_ai_file_source, save_ai_generated_image,
    search_ai_chat_conversations, search_ai_project_files, set_ai_chat_conversation_mode,
    set_ai_chat_conversation_model, set_ai_chat_conversation_pinned, set_ai_chat_work_directory,
    start_ai_chat_generation, start_ai_transient_chat, subscribe_ai_chat_task,
    update_ai_side_browser, upload_ai_chat_attachment,
};
use commands::api_capture::{
    acknowledge_api_capture, clear_api_capture, disconnect_api_capture, export_api_capture_curl,
    favorite_api_capture, get_api_capture, get_capture_certificate, get_capture_history,
    get_capture_history_settings, list_api_captures, list_capture_history, mutate_api_captures,
    mutate_capture_history, open_api_capture_browser, pause_api_capture, replay_api_captures,
    save_capture_history_settings, start_api_capture, stop_api_capture, subscribe_api_capture,
    trust_capture_certificate,
};
use commands::api_collections::{
    acknowledge_api_collection_requests, cancel_api_collection_python,
    clear_api_collection_cookies, clear_api_collection_python, close_api_collection_request,
    create_api_collection_node, delete_api_collection_history, disconnect_api_collection_requests,
    disconnect_api_collection_websocket, discover_api_collection_python,
    edit_api_collection_script_file, get_api_collection_definition, get_api_collection_history,
    get_api_collection_paths, get_api_collection_python, get_api_collection_response,
    get_api_collection_ws_content, get_api_collection_ws_handshake,
    list_api_collection_environments, list_api_collection_history, list_api_collection_nodes,
    list_api_collection_request_history, list_api_collection_url_suggestions,
    list_api_collection_ws_messages, mutate_api_collection_environment,
    mutate_api_collection_navigation, pick_api_collection_body_file, pick_api_collection_ws_file,
    prepare_api_collection_python, preview_api_collection_configuration,
    preview_api_collection_deletion, release_api_collection_secrets,
    save_api_collection_definition, search_api_collection_nodes, send_api_collection_websocket,
    stage_api_collection_secret, start_api_collection_request, start_api_collection_websocket,
    stop_api_collection_request, subscribe_api_collection_requests,
};
use commands::app_lifecycle::{
    ReleaseUpdateChanged, check_release_update, get_release_update_status, hide_for_ai_schedules,
    report_window_residency, sync_tray_theme, take_tray_activation, TrayActivated,
    install_release_update, list_release_history, record_frontend_performance,
    register_window_close_guard, release_window_close_guard, request_application_close,
    skip_release_update,
};
use commands::appearance_package::{export_appearance, read_appearance};
use commands::cloud_documents::{
    batch_cloud_documents, change_cloud_document, choose_cloud_library, copy_cloud_document,
    create_cloud_document, export_cloud_document, get_cloud_library, get_cloud_sync_settings,
    import_cloud_document, list_cloud_documents, migrate_cloud_drafts, read_cloud_document,
    save_cloud_document, save_cloud_sync_settings, sync_cloud_documents,
    test_cloud_sync_connection, upload_cloud_documents,
};
use commands::credential_field::read_credential_field;
use commands::developer::{
    developer_log_export, developer_log_frontend_error, developer_log_page,
    developer_log_resolve_stack, developer_log_set_enabled,
};
use commands::environment_variables::{
    delete_environment_variable, list_environment_variables, open_environment_directory,
    open_environment_settings, restore_environment_variable_change, save_environment_variable,
};
use commands::file_browser::{
    calculate_directory_size, cancel_terminal_transfer, compress_remote_entry,
    control_terminal_entry, copy_entries, copy_remote_entry, create_directory, create_file,
    create_remote_entry, delete_remote_entry, download_remote_entry, extract_remote_archive,
    format_entry_for_terminal, list_directory_entries, list_directory_page, list_file_recoveries,
    list_remote_directory_entries, move_entries, move_remote_entry, open_directory_scope,
    open_remote_directory_scope, read_remote_text_file, read_text_file, rename_entry,
    rename_remote_entry, resolve_directory_path, resolve_remote_directory_path,
    restore_trashed_entry, reveal_entry, save_remote_text_file, save_text_file,
    scp_download_remote_entry, scp_upload_remote_file, transfer_terminal_entry,
    transfer_terminal_file, trash_entries, upload_remote_directory, upload_remote_files,
};
use commands::file_manager::{
    change_file_favorite, change_recycle_bin, get_everything_status, get_file_index_status,
    list_file_drives, list_file_favorites, list_recycle_bin, list_wsl_drive_space,
    open_everything_download_page, open_file_manager_scope, read_file_item_details,
    read_file_preview, recycle_page, retry_everything_connection, run_file_entry_action,
    search_everything_files, search_file_folder, search_files, show_native_file_menu,
};
use commands::knowledge::{
    cancel_knowledge_document, create_knowledge_base, delete_knowledge_base,
    delete_knowledge_document, download_knowledge_document, download_knowledge_documents,
    duplicate_knowledge_base, get_knowledge_base_settings, get_knowledge_document_queue_progress,
    get_knowledge_document_traces, list_knowledge_bases, list_knowledge_document_traces,
    list_knowledge_documents, move_knowledge_document, move_knowledge_documents,
    preview_knowledge_document, read_knowledge_cover, read_knowledge_evidence,
    rename_knowledge_base, retry_knowledge_document, save_knowledge_base_settings,
    set_knowledge_base_favorite, set_knowledge_document_tags, update_knowledge_base,
    upload_knowledge_document,
};
use commands::managed_databases::{
    ack_database_query, aggregate_mongo_documents, browse_database_table,
    cancel_database_connection_test, cancel_database_file_task, cancel_database_query,
    close_database_connection, close_database_session, connect_database,
    control_database_transaction, copy_database_connection, delete_database_connection,
    execute_database_operation, execute_database_table_operation, execute_redis_command,
    get_database_session_status, list_connection_databases, list_database_connections,
    list_mongo_collections, list_mongo_documents, list_mongo_indexes, list_redis_keys,
    load_database_objects, load_database_operation_options, load_database_table_schema,
    mutate_mongo_collection, mutate_mongo_document, mutate_mongo_index, open_database_session,
    pick_sqlite_file, preview_database_cell, preview_database_operation,
    preview_database_table_operation, probe_database_ssh, reveal_database_password,
    save_database_connection, save_database_table, start_database_export, start_database_query,
    start_database_script, test_database_connection,
};
use commands::mcp_market::{
    authenticate_mcp_market, cached_market_page, cancel_mcp_market, fetch_all_mcp_market,
    get_mcp_market_category_counts, market_icon, open_mcp_market_repository, search_mcp_market,
    view_mcp_market_service,
};
use commands::mcp_plugins::{
    authorize_mcp_plugin, cancel_mcp_plugin_operation, get_mcp_plugin, install_mcp_plugin,
    list_mcp_agent_install_plans, list_mcp_plugins, market_installations,
    prepare_mcp_plugin_install, preview_uninstall_mcp_plugin, select_mcp_plugin_path,
    set_ai_chat_mcp_plugins, set_mcp_plugin_enabled, test_mcp_plugin_connection,
    uninstall_mcp_plugin, update_mcp_plugin,
};
use commands::network::{
    copy_saved_wifi_password, delete_network_latency_site, delete_network_speed_site,
    get_network_details, get_network_snapshot, list_network_latency_sites,
    list_network_speed_sites, list_saved_wifi_profiles, run_network_latency_tests,
    run_network_speed_tests, save_network_latency_site, save_network_speed_site,
};
use commands::parser_engines::{
    get_parser_engine_settings, install_and_test_markitdown, run_markitdown_sample_suite,
    save_markitdown_config, save_mineru_config, test_markitdown, test_mineru_connection,
    test_mineru_sample,
};
use commands::port_processes::{
    list_port_processes, open_local_service, open_process_location, port_process_changes,
    preview_process_stop, set_port_development_marker, stop_process,
};
use commands::prompts::{
    clone_prompt, create_prompt, create_prompt_category, create_prompt_tag, delete_prompt,
    delete_prompt_category, delete_prompt_tag, list_prompt_library, reorder_prompts, update_prompt,
    update_prompt_category, update_prompt_tag,
};
use commands::quick_drafts::{
    create_quick_draft, delete_quick_draft, list_quick_drafts, open_quick_draft_file,
    save_quick_draft_file, update_quick_draft,
};
use commands::terminal::{
    acknowledge_terminal_output, change_terminal_directory, close_terminal_session,
    get_ssh_session_metrics, interrupt_terminal_command, list_recent_terminal_commands,
    list_ssh_processes, list_terminal_command_blocks, list_terminal_profiles,
    record_terminal_command, resize_terminal_session, restore_terminal_workspace,
    save_terminal_command_blocks, save_terminal_workspace, start_terminal_session,
    stop_ssh_process, write_terminal_input,
};
use commands::terminal_assets::{
    cancel_terminal_asset_latency_probe, cancel_terminal_connection_test,
    discard_ssh_private_key_file, list_terminal_assets, mutate_ssh_private_key,
    mutate_terminal_asset, probe_terminal_asset_latencies, select_ssh_private_key_file,
    test_terminal_connection,
};
use commands::translation::{
    get_translation_settings, regenerate_ai_chat_translation, test_translation_provider,
    translate_text, update_translation_preferences, update_translation_provider,
};
use commands::vector_databases::{
    delete_vector_database_config, get_vector_database_settings, reveal_vector_database_secret,
    save_vector_database_config, set_default_vector_database_engine,
    test_vector_database_connection,
};
use commands::web_search::{
    get_web_search_settings, test_firecrawl, test_web_search_provider, update_firecrawl_config,
    update_web_search_preferences, update_web_search_provider,
};
use contracts::{CloudDocumentsAutoSynced, EverythingStatusChanged};
#[cfg(feature = "desktop")]
mod storage_startup;

// Specta emits a nested metadata function, so it needs a concrete runtime type.
// The Tauri handler independently infers the real runtime R for these generic commands.
#[cfg(feature = "desktop")]
type CommandMetadataRuntime = tauri::Wry;
#[cfg(all(not(feature = "desktop"), feature = "binding-export"))]
type CommandMetadataRuntime = tauri::test::MockRuntime;

pub fn specta_builder<R: Runtime>() -> Builder<R> {
    Builder::<R>::new()
        .constant(
            "DEFAULT_CHAT_CONTEXT_WINDOW",
            modules::ai::domain::DEFAULT_CHAT_CONTEXT_WINDOW,
        )
        .events(collect_events![
            EverythingStatusChanged,
            CloudDocumentsAutoSynced,
            ReleaseUpdateChanged,
            TrayActivated,
            app_lifecycle::residency::WindowResidencyChanged
        ])
        .commands(collect_commands![
            commands::task_completion::take_task_completion_activation,
            commands::task_completion::get_task_notification_settings::<CommandMetadataRuntime>,
            commands::task_completion::save_task_notification_settings::<CommandMetadataRuntime>,
            list_capture_history,
            get_capture_history,
            mutate_capture_history,
            get_capture_history_settings,
            save_capture_history_settings,
            list_api_collection_request_history,
            delete_api_collection_history,
            mutate_api_captures,
            discover_api_collection_python,
            get_api_collection_python,
            prepare_api_collection_python,
            clear_api_collection_python,
            cancel_api_collection_python,
            edit_api_collection_script_file,
            start_api_collection_websocket,
            disconnect_api_collection_websocket,
            send_api_collection_websocket,
            list_api_collection_ws_messages,
            get_api_collection_ws_content,
            get_api_collection_ws_handshake,
            pick_api_collection_ws_file,
            list_api_collection_environments,
            mutate_api_collection_environment,
            create_api_collection_node,
            get_api_collection_definition,
            list_api_collection_nodes,
            save_api_collection_definition,
            mutate_api_collection_navigation,
            get_api_collection_paths,
            search_api_collection_nodes,
            preview_api_collection_deletion,
            stage_api_collection_secret,
            release_api_collection_secrets,
            preview_api_collection_configuration,
            subscribe_api_collection_requests,
            acknowledge_api_collection_requests,
            disconnect_api_collection_requests,
            start_api_collection_request,
            pick_api_collection_body_file,
            list_api_collection_history,
            get_api_collection_history,
            list_api_collection_url_suggestions,
            clear_api_collection_cookies,
            stop_api_collection_request,
            close_api_collection_request,
            get_api_collection_response,
            export_api_capture_curl,
            open_api_capture_browser,
            replay_api_captures,
            subscribe_api_capture,
            acknowledge_api_capture,
            disconnect_api_capture,
            start_api_capture,
            stop_api_capture,
            pause_api_capture,
            clear_api_capture,
            list_api_captures,
            get_api_capture,
            favorite_api_capture,
            get_capture_certificate,
            trust_capture_certificate,
            register_window_close_guard::<CommandMetadataRuntime>,
            get_release_update_status::<CommandMetadataRuntime>,
            check_release_update::<CommandMetadataRuntime>,
            list_release_history::<CommandMetadataRuntime>,
            skip_release_update::<CommandMetadataRuntime>,
            install_release_update::<CommandMetadataRuntime>,
            export_appearance::<CommandMetadataRuntime>,
            read_appearance::<CommandMetadataRuntime>,
            record_frontend_performance::<CommandMetadataRuntime>,
            release_window_close_guard::<CommandMetadataRuntime>,
            request_application_close::<CommandMetadataRuntime>,
            browse_database_table::<CommandMetadataRuntime>,
            save_database_table::<CommandMetadataRuntime>,
            preview_database_cell::<CommandMetadataRuntime>,
            get_database_session_status::<CommandMetadataRuntime>,
            control_database_transaction::<CommandMetadataRuntime>,
            load_database_objects::<CommandMetadataRuntime>,
            load_database_operation_options::<CommandMetadataRuntime>,
            preview_database_operation::<CommandMetadataRuntime>,
            execute_database_operation::<CommandMetadataRuntime>,
            load_database_table_schema::<CommandMetadataRuntime>,
            preview_database_table_operation::<CommandMetadataRuntime>,
            execute_database_table_operation::<CommandMetadataRuntime>,
            open_database_session::<CommandMetadataRuntime>,
            start_database_query::<CommandMetadataRuntime>,
            start_database_script::<CommandMetadataRuntime>,
            start_database_export::<CommandMetadataRuntime>,
            ack_database_query::<CommandMetadataRuntime>,
            cancel_database_query::<CommandMetadataRuntime>,
            cancel_database_file_task::<CommandMetadataRuntime>,
            close_database_session::<CommandMetadataRuntime>,
            list_database_connections,
            save_database_connection::<CommandMetadataRuntime>,
            copy_database_connection,
            delete_database_connection::<CommandMetadataRuntime>,
            connect_database::<CommandMetadataRuntime>,
            close_database_connection::<CommandMetadataRuntime>,
            list_connection_databases::<CommandMetadataRuntime>,
            test_database_connection::<CommandMetadataRuntime>,
            reveal_database_password::<CommandMetadataRuntime>,
            probe_database_ssh::<CommandMetadataRuntime>,
            pick_sqlite_file::<CommandMetadataRuntime>,
            cancel_database_connection_test::<CommandMetadataRuntime>,
            list_redis_keys::<CommandMetadataRuntime>,
            execute_redis_command::<CommandMetadataRuntime>,
            list_mongo_collections::<CommandMetadataRuntime>,
            mutate_mongo_collection::<CommandMetadataRuntime>,
            list_mongo_documents::<CommandMetadataRuntime>,
            aggregate_mongo_documents::<CommandMetadataRuntime>,
            mutate_mongo_document::<CommandMetadataRuntime>,
            list_mongo_indexes::<CommandMetadataRuntime>,
            mutate_mongo_index::<CommandMetadataRuntime>,
            authenticate_mcp_market::<CommandMetadataRuntime>,
            cancel_mcp_market::<CommandMetadataRuntime>,
            fetch_all_mcp_market::<CommandMetadataRuntime>,
            search_mcp_market::<CommandMetadataRuntime>,
            market_icon::<CommandMetadataRuntime>,
            cached_market_page::<CommandMetadataRuntime>,
            view_mcp_market_service::<CommandMetadataRuntime>,
            open_mcp_market_repository::<CommandMetadataRuntime>,
            get_mcp_market_category_counts::<CommandMetadataRuntime>,
            prepare_mcp_plugin_install::<CommandMetadataRuntime>,
            install_mcp_plugin::<CommandMetadataRuntime>,
            set_ai_chat_mcp_plugins::<CommandMetadataRuntime>,
            list_mcp_agent_install_plans::<CommandMetadataRuntime>,
            list_mcp_plugins::<CommandMetadataRuntime>,
            market_installations::<CommandMetadataRuntime>,
            get_mcp_plugin::<CommandMetadataRuntime>,
            update_mcp_plugin::<CommandMetadataRuntime>,
            set_mcp_plugin_enabled::<CommandMetadataRuntime>,
            test_mcp_plugin_connection::<CommandMetadataRuntime>,
            authorize_mcp_plugin::<CommandMetadataRuntime>,
            select_mcp_plugin_path::<CommandMetadataRuntime>,
            preview_uninstall_mcp_plugin::<CommandMetadataRuntime>,
            uninstall_mcp_plugin::<CommandMetadataRuntime>,
            cancel_mcp_plugin_operation::<CommandMetadataRuntime>,
            read_credential_field::<CommandMetadataRuntime>,
            developer_log_export::<CommandMetadataRuntime>,
            developer_log_frontend_error::<CommandMetadataRuntime>,
            developer_log_page::<CommandMetadataRuntime>,
            developer_log_resolve_stack::<CommandMetadataRuntime>,
            developer_log_set_enabled::<CommandMetadataRuntime>,
            list_tray_chat_tasks,
            set_tray_chat_task_paused,
            stop_tray_chat_task,
            get_ai_usage_analytics,
            list_ai_usage_logs,
            get_ai_usage_log_detail,
            get_ai_general_settings,
            probe_ai_agent_toolchain,
            update_ai_general_settings,
            list_ai_providers,
            available_ai_oauth_services,
            authorize_ai_provider::<CommandMetadataRuntime>,
            cancel_ai_provider_oauth::<CommandMetadataRuntime>,
            create_ai_provider,
            update_ai_provider,
            reveal_ai_provider_api_key,
            create_ai_provider_api_key,
            update_ai_provider_api_key,
            delete_ai_provider_api_key,
            preview_delete_ai_provider,
            delete_ai_provider,
            probe_ai_provider,
            fetch_ai_provider_models,
            test_ai_model,
            list_ai_models,
            create_ai_model,
            update_ai_model,
            delete_ai_model,
            reorder_ai_models,
            list_ai_schedules,
            change_ai_schedule,
            hide_for_ai_schedules::<CommandMetadataRuntime>,
            commands::api_capture::detach_api_capture::<CommandMetadataRuntime>,
            commands::api_capture::close_detached_api_capture::<CommandMetadataRuntime>,
            commands::ai_chat::detach_ai_chat_task,
            commands::ai_chat::subscribe_ai_transient_chat,
            commands::ai_chat::detach_ai_transient_chat,
            commands::ai_chat::close_ai_transient_chat,
            commands::ai_chat::save_ai_chat_view,
            commands::ai_chat::read_ai_chat_view,
            commands::file_browser::get_terminal_transfer,
            commands::file_browser::subscribe_terminal_transfer,
            commands::file_browser::unsubscribe_terminal_transfer,
            commands::view_handoffs::store_view_handoff::<CommandMetadataRuntime>,
            commands::view_handoffs::read_view_handoff::<CommandMetadataRuntime>,
            commands::view_handoffs::release_view_handoff::<CommandMetadataRuntime>,
            commands::view_handoffs::resolve_view_entries::<CommandMetadataRuntime>,
            commands::settings_operations::start_settings_operation::<CommandMetadataRuntime>,
            commands::settings_operations::read_settings_operation::<CommandMetadataRuntime>,
            commands::settings_operations::cancel_settings_operation::<CommandMetadataRuntime>,
            commands::settings_operations::release_settings_operation::<CommandMetadataRuntime>,
            commands::managed_databases::detach_database_file_task::<CommandMetadataRuntime>,
            commands::managed_databases::resume_database_file_task::<CommandMetadataRuntime>,
            commands::app_lifecycle::take_deferred_draft_exit::<CommandMetadataRuntime>,
            commands::api_collections::detach_collection_observer,
            commands::api_collections::resume_collection_observer,
            commands::view_handoffs::resolve_cloud_view::<CommandMetadataRuntime>,
            report_window_residency::<CommandMetadataRuntime>,
            sync_tray_theme::<CommandMetadataRuntime>,
            take_tray_activation::<CommandMetadataRuntime>,
            list_ai_chat_groups,
            prepare_ai_chat_project,
            search_ai_project_files::<CommandMetadataRuntime>,
            list_ai_project_files::<CommandMetadataRuntime>,
            read_ai_drop_file::<CommandMetadataRuntime>,
            read_ai_drop_image::<CommandMetadataRuntime>,
            read_ai_project_file::<CommandMetadataRuntime>,
            save_ai_file_source::<CommandMetadataRuntime>,
            release_ai_chat_project,
            pick_ai_agent_scope::<CommandMetadataRuntime>,
            set_ai_chat_work_directory::<CommandMetadataRuntime>,
            detach_ai_project_directory,
            pick_ai_project_parent::<CommandMetadataRuntime>,
            subscribe_ai_team::<CommandMetadataRuntime>,
            unsubscribe_ai_team::<CommandMetadataRuntime>,
            get_ai_team::<CommandMetadataRuntime>,
            change_ai_team::<CommandMetadataRuntime>,
            read_ai_team_messages::<CommandMetadataRuntime>,
            ai_team_file::<CommandMetadataRuntime>,
            list_ai_remote_project_connections,
            list_ai_remote_project_directories,
            create_ai_chat_group,
            rename_ai_chat_group,
            delete_ai_chat_group,
            list_ai_chat_conversations,
            list_ai_memories,
            prepare_ai_chat_memory,
            change_ai_memory,
            search_ai_chat_conversations,
            create_ai_chat_conversation,
            rename_ai_chat_conversation,
            move_ai_chat_conversation,
            set_ai_chat_conversation_pinned,
            set_ai_chat_conversation_model,
            set_ai_chat_conversation_mode,
            delete_ai_chat_conversation,
            control_ai_subagent::<CommandMetadataRuntime>,
            list_ai_chat_messages,
            read_ai_team_tool_output_page::<CommandMetadataRuntime>,
            read_ai_team_diff_files::<CommandMetadataRuntime>,
            read_ai_team_diff_text::<CommandMetadataRuntime>,
            read_ai_team_diff_preview::<CommandMetadataRuntime>,
            read_ai_team_artifact_bytes::<CommandMetadataRuntime>,
            read_ai_team_artifacts::<CommandMetadataRuntime>,
            read_ai_team_image::<CommandMetadataRuntime>,
            read_ai_tool_output_page,
            read_ai_agent_diff_files,
            read_ai_agent_diff_text,
            read_ai_agent_diff_preview,
            read_ai_agent_image,
            read_ai_agent_artifacts,
            read_ai_agent_artifact_bytes::<CommandMetadataRuntime>,
            save_ai_chat_artifact::<CommandMetadataRuntime>,
            expand_ai_archive::<CommandMetadataRuntime>,
            available_ai_reply_files::<CommandMetadataRuntime>,
            list_ai_installed_skills,
            list_ai_settings_skills::<CommandMetadataRuntime>,
            read_ai_agent_reply_screenshot,
            list_ai_generated_images,
            append_ai_chat_message,
            upload_ai_chat_attachment,
            remove_ai_chat_attachment,
            read_ai_chat_attachment,
            save_ai_generated_image::<CommandMetadataRuntime>,
            start_ai_chat_generation,
            subscribe_ai_chat_task,
            cancel_ai_chat_task,
            control_ai_agent_task,
            get_ai_agent_settings::<CommandMetadataRuntime>,
            save_ai_agent_settings::<CommandMetadataRuntime>,
            open_ai_message_file::<CommandMetadataRuntime>,
            open_ai_message_link::<CommandMetadataRuntime>,
            preview_ai_message_link::<CommandMetadataRuntime>,
            cancel_ai_message_link_preview::<CommandMetadataRuntime>,
            close_ai_web_preview::<CommandMetadataRuntime>,
            update_ai_side_browser::<CommandMetadataRuntime>,
            predict_ai_message,
            cancel_ai_prediction,
            start_ai_transient_chat,
            cancel_ai_transient_chat,
            list_environment_variables,
            save_environment_variable,
            delete_environment_variable,
            open_environment_directory,
            open_environment_settings,
            restore_environment_variable_change,
            list_terminal_profiles,
            list_terminal_assets,
            mutate_terminal_asset,
            probe_terminal_asset_latencies,
            cancel_terminal_asset_latency_probe,
            test_terminal_connection,
            cancel_terminal_connection_test,
            select_ssh_private_key_file,
            discard_ssh_private_key_file,
            mutate_ssh_private_key,
            restore_terminal_workspace,
            save_terminal_workspace,
            start_terminal_session::<CommandMetadataRuntime>,
            get_ssh_session_metrics,
            list_ssh_processes,
            stop_ssh_process,
            write_terminal_input,
            acknowledge_terminal_output,
            resize_terminal_session,
            interrupt_terminal_command,
            change_terminal_directory,
            close_terminal_session,
            save_terminal_command_blocks,
            list_terminal_command_blocks,
            list_recent_terminal_commands,
            record_terminal_command,
            get_translation_settings,
            update_translation_provider,
            update_translation_preferences,
            test_translation_provider,
            translate_text,
            regenerate_ai_chat_translation,
            open_directory_scope,
            open_remote_directory_scope,
            list_directory_entries,
            list_directory_page::<CommandMetadataRuntime>,
            list_remote_directory_entries::<CommandMetadataRuntime>,
            resolve_directory_path,
            resolve_remote_directory_path,
            download_remote_entry,
            transfer_terminal_entry::<CommandMetadataRuntime>,
            control_terminal_entry::<CommandMetadataRuntime>,
            transfer_terminal_file,
            cancel_terminal_transfer,
            upload_remote_files,
            upload_remote_directory,
            scp_download_remote_entry,
            scp_upload_remote_file,
            compress_remote_entry,
            extract_remote_archive,
            create_remote_entry,
            rename_remote_entry,
            delete_remote_entry,
            copy_remote_entry,
            move_remote_entry,
            read_remote_text_file,
            save_remote_text_file,
            calculate_directory_size,
            read_text_file,
            save_text_file,
            create_file,
            create_directory,
            rename_entry,
            copy_entries,
            move_entries,
            trash_entries,
            restore_trashed_entry,
            list_file_recoveries,
            reveal_entry,
            format_entry_for_terminal,
            list_file_drives,
            list_file_favorites,
            run_file_entry_action::<CommandMetadataRuntime>,
            show_native_file_menu::<CommandMetadataRuntime>,
            search_file_folder::<CommandMetadataRuntime>,
            search_files::<CommandMetadataRuntime>,
            get_file_index_status::<CommandMetadataRuntime>,
            change_file_favorite,
            read_file_item_details,
            list_wsl_drive_space,
            list_recycle_bin,
            recycle_page,
            change_recycle_bin,
            open_file_manager_scope,
            get_everything_status,
            retry_everything_connection,
            open_everything_download_page,
            search_everything_files,
            read_file_preview,
            get_knowledge_base_settings,
            save_knowledge_base_settings,
            get_knowledge_document_traces,
            list_knowledge_document_traces,
            move_knowledge_document,
            download_knowledge_document,
            move_knowledge_documents,
            download_knowledge_documents,
            get_knowledge_document_queue_progress,
            list_knowledge_documents,
            upload_knowledge_document,
            preview_knowledge_document, read_knowledge_evidence,
            delete_knowledge_document,
            cancel_knowledge_document,
            retry_knowledge_document,
            set_knowledge_document_tags,
            list_knowledge_bases,
            create_knowledge_base,
            update_knowledge_base,
            rename_knowledge_base,
            duplicate_knowledge_base,
            set_knowledge_base_favorite,
            read_knowledge_cover,
            delete_knowledge_base,
            list_prompt_library,
            create_prompt,
            update_prompt,
            clone_prompt,
            delete_prompt,
            reorder_prompts,
            create_prompt_category,
            update_prompt_category,
            delete_prompt_category,
            create_prompt_tag,
            update_prompt_tag,
            delete_prompt_tag,
            list_quick_drafts,
            get_cloud_library,
            choose_cloud_library,
            list_cloud_documents,
            read_cloud_document,
            create_cloud_document,
            save_cloud_document,
            change_cloud_document,
            migrate_cloud_drafts,
            copy_cloud_document,
            batch_cloud_documents,
            import_cloud_document,
            upload_cloud_documents,
            export_cloud_document,
            get_cloud_sync_settings,
            save_cloud_sync_settings,
            test_cloud_sync_connection,
            sync_cloud_documents,
            create_quick_draft,
            update_quick_draft,
            delete_quick_draft,
            open_quick_draft_file,
            save_quick_draft_file,
            list_port_processes,
            port_process_changes,
            set_port_development_marker,
            preview_process_stop,
            stop_process,
            open_local_service,
            open_process_location,
            get_network_snapshot,
            get_network_details,
            list_network_speed_sites,
            save_network_speed_site,
            delete_network_speed_site,
            run_network_speed_tests,
            run_network_latency_tests,
            list_network_latency_sites,
            save_network_latency_site,
            delete_network_latency_site,
            list_saved_wifi_profiles,
            copy_saved_wifi_password::<CommandMetadataRuntime>,
            get_web_search_settings,
            update_web_search_provider,
            test_web_search_provider,
            update_web_search_preferences,
            update_firecrawl_config,
            test_firecrawl,
            get_parser_engine_settings,
            save_markitdown_config,
            save_mineru_config,
            test_markitdown,
            install_and_test_markitdown::<CommandMetadataRuntime>,
            test_mineru_connection,
            test_mineru_sample::<CommandMetadataRuntime>,
            run_markitdown_sample_suite,
            get_vector_database_settings,
            save_vector_database_config,
            test_vector_database_connection,
            reveal_vector_database_secret,
            set_default_vector_database_engine,
            delete_vector_database_config,
        ])
        // Durations and file sizes are bounded well below JavaScript's safe integer range.
        .dangerously_cast_bigints_to_number()
}

#[cfg(feature = "binding-export")]
pub fn export_bindings(path: &Path) -> Result<(), String> {
    specta_builder::<tauri::test::MockRuntime>()
        .export(Typescript::default(), path)
        .map_err(|error| error.to_string())?;
    let generated = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    std::fs::write(path, format!("{}\n", generated.trim_end())).map_err(|error| error.to_string())
}

#[cfg(feature = "desktop")]
const TOKIO_WORKER_STACK_SIZE: usize = 8 * 1024 * 1024;

#[cfg(feature = "desktop")]
fn install_tokio_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    // Deep Agent/Skill async state machines in Debug builds can approach Tokio's default 2 MiB
    // worker stack. Reserve 8 MiB (committed lazily on demand by the OS) alongside future boxing.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(TOKIO_WORKER_STACK_SIZE)
        .build()?;
    tauri::async_runtime::set(runtime.handle().clone());
    Ok(runtime)
}

#[cfg(feature = "desktop")]
mod release_updates;
#[cfg(all(windows, feature = "desktop"))]
mod recovery_copies;
#[cfg(all(windows, feature = "desktop"))]
mod recovery_restore;
#[cfg(all(windows, feature = "desktop"))]
mod portable_transfers;

#[cfg(feature = "desktop")]
pub(crate) fn application_data_dir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> tauri::Result<std::path::PathBuf> {
    #[cfg(windows)]
    if let Some(root) = infrastructure::desktop_profile::headless_validation_root(app.config()) {
        return Ok(root);
    }
    app.path().app_data_dir()
}

#[cfg(feature = "desktop")]
fn report_storage_startup_failure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    error: &crate::error::AppErrorDto,
) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    tracing::error!(
        target: "app::storage",
        code = %error.code,
        request_id = %error.request_id,
        "application storage startup failed"
    );
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    let handle = app.clone();
    let dialog = app
        .dialog()
        .message(format!(
            "{}\n\n错误码 {}\n请求编号 {}",
            error.message, error.code, error.request_id
        ))
        .title("Aier无法打开本地数据")
        .kind(MessageDialogKind::Error);
    #[cfg(windows)]
    {
        use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogResult};
        const OPEN: &str = "打开恢复点目录";
        const EXPORT: &str = "导出存储诊断";
        const RETRY: &str = "重试启动";
        let busy = error.code == "storage.profile_busy";
        let recovery = application_data_dir(app).ok().map(|root| root.join("database-recovery")).filter(|path| {
            infrastructure::cloud_document_files::ensure_safe_path(path).is_ok() && path.is_dir()
        });
        let diagnostic = infrastructure::storage_startup_diagnostics::StartupDiagnostic::new(
            error, app.package_info().version.to_string(), recovery.is_some(),
        );
        let buttons = if busy {
            MessageDialogButtons::YesNoCancelCustom(RETRY.into(), EXPORT.into(), "退出".into())
        } else if recovery.is_some() {
            MessageDialogButtons::YesNoCancelCustom(OPEN.into(), EXPORT.into(), "退出".into())
        } else {
            MessageDialogButtons::OkCancelCustom(EXPORT.into(), "退出".into())
        };
        dialog
            .buttons(buttons)
            .show_with_result(move |choice| {
                if busy && matches!(&choice, MessageDialogResult::Custom(action) if action == RETRY) {
                    handle.request_restart();
                    return;
                }
                if matches!(&choice, MessageDialogResult::Custom(action) if action == EXPORT) {
                    export_storage_startup_diagnostic(&handle, diagnostic);
                    return;
                }
                if matches!(choice, MessageDialogResult::Custom(action) if action == OPEN)
                    && let Some(recovery) = recovery
                {
                    recovery_restore::show_startup_recovery(&handle, recovery);
                    return;
                }
                handle.exit(1);
            });
    }
    #[cfg(not(windows))]
    dialog.show(move |_| handle.exit(1));
}

#[cfg(all(windows, feature = "desktop"))]
fn export_storage_startup_diagnostic<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    diagnostic: infrastructure::storage_startup_diagnostics::StartupDiagnostic,
) {
    use tauri_plugin_dialog::{DialogExt, FilePath, MessageDialogKind};

    let handle = app.clone();
    app.dialog().file().set_title("保存存储诊断")
        .set_file_name(diagnostic.file_name())
        .add_filter("存储诊断", &["json"])
        .save_file(move |destination| {
            let Some(FilePath::Path(destination)) = destination else { handle.exit(1); return; };
            tauri::async_runtime::spawn(async move {
                let (message, kind) = match tokio::task::spawn_blocking(move || diagnostic.save(&destination)).await {
                    Ok(Ok(())) => ("存储诊断已保存。".into(), MessageDialogKind::Info),
                    Ok(Err(error)) => (format!("{}\n\n错误码 {}", error.message, error.code), MessageDialogKind::Warning),
                    Err(_) => ("存储诊断写入失败。".into(), MessageDialogKind::Warning),
                };
                let exit = handle.clone();
                handle.dialog().message(message).title("存储诊断").kind(kind).show(move |_| exit.exit(1));
            });
        });
}

#[cfg(feature = "desktop")]
pub fn run() -> tauri::Result<()> {
    use modules::ui_performance::{native_stage, process_started_at};
    let process_started = process_started_at();
    #[cfg(windows)]
    let admin_restart = match infrastructure::platform::windows::administrator::wait_for_restart() {
        Some(false) => return Ok(()),
        result => result.is_some(),
    };
    let context = tauri::generate_context!();
    #[cfg(windows)]
    let background = std::env::args_os().nth(1).is_some_and(|arg| arg == "--background");
    #[cfg(windows)]
    let context = {
        let mut context = context;
        if background && let Some(main) = context.config_mut().app.windows.iter_mut().find(|c| c.label == "main") {
            main.create = false;
        }
        context
    };
    #[cfg(windows)]
    if std::env::args_os().nth(1).is_some_and(|argument| argument == "--aier-update-handoff") {
        let status = release_updates::handoff::run(context.config(), &context.package_info().version.to_string());
        if status != 0 {
            std::process::exit(status);
        }
        return Ok(());
    }
    let _runtime = install_tokio_runtime()?;
    install_rustls_crypto_provider();
    let bindings_started = std::time::Instant::now();
    let bindings = specta_builder::<tauri::Wry>();
    let bindings_duration = bindings_started.elapsed();
    let event_bindings = bindings.clone();
    let builder = modules::file_browser::media::register(tauri::Builder::default());
    #[cfg(windows)]
    let builder = builder.on_page_load(|view, page| {
        if view.label() == "main" && matches!(page.event(), tauri::webview::PageLoadEvent::Started)
        {
            infrastructure::platform::windows::side_browser::native::clear();
        }
    });
    let builder = if release_updates::configured_page(context.config()).is_some() {
        builder.plugin(tauri_plugin_updater::Builder::new().build())
    } else {
        builder
    };
    let invoke_handler = bindings.invoke_handler();
    let (publish_storage, storage) = std::sync::mpsc::sync_channel(1);
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(move |invoke| {
            infrastructure::developer_diagnostics::command_dispatched(invoke.message.command());
            invoke_handler(invoke)
        })
        .setup(move |app| {
            event_bindings.mount_events(app);
            #[cfg(windows)]
            let restore_tasks = {
                let tasks = std::sync::Arc::new(recovery_restore::RestoreTasks::default());
                app.manage(tasks.clone());
                tasks
            };
            let wait = std::time::Instant::now();
            let storage_startup::StartupStorage {
                app_data, profile, log_runtime, restoration, persistence, backup,
            } = match storage.recv().unwrap_or_else(|_| Err(crate::error::AppErrorDto::new(
                "storage.startup_interrupted", "应用数据初始化意外中断",
            ))) {
                Ok(storage) => storage,
                Err(error) => {
                    report_storage_startup_failure(app.handle(), &error);
                    return Ok(());
                }
            };
            native_stage("storage_wait", wait);
            if let Some(runtime) = log_runtime {
                app.manage(runtime);
            }
            #[cfg(windows)]
            app_lifecycle::report_scheduled_backup(app.handle(), &app_data, backup);
            #[cfg(not(windows))]
            let _ = backup;
            app.manage(profile);
            let state_started = std::time::Instant::now();
            let mut state = AppState::new(persistence, &app_data)?;
            app.manage(tasks::TaskCompletionNavigation::default());
            #[cfg(windows)]
            infrastructure::platform::windows::task_notifications::install(&state.tasks, app.handle().clone(), state.notifications.clone());
            state.restoration_review = restoration.1;
            #[cfg(windows)]
            { state.restore_tasks = restore_tasks; }
            native_stage("services", state_started);
            let proxy_started = std::time::Instant::now();
            if !state.restoration_review && let Err(e) = tauri::async_runtime::block_on(state.api_capture.recover_proxy()) {
                tracing::error!(code = %e.code, "Capture system proxy recovery failed");
            }
            native_stage("proxy_recovery", proxy_started);
            state.collection_http.set_app_handle(app.handle().clone());
            state.everything.set_app_handle(app.handle().clone());
            state.quick_drafts.set_app_handle(app.handle().clone());
            state.cloud_documents.set_app_handle(app.handle().clone());
            state.managed_databases.set_app_handle(app.handle().clone());
            state
                .knowledge_documents
                .set_app_handle(app.handle().clone());
            let recovery_started = std::time::Instant::now();
            if !state.restoration_review {
                tauri::async_runtime::block_on(state.ai_chat.recover_interrupted())?;
            }
            native_stage("chat_recovery", recovery_started);
            state
                .terminal_connections
                .set_dialog_app(app.handle().clone());
            state.mcp_plugins.set_app_handle(app.handle().clone());
            if !state.restoration_review {
                tauri::async_runtime::block_on(state.ai_chat.resume_agent_tasks(state.ai.clone()))?;
            }
            app.manage(state);
            #[cfg(windows)]
            if background {
                app_lifecycle::start_background(app.handle())?;
            }
            #[cfg(windows)]
            if let Some(id) = restoration.0 {
                recovery_restore::report_completed(app.handle(), id);
            }
            native_stage("setup_complete", process_started);
            Ok(())
        })
        .build(context)?;

    // Tauri builds configured windows before setup. Open the profile once in parallel,
    // then join it in setup before exposing any database-backed service.
    let directory = application_data_dir(app.handle()).map_err(|_| crate::error::AppErrorDto::new(
        "storage.profile_path", "Windows 未提供可用的应用数据目录",
    ));
    tauri::async_runtime::spawn_blocking(move || {
        let result = directory.and_then(|path| storage_startup::open(path, bindings_duration));
        let _ = publish_storage.send(result);
    });
    app.run(move |handle, event| {
        if handle.try_state::<AppState>().is_none() {
            return;
        }
        if matches!(&event, tauri::RunEvent::Ready) {
            native_stage("native_ready", process_started_at());
            let state = handle.state::<AppState>();
            state.release_checks.start(handle.clone());
            #[cfg(windows)]
            if admin_restart && !state.restoration_review {
                // Resume the same native cache even if startup opens the overview.
                if let Err(error) = state.file_search.status(false) {
                    tracing::warn!(code = %error.code, "native index could not resume after restart");
                }
            }
            if !state.restoration_review {
                state.managed_databases.start_auto_connect("main".into());
                state.cloud_documents.start_auto_sync();
                let app = handle.clone();
                state
                    .ai_chat
                    .start_scheduler(state.ai.clone(), state.web_search.clone(), move || {
                        use tauri::Emitter;
                        let _ = app.emit_to("main", "ai-schedules-changed", ());
                    });
            }
        }
        #[cfg(windows)]
        {
            let state = handle.state::<AppState>();
            let owner = &state.window_close_guard;
            match &event {
                tauri::RunEvent::ExitRequested {
                    api, code: None, ..
                } if owner.sleeping() => {
                    api.prevent_exit();
                    return;
                }
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } if label == "main" && app_lifecycle::on_released(handle) => return,
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Resized(_),
                    ..
                } if label == "main" => app_lifecycle::resized(handle),
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } if label == "main" && !owner.is_registered() && !owner.consume_exit() => {
                    api.prevent_close();
                    if let Some(main) = handle.get_webview_window("main") {
                        let _ = app_lifecycle::hide_in_tray(&main);
                    }
                    return;
                }
                _ => {}
            }
        }
        let should_shutdown = match &event {
            tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. } => true,
            tauri::RunEvent::WindowEvent { label, event, .. } => {
                label == "main"
                    && match event {
                        tauri::WindowEvent::CloseRequested { .. } => !handle
                            .state::<AppState>()
                            .window_close_guard
                            .is_registered(),
                        tauri::WindowEvent::Destroyed => true,
                        _ => false,
                    }
            }
            _ => false,
        };
        if should_shutdown {
            #[cfg(windows)]
            {
                infrastructure::platform::windows::tray_popup::dismiss();
                handle.state::<AppState>().window_close_guard.stop_idle();
                infrastructure::platform::windows::side_browser::native::clear();
            }
            let state = handle.state::<AppState>();
            state.shutdown();
        }
    });
    Ok(())
}
