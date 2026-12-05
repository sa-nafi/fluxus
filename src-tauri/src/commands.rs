use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};
use tauri_plugin_autostart::ManagerExt as AutostartExt;

use crate::app_identity::{AppIconResolver, DesktopIndexStore};
use crate::caps::{AlertManager, MAX_ALERT_HISTORY};
use crate::interfaces;
use crate::models::{
    AlertRecord, AppUsage, AppsTick, CapStatus, ConnectionFilter, ConnectionInfo, ConnectionPage,
    DayUsage, DbInfo, DiagnosticsInfo, ExportFormat, ExportScope, FieldAdjustment, InterfaceUsage,
    ListeningPortInfo, MonthUsage, NetworkTick, RestoreResult, Settings, SettingsPatch, TotalUsage,
    UpdateSettingsResult, VacuumResult, WarningEvent,
};
use crate::per_app::TrackedConnection;
use crate::rdns::RdnsResolver;
use crate::sampler::{SETTINGS_CHANGED_EVENT, SamplerHandle, WarningState};
use crate::services;
use crate::settings::SettingsStore;
use crate::storage::{self, UsageStorage};
use crate::tray::TrayController;

/// Managed wrapper around optional SQLite storage so the Live view keeps working if DB init fails.
#[derive(Debug, Clone)]
pub struct StorageState(pub Option<Arc<UsageStorage>>);

/// Managed path to `fluxus.db` (available even when SQLite init failed and `StorageState` is `None`).
#[derive(Debug, Clone)]
pub struct DbPathState(pub PathBuf);

fn apply_live_settings(sampler: &SamplerHandle, settings: &Settings) -> Result<(), String> {
    sampler.set_interval_ms(settings.sample_interval_ms)?;
    sampler.set_exclude_loopback(settings.exclude_loopback);
    sampler.set_retention_days(settings.retention_days);
    Ok(())
}

fn emit_settings_changed(app: &AppHandle, settings: &Settings) {
    if let Err(err) = app.emit(SETTINGS_CHANGED_EVENT, settings) {
        tracing::warn!(error = %err, "failed to emit settings://changed event");
    }
}

/// Returns the most recently sampled network tick, or a zeroed tick if none exists yet.
#[tauri::command]
pub async fn get_snapshot(state: State<'_, SamplerHandle>) -> Result<NetworkTick, String> {
    Ok(state.snapshot().await)
}

/// Returns the most recently sampled per-app tick, or a zeroed tick if none exists yet.
#[tauri::command]
pub async fn get_apps_snapshot(state: State<'_, SamplerHandle>) -> Result<AppsTick, String> {
    Ok(state.apps_snapshot().await)
}

/// Sets the active per-app interface scope (`None` = all non-loopback interfaces)
/// in managed state and triggers an immediate re-projected `"network://apps"` tick.
#[tauri::command]
pub fn set_apps_scope(
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
) -> Result<(), String> {
    sampler.set_apps_scope(interface);
    Ok(())
}

/// Deprecated: use `update_settings({ excludeLoopback })` instead.
#[deprecated(note = "Use update_settings({ excludeLoopback }) instead")]
#[tauri::command]
pub async fn set_exclude_loopback(
    exclude: bool,
    app: AppHandle,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    alerts: State<'_, Arc<AlertManager>>,
    tray: State<'_, TrayController>,
) -> Result<(), String> {
    let patch = SettingsPatch {
        exclude_loopback: Some(exclude),
        ..SettingsPatch::default()
    };
    update_settings(patch, app, sampler, store, alerts, tray).await?;
    Ok(())
}

const DEFAULT_CONNECTIONS_LIMIT: u32 = 200;
const MAX_CONNECTIONS_LIMIT: u32 = 500;

