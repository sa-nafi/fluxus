use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

/// Application identity and UID fallback resolution.
pub mod app_identity;
/// Data cap period math, threshold evaluation, and rate alert tracking.
pub mod caps;
/// Tauri IPC commands exposed to the frontend.
pub mod commands;
/// Local IP address-to-interface mapping via `getifaddrs`.
pub mod ifaddrs;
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

const DAILY_PRUNE_INTERVAL: Duration = Duration::from_secs(86_400);

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Initializes logging, settings, non-fatal SQLite storage, and the background sampler, then runs Fluxus.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    #[allow(deprecated)]
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let app_config_dir = app.path().app_config_dir()?;
            let warnings = Arc::new(sampler::WarningState::new());

            let config_settings_path = app_config_dir.join("settings.json");
            let legacy_settings_path = app_data_dir.join("settings.json");
            let (settings_store, settings_warnings) = settings::SettingsStore::load_or_migrate(
                config_settings_path,
                Some(&legacy_settings_path),
            );
            let settings_store = Arc::new(settings_store);
            for warn in settings_warnings {
                warnings.record(warn.code, warn.message);
            }

            let initial_settings = settings_store.get().unwrap_or_default();

            let db_path = app_data_dir.join("fluxus.db");
            match storage::apply_staged_restore(&db_path) {
                Ok(true) => {
                    tracing::info!(path = %db_path.display(), "applied staged database restore on startup");
                }
                Ok(false) => {}
                Err(err) => {
                    let msg = format!(
                        "Could not apply staged database restore ({err}); kept existing database."
                    );
                    tracing::warn!(error = %err, path = %db_path.display(), "staged restore failed");
                    warnings.record("RESTORE_FAILED", msg);
                }
            }

            let (storage_state, writer) = match storage::UsageStorage::open(&db_path) {
                Ok(db) => {
                    let db = Arc::new(db);
                    let warn_app = app.handle().clone();
                    let warn_state = Arc::clone(&warnings);
                    let cb: storage::StorageWarningCallback = Arc::new(move |msg| {
                        sampler::emit_warning(&warn_app, &warn_state, "STORAGE_WRITE_ERROR", msg);
                    });

                    match storage::StorageWriter::spawn_with_warning(Arc::clone(&db), Some(cb)) {
                        Ok(writer) => {
                            writer.set_retention_days(initial_settings.retention_days);
                            (commands::StorageState(Some(db)), Some(Arc::new(writer)))
                        }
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

            if let Some(db) = storage_state.0.clone() {
                let prune_settings = Arc::clone(&settings_store);
                tauri::async_runtime::spawn(async move {
                    let run_prune = |db: Arc<storage::UsageStorage>,
                                     settings: Arc<settings::SettingsStore>| async move {
                        let retention = settings.get().ok().and_then(|s| s.retention_days);
                        if let Some(days) = retention.filter(|&d| d > 0) {
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Err(err) =
                                    db.prune_older_than_days(days, storage::current_utc_secs())
                                {
                                    tracing::warn!(error = %err, "scheduled retention prune failed");
                                }
                            })
                            .await;
                        }
                    };

                    // Run once at startup, then daily.
                    run_prune(Arc::clone(&db), Arc::clone(&prune_settings)).await;
                    let mut daily = tokio::time::interval(DAILY_PRUNE_INTERVAL);
                    daily.tick().await;
                    loop {
                        daily.tick().await;
                        run_prune(Arc::clone(&db), Arc::clone(&prune_settings)).await;
                    }
                });
            }

            let desktop_index = Arc::new(app_identity::DesktopIndexStore::new());
            desktop_index.trigger_background_refresh();
            let icon_resolver = Arc::new(app_identity::AppIconResolver::new(Arc::clone(
                &desktop_index,
            )));

            let alert_manager = Arc::new(caps::AlertManager::new(
                storage_state.0.clone(),
                writer.clone(),
                Arc::clone(&settings_store),
                Some(app.handle().clone()),
            ));

            if let Some(ref writer_handle) = writer {
                let flush_alerts = Arc::clone(&alert_manager);
                writer_handle.set_on_flush(Arc::new(move || {
                    if let Err(err) = flush_alerts.evaluate_caps() {
                        tracing::warn!(error = %err, "cap evaluation after storage flush failed");
                    }
                }));
            }

            let startup_alerts = Arc::clone(&alert_manager);
            tauri::async_runtime::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    if let Err(err) = startup_alerts.evaluate_caps() {
                        tracing::warn!(error = %err, "startup cap evaluation failed");
                    }
                })
                .await;
            });

            let sampler = sampler::spawn(
                app.handle().clone(),
                initial_settings.sample_interval_ms,
                initial_settings.exclude_loopback,
                writer,
                Arc::clone(&warnings),
                Arc::clone(&desktop_index),
                Some(Arc::clone(&alert_manager)),
            );

            app.manage(settings_store);
            app.manage(warnings);
            app.manage(commands::DbPathState(db_path));
            app.manage(storage_state);
            app.manage(desktop_index);
            app.manage(icon_resolver);
            app.manage(alert_manager);
            app.manage(sampler);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_apps_snapshot,
            commands::set_apps_scope,
            commands::get_app_icon,
            commands::refresh_desktop_index,
            commands::list_interfaces,
            commands::set_sample_interval,
            commands::set_exclude_loopback,
            commands::get_warnings,
            commands::get_settings,
            commands::update_settings,
            commands::reset_settings,
            commands::get_db_info,
            commands::prune_now,
            commands::vacuum_db,
            commands::backup_database,
            commands::restore_database,
            commands::get_diagnostics,
            commands::get_cap_status,
            commands::get_alerts,
            commands::clear_alerts,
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
