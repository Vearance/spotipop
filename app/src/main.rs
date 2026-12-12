#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = spotipop_lib::run() {
        spotipop_lib::diagnostics::report(format!("Failed to launch SpotiPop: {error}"));
        std::process::exit(1);
    }
}