/// Returns an on-demand, bounded page of live TCP connections (never persisted or exported).
#[tauri::command]
pub async fn get_connections(
    filter: Option<ConnectionFilter>,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    rdns: State<'_, Arc<RdnsResolver>>,
) -> Result<ConnectionPage, String> {
    let filter = filter.unwrap_or_default();
    let reverse_dns_enabled = store.get().map(|s| s.reverse_dns_enabled).unwrap_or(false);
    let connections = sampler.connections_snapshot().await;
    let listening = if filter.include_listening.unwrap_or(false) {
        sampler.listening_snapshot().await
    } else {
        Vec::new()
    };

    Ok(build_connection_page(
        &connections,
        listening,
        &filter,
        |ip| rdns.lookup(ip, reverse_dns_enabled),
    ))
}

/// Filters, sorts, enriches, and paginates live [`TrackedConnection`] snapshots.
pub fn build_connection_page<F>(
    connections: &[TrackedConnection],
    listening: Vec<ListeningPortInfo>,
    filter: &ConnectionFilter,
    mut lookup_rdns: F,
) -> ConnectionPage
where
    F: FnMut(std::net::IpAddr) -> Option<String>,
{
    let limit = filter
        .limit
        .unwrap_or(DEFAULT_CONNECTIONS_LIMIT)
        .clamp(1, MAX_CONNECTIONS_LIMIT);
    let offset = filter.offset.unwrap_or(0);

    let app_filter = filter
        .app_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let state_filters: Vec<String> = filter
        .state
        .as_ref()
        .map(|list| {
            list.iter()
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let search = filter
        .search
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut matched: Vec<ConnectionInfo> = connections
        .iter()
        .filter(|conn| {
            let app_ok = app_filter.is_none_or(|app_id| conn.app_id == app_id);
            let state_ok =
                state_filters.is_empty() || state_filters.iter().any(|s| s == conn.state);
            app_ok && state_ok
        })
        .filter_map(|conn| {
            let service_name = services::lookup_tcp_service(conn.remote_port);
            let hostname = lookup_rdns(conn.remote_addr);
            let local_addr = conn.local_addr.to_string();
            let remote_addr = conn.remote_addr.to_string();

            if let Some(q) = search.as_deref() {
                let port_str = conn.remote_port.to_string();
                let matches = conn.app_name.to_ascii_lowercase().contains(q)
                    || conn.app_id.to_ascii_lowercase().contains(q)
                    || local_addr.to_ascii_lowercase().contains(q)
                    || remote_addr.to_ascii_lowercase().contains(q)
                    || port_str.contains(q)
                    || service_name
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                    || hostname
                        .as_deref()
                        .is_some_and(|h| h.to_ascii_lowercase().contains(q));
                if !matches {
                    return None;
                }
            }

            Some(ConnectionInfo {
                cookie: conn.cookie.clone(),
                app_id: conn.app_id.clone(),
                app_name: conn.app_name.clone(),
                family: conn.family.to_string(),
                state: conn.state.to_string(),
                local_addr,
                local_port: conn.local_port,
                remote_addr,
                remote_port: conn.remote_port,
                service_name,
                hostname,
                rx_bytes_per_sec: conn.rx_bytes_per_sec,
                tx_bytes_per_sec: conn.tx_bytes_per_sec,
                rx_bytes: conn.rx_bytes,
                tx_bytes: conn.tx_bytes,
                age_secs: conn.age_secs,
            })
        })
        .collect();

    matched.sort_by(|a, b| {
        let rate_cmp = (b.rx_bytes_per_sec + b.tx_bytes_per_sec)
            .total_cmp(&(a.rx_bytes_per_sec + a.tx_bytes_per_sec));
        if rate_cmp != std::cmp::Ordering::Equal {
            return rate_cmp;
        }
        let bytes_cmp = (b.rx_bytes + b.tx_bytes).cmp(&(a.rx_bytes + a.tx_bytes));
        if bytes_cmp != std::cmp::Ordering::Equal {
            return bytes_cmp;
        }
        a.cookie.cmp(&b.cookie)
    });

    let total = matched.len();
    let start = (offset as usize).min(total);
    let end = start.saturating_add(limit as usize).min(total);
    let items = matched[start..end].to_vec();

    ConnectionPage {
        items,
        total,
        limit,
        offset,
        listening,
    }
}

/// Resolves and caches a small PNG/SVG data URI icon for `app_id`, returning `None` if unavailable.
#[tauri::command]
pub async fn get_app_icon(
    app_id: String,
    icons: State<'_, Arc<AppIconResolver>>,
) -> Result<Option<String>, String> {
    let icons = Arc::clone(&*icons);
    tokio::task::spawn_blocking(move || icons.get_app_icon(&app_id))
        .await
        .map_err(|err| format!("app icon lookup task failed: {err}"))
}

/// Triggers a synchronous background refresh of the cached `.desktop` entry index.
#[tauri::command]
pub async fn refresh_desktop_index(
    desktop_index: State<'_, Arc<DesktopIndexStore>>,
) -> Result<(), String> {
    let desktop_index = Arc::clone(&*desktop_index);
    tokio::task::spawn_blocking(move || desktop_index.refresh_blocking())
        .await
        .map_err(|err| format!("desktop index refresh task failed: {err}"))
}

/// Returns sorted interface names from the latest tick, or reads `/proc/net/dev` if unavailable.
#[tauri::command]
pub async fn list_interfaces(state: State<'_, SamplerHandle>) -> Result<Vec<String>, String> {
    if let Some(names) = state.interface_names().await {
        return Ok(names);
    }

    let readings = tokio::task::spawn_blocking(interfaces::read_interfaces)
        .await
        .map_err(|err| format!("list_interfaces reader task failed: {err}"))?
        .map_err(|err| format!("failed to read interfaces: {err}"))?;

    let mut names: Vec<String> = readings.into_iter().map(|r| r.name).collect();
    names.sort();
    Ok(names)
}

/// Deprecated: use `update_settings({ sampleIntervalMs })` instead.
#[deprecated(note = "Use update_settings({ sampleIntervalMs }) instead")]
#[tauri::command]
pub async fn set_sample_interval(
    ms: u64,
    app: AppHandle,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    alerts: State<'_, Arc<AlertManager>>,
    tray: State<'_, TrayController>,
) -> Result<(), String> {
    let patch = SettingsPatch {
        sample_interval_ms: Some(ms),
        ..SettingsPatch::default()
    };
    update_settings(patch, app, sampler, store, alerts, tray).await?;
    Ok(())
}

/// Returns any non-fatal backend warnings recorded since startup.
#[tauri::command]
pub fn get_warnings(state: State<'_, Arc<WarningState>>) -> Vec<WarningEvent> {
    state.list()
}

/// Returns persisted application settings with live autostart state.
#[tauri::command]
pub fn get_settings(
    app: AppHandle,
    state: State<'_, Arc<SettingsStore>>,
) -> Result<Settings, String> {
    let mut settings = state.get().map_err(|err| err.to_string())?;
    if let Ok(enabled) = app.autolaunch().is_enabled() {
        settings.autostart = enabled;
    }
    Ok(settings)
}

/// Applies a partial settings patch, validates/clamps fields, persists atomically,
/// applies live settings (`sampleIntervalMs`, `excludeLoopback`, `retentionDays`, `autostart`),
/// and emits `"settings://changed"`.
#[tauri::command]
pub async fn update_settings(
    mut patch: SettingsPatch,
    app: AppHandle,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    alerts: State<'_, Arc<AlertManager>>,
    tray: State<'_, TrayController>,
) -> Result<UpdateSettingsResult, String> {
    let mut extra_adjusted = Vec::new();
    if !tray.is_available() && patch.close_to_tray == Some(true) {
        patch.close_to_tray = Some(false);
        extra_adjusted.push(FieldAdjustment {
            field: "closeToTray".to_string(),
            reason: "System tray is unavailable on this desktop".to_string(),
        });
    }

    if let Some(enable_autostart) = patch.autostart {
        let mgr = app.autolaunch();
        let op = if enable_autostart {
            mgr.enable()
        } else {
            mgr.disable()
        };
        if let Err(err) = op {
            return Err(format!("Failed to update launch-at-login entry: {err}"));
        }
    }

    let store = Arc::clone(&*store);
    let mut result = tokio::task::spawn_blocking(move || store.update_patch(patch))
        .await
        .map_err(|err| format!("settings update task failed: {err}"))?
        .map_err(|err| err.to_string())?;

    if !extra_adjusted.is_empty() {
        result.adjusted.extend(extra_adjusted);
    }

    apply_live_settings(&sampler, &result.settings)?;
    emit_settings_changed(&app, &result.settings);
    let alerts_eval = Arc::clone(&*alerts);
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(err) = alerts_eval.evaluate_caps() {
            tracing::warn!(error = %err, "cap evaluation after settings update failed");
        }
    })
    .await;
    Ok(result)
}

