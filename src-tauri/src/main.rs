#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = tools_desktop_lib::run() {
        eprintln!("failed to run Aier: {error}");
        std::process::exit(1);
    }
}
