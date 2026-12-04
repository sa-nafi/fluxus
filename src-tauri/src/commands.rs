use tauri::State;

use crate::interfaces;
use crate::models::NetworkTick;
use crate::sampler::SamplerHandle;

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