/// Resets all user preferences to [`Settings::default()`], applies them live,
/// and emits `"settings://changed"`.
#[tauri::command]
pub async fn reset_settings(
    app: AppHandle,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    alerts: State<'_, Arc<AlertManager>>,
) -> Result<Settings, String> {
    if let Err(err) = app.autolaunch().disable() {
        tracing::warn!(error = %err, "failed to disable autostart during settings reset");
    }

    let store = Arc::clone(&*store);
    let defaults = tokio::task::spawn_blocking(move || store.reset())
        .await
        .map_err(|err| format!("settings reset task failed: {err}"))?
        .map_err(|err| err.to_string())?;

    apply_live_settings(&sampler, &defaults)?;
    emit_settings_changed(&app, &defaults);
    let alerts_eval = Arc::clone(&*alerts);
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(err) = alerts_eval.evaluate_caps() {
            tracing::warn!(error = %err, "cap evaluation after settings reset failed");
        }
    })
    .await;
    Ok(defaults)
}

/// Returns the latest evaluated status for all enabled data caps.
#[tauri::command]
pub fn get_cap_status(alerts: State<'_, Arc<AlertManager>>) -> Vec<CapStatus> {
    alerts.latest_cap_statuses()
}

/// Returns up to 200 most recent fired cap and rate alerts.
#[tauri::command]
pub async fn get_alerts(storage: State<'_, StorageState>) -> Result<Vec<AlertRecord>, String> {
    let Some(db) = storage.0.clone() else {
        return Ok(Vec::new());
    };
    tokio::task::spawn_blocking(move || {
        db.list_alerts(MAX_ALERT_HISTORY).map_err(|e| e.to_string())
    })
    .await
    .map_err(|err| format!("get alerts task failed: {err}"))?
}

