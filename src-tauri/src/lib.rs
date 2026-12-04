use std::sync::Arc;

use tauri::Manager;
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

/// Initializes logging, opens SQLite storage, starts the background sampler, and runs Fluxus.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let db_path = app_data_dir.join("fluxus.db");
            let db = Arc::new(storage::UsageStorage::open(&db_path)?);
            let writer = Arc::new(storage::StorageWriter::spawn(Arc::clone(&db))?);
            let sampler = sampler::spawn(app.handle().clone(), Some(writer));

            app.manage(db);
            app.manage(sampler);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::list_interfaces,
            commands::set_sample_interval,
            commands::get_total_usage,
            commands::get_usage_by_day,
            commands::get_usage_by_month,
            commands::get_usage_by_interface,
            commands::export_usage,
            commands::write_export_file
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(sampler) = app_handle.try_state::<sampler::SamplerHandle>()
            {
                sampler.shutdown();
            }
        });
}
