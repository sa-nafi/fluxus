use std::sync::Arc;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

/// Application identity and UID fallback resolution.
pub mod app_identity;
/// Tauri IPC commands exposed to the frontend.
pub mod commands;
/// Network interface counter collection and parsing.
pub mod interfaces;
/// Shared serializable data types for backend and frontend contracts.
pub mod models;
/// Pure per-application socket delta aggregation and attribution engine.
pub mod per_app;
/// Socket-inode to process `(pid, start_time)` attribution.
pub mod procmap;
/// Periodic sampling loop and rate aggregation.
pub mod sampler;
/// Persisted JSON settings store.
pub mod settings;
/// Linux `NETLINK_SOCK_DIAG` TCP socket statistics collector.
pub mod sockdiag;
/// SQLite persistence for bandwidth usage deltas and history.
pub mod storage;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Initializes logging, settings, non-fatal SQLite storage, and the background sampler, then runs Fluxus.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let warnings = Arc::new(sampler::WarningState::new());

            let (settings_store, settings_warn) =
                settings::SettingsStore::load_or_default(app_data_dir.join("settings.json"));
            let settings_store = Arc::new(settings_store);
            if let Some(msg) = settings_warn {
                warnings.record("SETTINGS_FALLBACK", msg);
            }

            let initial_interval_ms = settings_store
                .get()
                .map(|s| s.sample_interval_ms)
                .unwrap_or(sampler::DEFAULT_INTERVAL_MS);

            let db_path = app_data_dir.join("fluxus.db");
            let (storage_state, writer) = match storage::UsageStorage::open(&db_path) {
                Ok(db) => {
                    let db = Arc::new(db);
                    let warn_app = app.handle().clone();
                    let warn_state = Arc::clone(&warnings);
                    let cb: storage::StorageWarningCallback = Arc::new(move |msg| {
                        sampler::emit_warning(&warn_app, &warn_state, "STORAGE_WRITE_ERROR", msg);
                    });

                    match storage::StorageWriter::spawn_with_warning(Arc::clone(&db), Some(cb)) {
                        Ok(writer) => (commands::StorageState(Some(db)), Some(Arc::new(writer))),
                        Err(err) => {
                            let msg = format!(
                                "History writer could not start ({err}); running in live-only mode."
                            );
                            tracing::warn!(error = %err, "storage writer failed to start");
                            warnings.record("STORAGE_UNAVAILABLE", msg);
                            (commands::StorageState(None), None)
                        }
                    }
                }
                Err(err) => {
                    let msg = format!(
                        "Could not open usage database ({err}); running in live-only mode."
                    );
                    tracing::warn!(error = %err, path = %db_path.display(), "SQLite unavailable");
                    warnings.record("STORAGE_UNAVAILABLE", msg);
                    (commands::StorageState(None), None)
                }
            };

            let desktop_index = Arc::new(app_identity::DesktopIndexStore::new());
            desktop_index.trigger_background_refresh();
            let icon_resolver = Arc::new(app_identity::AppIconResolver::new(Arc::clone(
                &desktop_index,
            )));

            let sampler = sampler::spawn(
                app.handle().clone(),
                initial_interval_ms,
                writer,
                Arc::clone(&warnings),
                Arc::clone(&desktop_index),
            );

            app.manage(settings_store);
            app.manage(warnings);
            app.manage(storage_state);
            app.manage(desktop_index);
            app.manage(icon_resolver);
            app.manage(sampler);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_apps_snapshot,
            commands::get_app_icon,
            commands::refresh_desktop_index,
            commands::list_interfaces,
            commands::set_sample_interval,
            commands::set_exclude_loopback,
            commands::get_warnings,
            commands::get_settings,
            commands::update_settings,
            commands::get_total_usage,
            commands::get_usage_by_day,
            commands::get_usage_by_month,
            commands::get_usage_by_interface,
            commands::get_top_apps,
            commands::get_apps_range_total,
            commands::get_app_usage_by_day,
            commands::get_app_total_usage,
            commands::export_usage,
            commands::write_export_file,
            commands::reset_usage_data
        ]);

    match builder.build(tauri::generate_context!()) {
        Ok(app) => {
            app.run(|app_handle, event| {
                if let tauri::RunEvent::Exit = event
                    && let Some(sampler) = app_handle.try_state::<sampler::SamplerHandle>()
                {
                    sampler.shutdown();
                }
            });
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to build Tauri application");
        }
    }
}