/// Clears all persisted alert history entries, returning the number removed.
#[tauri::command]
pub async fn clear_alerts(storage: State<'_, StorageState>) -> Result<u64, String> {
    let Some(db) = storage.0.clone() else {
        return Ok(0);
    };
    tokio::task::spawn_blocking(move || db.clear_alerts().map_err(|e| e.to_string()))
        .await
        .map_err(|err| format!("clear alerts task failed: {err}"))?
}

async fn run_storage_query<T, F>(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
    query_fn: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&UsageStorage) -> anyhow::Result<T> + Send + 'static,
{
    let db = storage.0.clone().ok_or_else(|| {
        "Persistent storage is unavailable (running in live-only mode)".to_string()
    })?;
    let writer = sampler.storage_writer();

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.flush().map_err(|err| err.to_string())?;
        }
        query_fn(&db).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("storage query task failed: {err}"))?
}

/// Returns database path, sizes, live per-table row counts, bucket bounds, and schema version.
#[tauri::command]
pub async fn get_db_info(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<DbInfo, String> {
    run_storage_query(sampler, storage, |db| db.db_info()).await
}

/// Applies the configured `retentionDays` immediately and returns the number of deleted rows.
#[tauri::command]
pub async fn prune_now(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
    store: State<'_, Arc<SettingsStore>>,
) -> Result<u64, String> {
    let retention_days = store.get().map_err(|err| err.to_string())?.retention_days;
    let Some(days) = retention_days.filter(|&d| d > 0) else {
        return Ok(0);
    };

    run_storage_query(sampler, storage, move |db| {
        let deleted = db.prune_older_than_days(days, storage::current_utc_secs())?;
        Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
    })
    .await
}

/// Runs `VACUUM` on a blocking thread with a busy flag while the sampler continues queueing writes.
#[tauri::command]
pub async fn vacuum_db(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<VacuumResult, String> {
    let db = storage.0.clone().ok_or_else(|| {
        "Persistent storage is unavailable (running in live-only mode)".to_string()
    })?;
    let writer = sampler.storage_writer();

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.flush().map_err(|err| err.to_string())?;
        }
        db.vacuum().map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("vacuum task failed: {err}"))?
}

