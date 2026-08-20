fn main() {
    const COMMANDS: &[&str] = &[
        "list_terminal_profiles",
        "restore_terminal_workspace",
        "save_terminal_workspace",
        "start_terminal_session",
        "write_terminal_input",
        "resize_terminal_session",
        "interrupt_terminal_command",
        "change_terminal_directory",
        "close_terminal_session",
        "save_terminal_command_blocks",
        "list_terminal_command_blocks",
        "list_recent_terminal_commands",
        "record_terminal_command",
        "open_directory_scope",
        "list_directory_entries",
        "resolve_directory_path",
        "calculate_directory_size",
        "read_text_file",
        "save_text_file",
        "create_file",
        "create_directory",
        "rename_entry",
        "copy_entries",
        "move_entries",
        "trash_entries",
        "restore_trashed_entry",
        "list_file_recoveries",
        "reveal_entry",
        "format_entry_for_terminal",
    ];

    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    tauri_build::try_build(attributes).expect("failed to build Tauri application metadata");
}
