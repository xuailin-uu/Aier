#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = tools_desktop_lib::run() {
        eprintln!("failed to run developer toolbox: {error}");
        std::process::exit(1);
    }
}