/// Creates a consistent online SQLite backup at `dest_path` while Fluxus continues running.
#[tauri::command]
pub async fn backup_database(
    dest_path: String,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let db = storage.0.clone().ok_or_else(|| {
        "Persistent storage is unavailable (running in live-only mode)".to_string()
    })?;
    let writer = sampler.storage_writer();

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.flush().map_err(|err| err.to_string())?;
        }
        db.backup_to(Path::new(&dest_path))
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("backup task failed: {err}"))?
}

/// Validates a backup database, creates a timestamped safety backup, and stages the file
/// to be applied on next launch before opening SQLite.
#[tauri::command]
pub async fn restore_database(
    src_path: String,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<RestoreResult, String> {
    let db = storage.0.clone().ok_or_else(|| {
        "Persistent storage is unavailable (running in live-only mode)".to_string()
    })?;
    let writer = sampler.storage_writer();

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.flush().map_err(|err| err.to_string())?;
        }
        db.stage_restore(Path::new(&src_path))
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("restore staging task failed: {err}"))?
}

/// Returns all-time persisted receive and transmit totals.
#[tauri::command]
pub async fn get_total_usage(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<TotalUsage, String> {
    run_storage_query(sampler, storage, |db| db.total_usage()).await
}

/// Returns persisted usage grouped by local calendar day (`YYYY-MM-DD`).
#[tauri::command]
pub async fn get_usage_by_day(
    from_ms: i64,
    to_ms: i64,
    tz_offset_minutes: i32,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<DayUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.usage_by_day(from_ms, to_ms, tz_offset_minutes)
    })
    .await
}

/// Returns persisted usage grouped by local calendar month (`YYYY-MM`).
#[tauri::command]
pub async fn get_usage_by_month(
    from_ms: i64,
    to_ms: i64,
    tz_offset_minutes: i32,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<MonthUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.usage_by_month(from_ms, to_ms, tz_offset_minutes)
    })
    .await
}

/// Returns persisted usage grouped by network interface within `[from_ms, to_ms]`.
#[tauri::command]
pub async fn get_usage_by_interface(
    from_ms: i64,
    to_ms: i64,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<InterfaceUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.usage_by_interface(from_ms, to_ms)
    })
    .await
}

/// Returns top applications by combined persisted bytes within `[from_ms, to_ms]`,
/// optionally scoped to a single `interface` (excluding legacy `"*"` rows when filtered).
#[tauri::command]
pub async fn get_top_apps(
    from_ms: i64,
    to_ms: i64,
    limit: u32,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<AppUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.top_apps(from_ms, to_ms, limit, interface.as_deref())
    })
    .await
}

