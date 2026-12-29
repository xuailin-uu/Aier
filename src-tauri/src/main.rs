#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if tools_desktop_lib::infrastructure::developer_diagnostics::run_symbol_helper_if_requested() {
        return;
    }

    if let Err(error) = tools_desktop_lib::run() {
        eprintln!("failed to run Aier: {error}");
        std::process::exit(1);
    }
}
