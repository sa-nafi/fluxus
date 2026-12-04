use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Per-interface bandwidth rates and cumulative kernel byte counters.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct InterfaceSample {
    /// Network interface name (for example, `"eth0"`, `"wlan0"`, or `"lo"`).
    pub name: String,
    /// Receive throughput in bytes per second over the last sampling interval.
    pub rx_bytes_per_sec: f64,
    /// Transmit throughput in bytes per second over the last sampling interval.
    pub tx_bytes_per_sec: f64,
    /// Cumulative received bytes since the kernel counter started.
    #[ts(type = "number")]
    pub rx_total: u64,
    /// Cumulative transmitted bytes since the kernel counter started.
    #[ts(type = "number")]
    pub tx_total: u64,
    /// Whether the interface is operationally up.
    pub is_up: bool,
}

/// Aggregated bandwidth rates and cumulative totals across non-loopback interfaces.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AggregateSample {
    /// Combined receive throughput in bytes per second.
    pub rx_bytes_per_sec: f64,
    /// Combined transmit throughput in bytes per second.
    pub tx_bytes_per_sec: f64,
    /// Combined cumulative received bytes.
    #[ts(type = "number")]
    pub rx_total: u64,
    /// Combined cumulative transmitted bytes.
    #[ts(type = "number")]
    pub tx_total: u64,
}

/// Single summary tick emitted to the frontend.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct NetworkTick {
    /// Unix epoch timestamp in milliseconds when this tick was computed.
    #[ts(type = "number")]
    pub timestamp_ms: u64,
    /// Per-interface samples sorted alphabetically by interface name.
    pub interfaces: Vec<InterfaceSample>,
    /// Aggregate across all non-loopback interfaces.
    pub total: AggregateSample,
}

impl NetworkTick {
    /// Returns an empty zeroed tick for initial snapshots before the first sample completes.
    pub fn zeroed() -> Self {
        Self {
            timestamp_ms: 0,
            interfaces: Vec::new(),
            total: AggregateSample {
                rx_bytes_per_sec: 0.0,
                tx_bytes_per_sec: 0.0,
                rx_total: 0,
                tx_total: 0,
            },
        }
    }
}

/// All-time persisted receive and transmit byte totals.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct TotalUsage {
    /// Total persisted received bytes across all interfaces and hours.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Total persisted transmitted bytes across all interfaces and hours.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Persisted receive and transmit totals grouped by application within a queried range.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AppUsage {
    /// Application identifier (`exe_path`, `"script:<path>"`, `"comm:<name>"`, or `"uid:<n>"`).
    pub app_id: String,
    /// Human-readable display name.
    pub name: String,
    /// Executable path when available.
    pub exe_path: Option<String>,
    /// Total received bytes in the queried range.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Total transmitted bytes in the queried range.
    #[ts(type = "number")]
    pub tx_bytes: u64,
    /// UTC Unix timestamp in seconds when the app was first recorded.
    #[ts(type = "number | null")]
    pub first_seen: Option<i64>,
    /// UTC Unix timestamp in seconds when the app was last recorded.
    #[ts(type = "number | null")]
    pub last_seen: Option<i64>,
}

/// Raw per-app hourly bucket record stored in SQLite and used for JSON/CSV exports.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AppHourlyUsageRow {
    /// UTC Unix timestamp in seconds aligned to the start of the hour.
    #[ts(type = "number")]
    pub bucket_start: i64,
    /// Application identifier.
    pub app_id: String,
    /// Application display name.
    pub name: String,
    /// Executable path when available.
    pub exe_path: Option<String>,
    /// Received bytes persisted for this hour and app.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Transmitted bytes persisted for this hour and app.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Dataset scope for CSV/JSON usage exports.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum ExportScope {
    /// Hourly per-interface usage records (default, Phase 1 behavior).
    #[default]
    Interfaces,
    /// Hourly per-application usage records joined with app metadata.
    Apps,
}

/// Persisted receive and transmit totals grouped by local calendar day (`YYYY-MM-DD`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DayUsage {
    /// Local calendar date formatted as `YYYY-MM-DD`.
    pub date: String,
    /// Received bytes during this local calendar day.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Transmitted bytes during this local calendar day.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Persisted receive and transmit totals grouped by local calendar month (`YYYY-MM`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct MonthUsage {
    /// Local calendar month formatted as `YYYY-MM`.
    pub month: String,
    /// Received bytes during this local calendar month.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Transmitted bytes during this local calendar month.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Persisted receive and transmit totals grouped by network interface name.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct InterfaceUsage {
    /// Network interface name (for example, `"eth0"` or `"wlan0"`).
    pub interface: String,
    /// Received bytes for this interface in the queried range.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Transmitted bytes for this interface in the queried range.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Raw hourly bucket record stored in SQLite and used for JSON/CSV exports.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct HourlyUsageRow {
    /// UTC Unix timestamp in seconds aligned to the start of the hour.
    #[ts(type = "number")]
    pub bucket_start: i64,
    /// Network interface name.
    pub interface: String,
    /// Received bytes persisted for this hour and interface.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Transmitted bytes persisted for this hour and interface.
    #[ts(type = "number")]
    pub tx_bytes: u64,
}

/// Supported file formats for usage export.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum ExportFormat {
    /// Comma-separated values.
    Csv,
    /// Pretty-printed JSON array of hourly usage records.
    Json,
}