/// Returns total persisted per-app bytes across all applications within `[from_ms, to_ms]`,
/// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
#[tauri::command]
pub async fn get_apps_range_total(
    from_ms: i64,
    to_ms: i64,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<TotalUsage, String> {
    run_storage_query(sampler, storage, move |db| {
        db.apps_range_total(from_ms, to_ms, interface.as_deref())
    })
    .await
}

/// Returns persisted usage for `app_id` grouped by local calendar day (`YYYY-MM-DD`),
/// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
#[tauri::command]
pub async fn get_app_usage_by_day(
    app_id: String,
    from_ms: i64,
    to_ms: i64,
    tz_offset_minutes: i32,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<DayUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.app_usage_by_day(
            &app_id,
            from_ms,
            to_ms,
            tz_offset_minutes,
            interface.as_deref(),
        )
    })
    .await
}

/// Returns all-time persisted receive and transmit byte totals for `app_id`,
/// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
#[tauri::command]
pub async fn get_app_total_usage(
    app_id: String,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<TotalUsage, String> {
    run_storage_query(sampler, storage, move |db| {
        db.app_total_usage(&app_id, interface.as_deref())
    })
    .await
}

/// Exports persisted hourly usage records in CSV or JSON format for `scope` (defaults to `"interfaces"`)
/// and optional `interface` filter.
#[tauri::command]
pub async fn export_usage(
    format: ExportFormat,
    scope: Option<ExportScope>,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let scope = scope.unwrap_or_default();
    run_storage_query(sampler, storage, move |db| {
        db.export_usage_with_options(format, scope, interface.as_deref())
    })
    .await
}

/// Generates CSV or JSON usage export data and writes it to the user-selected `path`.
#[tauri::command]
pub async fn write_export_file(
    path: String,
    format: ExportFormat,
    scope: Option<ExportScope>,
    interface: Option<String>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let scope = scope.unwrap_or_default();
    let contents = run_storage_query(sampler, storage, move |db| {
        db.export_usage_with_options(format, scope, interface.as_deref())
    })
    .await?;
    tokio::task::spawn_blocking(move || std::fs::write(&path, contents))
        .await
        .map_err(|err| format!("export write task failed: {err}"))?
        .map_err(|err| format!("failed to write export file: {err}"))
}

/// Validates that the caller supplied the exact `"RESET"` confirmation token.
pub fn verify_reset_token(confirmation_token: &str) -> Result<(), String> {
    if confirmation_token != "RESET" {
        return Err(
            "Confirmation token \"RESET\" is required to clear all usage data.".to_string(),
        );
    }
    Ok(())
}

/// Clears all persisted usage history and discards unflushed in-memory deltas.
///
/// Requires `confirmation_token == "RESET"` to prevent accidental invocation.
#[tauri::command]
pub async fn reset_usage_data(
    confirmation_token: String,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
    alerts: State<'_, Arc<AlertManager>>,
) -> Result<(), String> {
    verify_reset_token(&confirmation_token)?;

    let db = storage.0.clone().ok_or_else(|| {
        "Persistent storage is unavailable (running in live-only mode)".to_string()
    })?;
    let writer = sampler.storage_writer();

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.clear_pending().map_err(|err| err.to_string())?;
        }
        db.clear_usage().map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("reset usage task failed: {err}"))??;

    let alerts_eval = Arc::clone(&*alerts);
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(err) = alerts_eval.evaluate_caps() {
            tracing::warn!(error = %err, "cap evaluation after reset failed");
        }
    })
    .await;
    Ok(())
}

