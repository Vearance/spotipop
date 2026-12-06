pub mod domain;
pub mod playback;

use std::sync::Mutex;
use std::time::Instant;

use playback::PlaybackState;

#[derive(Default)]
pub struct AppState(Mutex<PlaybackState>);

#[tauri::command]
fn get_connection_status(state: tauri::State<'_, AppState>) -> String {
    match state.0.lock() {
        Ok(playback) => playback.connection_status(Instant::now()).to_owned(),
        Err(_) => "unavailable".to_owned(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![get_connection_status])
        .run(tauri::generate_context!())
}
