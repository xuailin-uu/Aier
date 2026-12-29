#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    toolbox_file_index::run_service()
}
#[cfg(not(windows))]
fn main() {}