/// Returns privacy-safe runtime diagnostics without hostnames, usernames, or IP addresses.
#[tauri::command]
pub async fn get_diagnostics(
    app: AppHandle,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
    db_path: State<'_, DbPathState>,
    tray: State<'_, TrayController>,
) -> Result<DiagnosticsInfo, String> {
    let app_version = app.package_info().version.to_string();
    let tauri_version = tauri::VERSION.to_string();
    let webview_version = tauri::webview_version().unwrap_or_else(|_| "unknown".to_string());
    let sock_diag_available = sampler.sock_diag_available();
    let per_app_status = sampler.per_app_status();
    let sampler_running = sampler.is_running();
    let tray_available = tray.is_available();
    let uptime_secs = sampler.uptime_secs();
    let db_path_buf = db_path.0.clone();
    let settings_path_buf = store.path().to_path_buf();

    let (kernel, distro, db_path_str, settings_path_str) = tokio::task::spawn_blocking(move || {
        (
            read_kernel_release(),
            read_linux_distro(),
            redact_home_path(&db_path_buf),
            redact_home_path(&settings_path_buf),
        )
    })
    .await
    .map_err(|err| format!("diagnostics task failed: {err}"))?;

    Ok(DiagnosticsInfo {
        app_version,
        tauri_version,
        webview_version,
        kernel,
        distro,
        sock_diag_available,
        per_app_status,
        db_path: db_path_str,
        settings_path: settings_path_str,
        sampler_running,
        tray_available,
        uptime_secs,
    })
}

fn read_kernel_release() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn read_linux_distro() -> String {
    for candidate in ["/etc/os-release", "/usr/lib/os-release"] {
        if let Ok(raw) = fs::read_to_string(candidate)
            && let Some(distro) = parse_os_release(&raw)
        {
            return distro;
        }
    }
    "Linux".to_string()
}

