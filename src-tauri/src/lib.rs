use tracing_subscriber::EnvFilter;

/// Tauri IPC commands exposed to the frontend.
pub mod commands;
/// Network interface counter collection and parsing.
pub mod interfaces;
/// Shared serializable data types for backend and frontend contracts.
pub mod models;
/// Periodic 1 Hz sampling loop and rate aggregation.
pub mod sampler;
/// SQLite persistence for bandwidth usage deltas and history.
pub mod storage;

fn init_tracing() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Initializes logging and runs the Fluxus Tauri application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
