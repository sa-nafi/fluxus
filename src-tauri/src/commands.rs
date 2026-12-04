use std::sync::Arc;

use tauri::State;

use crate::app_identity::{AppIconResolver, DesktopIndexStore};
use crate::interfaces;
use crate::models::{
    AppSettings, AppUsage, AppsTick, DayUsage, ExportFormat, ExportScope, InterfaceUsage,
    MonthUsage, NetworkTick, TotalUsage, WarningEvent,
};
use crate::sampler::{SamplerHandle, WarningState};
use crate::settings::SettingsStore;
use crate::storage::UsageStorage;

/// Managed wrapper around optional SQLite storage so the Live view keeps working if DB init fails.
#[derive(Debug, Clone)]
pub struct StorageState(pub Option<Arc<UsageStorage>>);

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

/// Controls whether loopback-only TCP sockets are excluded from per-app stats.
#[tauri::command]
pub fn set_exclude_loopback(exclude: bool, state: State<'_, SamplerHandle>) -> Result<(), String> {
    state.set_exclude_loopback(exclude);
    Ok(())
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

/// Updates the background sampler polling interval in milliseconds (clamped to `250..=10_000`).
#[tauri::command]
pub fn set_sample_interval(ms: u64, state: State<'_, SamplerHandle>) -> Result<(), String> {
    state.set_interval_ms(ms)
}

/// Returns any non-fatal backend warnings recorded since startup.
#[tauri::command]
pub fn get_warnings(state: State<'_, Arc<WarningState>>) -> Vec<WarningEvent> {
    state.list()
}

/// Returns persisted application settings.
#[tauri::command]
pub fn get_settings(state: State<'_, Arc<SettingsStore>>) -> Result<AppSettings, String> {
    state.get().map_err(|err| err.to_string())
}

/// Updates and persists application settings, immediately applying any sample interval change.
#[tauri::command]
pub async fn update_settings(
    settings: AppSettings,
    sampler: State<'_, SamplerHandle>,
    store: State<'_, Arc<SettingsStore>>,
) -> Result<AppSettings, String> {
    let store = Arc::clone(&*store);
    let saved = tokio::task::spawn_blocking(move || store.update(settings))
        .await
        .map_err(|err| format!("settings update task failed: {err}"))?
        .map_err(|err| err.to_string())?;

    sampler.set_interval_ms(saved.sample_interval_ms)?;
    Ok(saved)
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

/// Returns top applications by combined persisted bytes within `[from_ms, to_ms]`.
#[tauri::command]
pub async fn get_top_apps(
    from_ms: i64,
    to_ms: i64,
    limit: u32,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<AppUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.top_apps(from_ms, to_ms, limit)
    })
    .await
}

/// Returns total persisted per-app bytes across all applications within `[from_ms, to_ms]`.
#[tauri::command]
pub async fn get_apps_range_total(
    from_ms: i64,
    to_ms: i64,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<TotalUsage, String> {
    run_storage_query(sampler, storage, move |db| {
        db.apps_range_total(from_ms, to_ms)
    })
    .await
}

/// Returns persisted usage for `app_id` grouped by local calendar day (`YYYY-MM-DD`).
#[tauri::command]
pub async fn get_app_usage_by_day(
    app_id: String,
    from_ms: i64,
    to_ms: i64,
    tz_offset_minutes: i32,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<Vec<DayUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.app_usage_by_day(&app_id, from_ms, to_ms, tz_offset_minutes)
    })
    .await
}

/// Returns all-time persisted receive and transmit byte totals for `app_id`.
#[tauri::command]
pub async fn get_app_total_usage(
    app_id: String,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<TotalUsage, String> {
    run_storage_query(sampler, storage, move |db| db.app_total_usage(&app_id)).await
}

/// Exports persisted hourly usage records in CSV or JSON format for `scope` (defaults to `"interfaces"`).
#[tauri::command]
pub async fn export_usage(
    format: ExportFormat,
    scope: Option<ExportScope>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let scope = scope.unwrap_or_default();
    run_storage_query(sampler, storage, move |db| {
        db.export_usage_with_scope(format, scope)
    })
    .await
}

/// Generates CSV or JSON usage export data and writes it to the user-selected `path`.
#[tauri::command]
pub async fn write_export_file(
    path: String,
    format: ExportFormat,
    scope: Option<ExportScope>,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let scope = scope.unwrap_or_default();
    let contents = run_storage_query(sampler, storage, move |db| {
        db.export_usage_with_scope(format, scope)
    })
    .await?;
    tokio::task::spawn_blocking(move || std::fs::write(&path, contents))
        .await
        .map_err(|err| format!("export write task failed: {err}"))?
        .map_err(|err| format!("failed to write export file: {err}"))
}

/// Clears all persisted usage history and discards unflushed in-memory deltas.
#[tauri::command]
pub async fn reset_usage_data(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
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
    .map_err(|err| format!("reset usage task failed: {err}"))?
}