fn parse_os_release(raw: &str) -> Option<String> {
    let mut name: Option<String> = None;
    let mut version_id: Option<String> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("PRETTY_NAME=") {
            let unquoted = val.trim_matches('"').trim_matches('\'').trim();
            if !unquoted.is_empty() {
                return Some(unquoted.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("NAME=") {
            name = Some(val.trim_matches('"').trim_matches('\'').trim().to_string());
        } else if let Some(val) = trimmed.strip_prefix("VERSION_ID=") {
            version_id = Some(val.trim_matches('"').trim_matches('\'').trim().to_string());
        }
    }
    match (name, version_id) {
        (Some(n), Some(v)) if !n.is_empty() => Some(format!("{n} {v}")),
        (Some(n), _) if !n.is_empty() => Some(n),
        _ => None,
    }
}

/// Redacts `$HOME` (and `/home/<username>` prefixes) to `~` so diagnostics never leak usernames.
pub fn redact_home_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty())
        && let Ok(rel) = path.strip_prefix(Path::new(&home))
    {
        return if rel.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rel.display())
        };
    }

    let raw = path.display().to_string();
    if let Some(rest) = raw.strip_prefix("/home/") {
        if let Some((_, tail)) = rest.split_once('/') {
            return format!("~/{tail}");
        }
        return "~".to_string();
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_os_release_and_redacts_home_usernames() {
        let sample = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nVERSION_ID=\"24.04\"\n";
        assert_eq!(
            parse_os_release(sample).as_deref(),
            Some("Ubuntu 24.04.1 LTS")
        );

        let fallback = "NAME=\"Arch Linux\"\n";
        assert_eq!(parse_os_release(fallback).as_deref(), Some("Arch Linux"));

        let home_path = Path::new("/home/secretuser/.local/share/com.fluxus.app/fluxus.db");
        let redacted = redact_home_path(home_path);
        assert!(
            !redacted.contains("secretuser"),
            "redacted path leaked username: {redacted}"
        );

        assert!(verify_reset_token("").is_err());
        assert!(verify_reset_token("reset").is_err());
        assert!(verify_reset_token("RESET ").is_err());
        assert!(verify_reset_token("RESET").is_ok());
    }

    #[test]
    fn connection_page_filters_sorts_clamps_limit_and_paginates() {
        use std::net::{IpAddr, Ipv4Addr};

        let conns = vec![
            TrackedConnection {
                cookie: "0001".into(),
                app_id: "/usr/bin/curl".into(),
                app_name: "Curl".into(),
                family: "ipv4",
                state: "ESTABLISHED",
                local_addr: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
                local_port: 50000,
                remote_addr: IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
                remote_port: 443,
                rx_bytes_per_sec: 500.0,
                tx_bytes_per_sec: 100.0,
                rx_bytes: 10_000,
                tx_bytes: 2_000,
                age_secs: 12,
            },
            TrackedConnection {
                cookie: "0002".into(),
                app_id: "/usr/bin/curl".into(),
                app_name: "Curl".into(),
                family: "ipv4",
                state: "TIME_WAIT",
                local_addr: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
                local_port: 50001,
                remote_addr: IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)),
                remote_port: 80,
                rx_bytes_per_sec: 1_500.0,
                tx_bytes_per_sec: 500.0,
                rx_bytes: 5_000,
                tx_bytes: 1_000,
                age_secs: 4,
            },
            TrackedConnection {
                cookie: "0003".into(),
                app_id: "/usr/bin/ssh".into(),
                app_name: "SSH".into(),
                family: "ipv4",
                state: "ESTABLISHED",
                local_addr: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
                local_port: 50002,
                remote_addr: IpAddr::V4(Ipv4Addr::new(198, 51, 100, 3)),
                remote_port: 22,
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 50.0,
                rx_bytes: 1_000,
                tx_bytes: 500,
                age_secs: 30,
            },
        ];

        // Limit clamps to 500 max
        let clamped = build_connection_page(
            &conns,
            Vec::new(),
            &ConnectionFilter {
                limit: Some(9_999),
                ..ConnectionFilter::default()
            },
            |_| None,
        );
        assert_eq!(clamped.limit, 500);
        assert_eq!(clamped.total, 3);
        assert_eq!(clamped.items[0].cookie, "0002"); // highest rate (2000 B/s)
        assert_eq!(clamped.items[0].service_name.as_deref(), Some("http"));

        // Filter by appId + state + pagination
        let filtered = build_connection_page(
            &conns,
            Vec::new(),
            &ConnectionFilter {
                app_id: Some("/usr/bin/curl".into()),
                state: Some(vec!["established".into()]),
                limit: Some(1),
                offset: Some(0),
                ..ConnectionFilter::default()
            },
            |_| Some("cdn.example".into()),
        );
        assert_eq!(filtered.total, 1);
        assert_eq!(filtered.items[0].cookie, "0001");
        assert_eq!(filtered.items[0].service_name.as_deref(), Some("https"));
        assert_eq!(filtered.items[0].hostname.as_deref(), Some("cdn.example"));
    }

    #[test]
    fn privacy_storage_and_exports_never_contain_remote_ips_or_hostnames() {
        use crate::storage::PendingAppMeta;
        use std::collections::HashMap;

        let storage = UsageStorage::open_in_memory().expect("open memory db");
        let mut ifaces = HashMap::new();
        ifaces.insert((3_600, "eth0".to_string()), (10_000, 2_000));
        let mut app_buckets = HashMap::new();
        app_buckets.insert(
            (3_600, "/usr/bin/curl".to_string(), "eth0".to_string()),
            (10_000, 2_000),
        );
        let mut app_meta = HashMap::new();
        app_meta.insert(
            "/usr/bin/curl".to_string(),
            PendingAppMeta {
                display_name: "Curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                first_seen: 3_600,
                last_seen: 3_650,
            },
        );
        storage
            .flush_all(&ifaces, &app_buckets, &app_meta)
            .expect("flush deltas");

        let secret_ip = "198.51.100.42";
        let secret_host = "secret-peer.internal.example";
        for fmt in [ExportFormat::Csv, ExportFormat::Json] {
            for scope in [ExportScope::Interfaces, ExportScope::Apps] {
                let exported = storage
                    .export_usage_with_scope(fmt, scope)
                    .expect("export usage");
                assert!(!exported.contains(secret_ip));
                assert!(!exported.contains(secret_host));
            }
        }
    }
}