/// Non-fatal backend warning surfaced to the frontend via `"fluxus://warning"`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct WarningEvent {
    /// Machine-readable warning identifier (e.g., `"STORAGE_UNAVAILABLE"`).
    pub code: String,
    /// Human-readable description of the non-fatal condition.
    pub message: String,
    /// Unix epoch timestamp in milliseconds when the warning occurred.
    #[ts(type = "number")]
    pub timestamp_ms: u64,
}

/// Theme preference persisted in application settings.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Follow the operating system's light/dark preference.
    #[default]
    System,
    /// Force light theme.
    Light,
    /// Force dark theme.
    Dark,
}

/// User-configurable application settings persisted in `settings.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AppSettings {
    /// Sampler polling interval in milliseconds (clamped to `250..=10_000`).
    #[ts(type = "number")]
    pub sample_interval_ms: u64,
    /// Active UI theme preference.
    pub theme: ThemePreference,
    /// Whether the user has dismissed the per-app TCP/UDP explanatory banner.
    #[serde(default)]
    pub apps_banner_dismissed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            sample_interval_ms: 1_000,
            theme: ThemePreference::System,
            apps_banner_dismissed: false,
        }
    }
}

/// Per-application bandwidth rates, session totals, and active connection count.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AppSample {
    /// Canonical executable path, `"script:<path>"`, `"comm:<name>"`, or `"uid:<n>"`.
    pub app_id: String,
    /// Human-readable display name.
    pub name: String,
    /// Canonical executable path when process attribution succeeded.
    pub exe_path: Option<String>,
    /// `true` if attributed to a real process, `false` for UID fallback groups.
    pub attributed: bool,
    /// Receive throughput in bytes per second over the last sampling interval.
    pub rx_bytes_per_sec: f64,
    /// Transmit throughput in bytes per second over the last sampling interval.
    pub tx_bytes_per_sec: f64,
    /// Cumulative received payload bytes attributed during this Fluxus session.
    #[ts(type = "number")]
    pub session_rx: u64,
    /// Cumulative transmitted payload bytes attributed during this Fluxus session.
    #[ts(type = "number")]
    pub session_tx: u64,
    /// Number of currently tracked active TCP sockets for this app.
    pub connection_count: u32,
    /// Active OS PIDs owning sockets for this app on the current tick (`[]` if vanished or UID group).
    pub pids: Vec<u32>,
}

/// Unattributed bandwidth residual (`max(0, iface_total - sum(apps))`) per direction.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct OtherTraffic {
    /// Unattributed receive throughput in bytes per second.
    pub rx_bytes_per_sec: f64,
    /// Unattributed transmit throughput in bytes per second.
    pub tx_bytes_per_sec: f64,
}

/// Per-tick diagnostics for per-app socket collection and attribution.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct CollectionStats {
    /// Number of sockets evaluated in the tick (after optional loopback filtering).
    pub sockets_seen: u32,
    /// Number of sockets attributed to a real process (vs UID fallback).
    pub sockets_attributed: u32,
    /// Wall-clock duration of socket dump + attribution + aggregation in milliseconds.
    #[ts(type = "number")]
    pub collection_ms: u64,
}

/// Single per-app bandwidth summary tick emitted via `"network://apps"`.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AppsTick {
    /// Unix epoch timestamp in milliseconds when this tick was computed.
    #[ts(type = "number")]
    pub timestamp_ms: u64,
    /// Per-app samples sorted by rate desc, session total desc, then name asc.
    pub apps: Vec<AppSample>,
    /// Residual bandwidth not explained by tracked TCP sockets.
    pub other: OtherTraffic,
    /// Collector timing and attribution diagnostics.
    pub stats: CollectionStats,
}

impl AppsTick {
    /// Returns an empty zeroed tick before the first per-app sample completes.
    pub fn zeroed() -> Self {
        Self {
            timestamp_ms: 0,
            apps: Vec::new(),
            other: OtherTraffic::default(),
            stats: CollectionStats::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Exports TypeScript definitions for all shared wire-contract models into `src/types/generated/`.
    #[test]
    fn export_bindings() {
        let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/types/generated");
        let cfg = ts_rs::Config::default()
            .with_out_dir(&out_dir)
            .with_large_int("number");
        NetworkTick::export_all(&cfg).expect("export NetworkTick bindings");
        TotalUsage::export_all(&cfg).expect("export TotalUsage bindings");
        DayUsage::export_all(&cfg).expect("export DayUsage bindings");
        MonthUsage::export_all(&cfg).expect("export MonthUsage bindings");
        InterfaceUsage::export_all(&cfg).expect("export InterfaceUsage bindings");
        HourlyUsageRow::export_all(&cfg).expect("export HourlyUsageRow bindings");
        ExportFormat::export_all(&cfg).expect("export ExportFormat bindings");
        WarningEvent::export_all(&cfg).expect("export WarningEvent bindings");
        ThemePreference::export_all(&cfg).expect("export ThemePreference bindings");
        AppSettings::export_all(&cfg).expect("export AppSettings bindings");
        AppsTick::export_all(&cfg).expect("export AppsTick bindings");
        AppUsage::export_all(&cfg).expect("export AppUsage bindings");
        AppHourlyUsageRow::export_all(&cfg).expect("export AppHourlyUsageRow bindings");
        ExportScope::export_all(&cfg).expect("export ExportScope bindings");
    }
}
