// Prevents an additional console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = spotipop_lib::run() {
        eprintln!("Failed to launch SpotiPop: {error}");
        std::process::exit(1);
    }
}
