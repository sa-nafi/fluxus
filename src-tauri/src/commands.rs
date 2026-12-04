use std::sync::Arc;

use tauri::State;

use crate::interfaces;
use crate::models::{
    DayUsage, ExportFormat, InterfaceUsage, MonthUsage, NetworkTick, TotalUsage,
};
use crate::sampler::SamplerHandle;
use crate::storage::UsageStorage;

/// Returns the most recently sampled network tick, or a zeroed tick if none exists yet.
#[tauri::command]
pub async fn get_snapshot(state: State<'_, SamplerHandle>) -> Result<NetworkTick, String> {
    Ok(state.snapshot().await)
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

async fn run_storage_query<T, F>(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, Arc<UsageStorage>>,
    query_fn: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&UsageStorage) -> anyhow::Result<T> + Send + 'static,
{
    let writer = sampler.storage_writer();
    let storage = Arc::clone(&*storage);

    tokio::task::spawn_blocking(move || {
        if let Some(writer) = writer {
            writer.flush().map_err(|err| err.to_string())?;
        }
        query_fn(&storage).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("storage query task failed: {err}"))?
}

/// Returns all-time persisted receive and transmit totals.
#[tauri::command]
pub async fn get_total_usage(
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, Arc<UsageStorage>>,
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
    storage: State<'_, Arc<UsageStorage>>,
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
    storage: State<'_, Arc<UsageStorage>>,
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
    storage: State<'_, Arc<UsageStorage>>,
) -> Result<Vec<InterfaceUsage>, String> {
    run_storage_query(sampler, storage, move |db| {
        db.usage_by_interface(from_ms, to_ms)
    })
    .await
}

/// Exports all persisted hourly usage records in CSV or JSON format.
#[tauri::command]
pub async fn export_usage(
    format: ExportFormat,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, Arc<UsageStorage>>,
) -> Result<String, String> {
    run_storage_query(sampler, storage, move |db| db.export_usage(format)).await
}

/// Generates CSV or JSON usage export data and writes it to the user-selected `path`.
#[tauri::command]
pub async fn write_export_file(
    path: String,
    format: ExportFormat,
    sampler: State<'_, SamplerHandle>,
    storage: State<'_, Arc<UsageStorage>>,
) -> Result<(), String> {
    let contents = run_storage_query(sampler, storage, move |db| db.export_usage(format)).await?;
    tokio::task::spawn_blocking(move || std::fs::write(&path, contents))
        .await
        .map_err(|err| format!("export write task failed: {err}"))?
        .map_err(|err| format!("failed to write export file: {err}"))
}
