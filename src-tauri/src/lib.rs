use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum ConnectionStatus {
    WaitingForSpotify,
}

#[tauri::command]
fn get_connection_status() -> ConnectionStatus {
    ConnectionStatus::WaitingForSpotify
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_connection_status])
        .run(tauri::generate_context!())
}
