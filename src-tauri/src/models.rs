use serde::{Deserialize, Deserializer, Serialize};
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
#[derive(Debug, Clone, Default, Serialize, PartialEq, TS)]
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
    /// Network interface name (`"*"` for legacy v0.2.0 rows recorded prior to interface tracking).
    pub interface: String,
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

/// Current settings file format version.
pub const CURRENT_SETTINGS_VERSION: u32 = 1;
/// Banner ID for the Phase 2 per-app TCP/UDP limitations notice.
pub const APPS_LIMITATIONS_BANNER_ID: &str = "apps_limitations";

fn default_settings_version() -> u32 {
    CURRENT_SETTINGS_VERSION
}

fn default_sample_interval_ms() -> u64 {
    1_000
}

fn default_exclude_loopback() -> bool {
    true
}

fn default_timezone() -> String {
    "auto".to_string()
}

fn default_notifications_enabled() -> bool {
    true
}

fn default_billing_cycle_day() -> u8 {
    1
}

fn default_cap_thresholds() -> Vec<u8> {
    vec![80, 100]
}

fn default_true() -> bool {
    true
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Versioned, validated user preferences persisted in `settings.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct Settings {
    /// Settings schema version.
    #[serde(default = "default_settings_version")]
    pub version: u32,
    /// Sampler polling interval in milliseconds (clamped to `250..=10_000`).
    #[serde(default = "default_sample_interval_ms")]
    #[ts(type = "number")]
    pub sample_interval_ms: u64,
    /// Active UI theme preference.
    #[serde(default)]
    pub theme: ThemePreference,
    /// Whether loopback-only TCP sockets (`127.0.0.0/8`, `::1`) are excluded from per-app stats.
    #[serde(default = "default_exclude_loopback")]
    pub exclude_loopback: bool,
    /// Usage history retention window in days (`None` keeps all history forever).
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// Display timezone (`"auto"` or an IANA timezone name).
    #[serde(default = "default_timezone")]
    pub timezone: String,
    /// Whether closing the main window minimizes to the system tray (used in sub-phase 3.4).
    #[serde(default)]
    pub close_to_tray: bool,
    /// Whether Fluxus starts minimized to the tray (used in sub-phase 3.4).
    #[serde(default)]
    pub start_minimized: bool,
    /// Whether Fluxus launches automatically on desktop login (used in sub-phase 3.4).
    #[serde(default)]
    pub autostart: bool,
    /// Whether desktop cap/alert notifications are enabled (used in sub-phase 3.3).
    #[serde(default = "default_notifications_enabled")]
    pub notifications_enabled: bool,
    /// Identifiers of informational banners dismissed by the user.
    #[serde(default)]
    pub dismissed_banners: Vec<String>,
    /// Day of the month (`1..=31`, clamped to month length) on which billing-cycle caps reset.
    #[serde(default = "default_billing_cycle_day")]
    pub billing_cycle_day: u8,
    /// First day of the week used for weekly data caps (`"monday"` or `"sunday"`).
    #[serde(default)]
    pub week_start: WeekStart,
    /// Configured bandwidth data caps (evaluated after each storage flush; max 20).
    #[serde(default)]
    pub data_caps: Vec<DataCap>,
    /// Configured real-time throughput alert rules (evaluated per tick; max 20).
    #[serde(default)]
    pub alert_rules: Vec<AlertRule>,
    /// Whether opt-in reverse DNS hostname lookup is enabled in the Connections view (off by default).
    #[serde(default)]
    pub reverse_dns_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_SETTINGS_VERSION,
            sample_interval_ms: default_sample_interval_ms(),
            theme: ThemePreference::System,
            exclude_loopback: default_exclude_loopback(),
            retention_days: None,
            timezone: default_timezone(),
            close_to_tray: false,
            start_minimized: false,
            autostart: false,
            notifications_enabled: default_notifications_enabled(),
            dismissed_banners: Vec::new(),
            billing_cycle_day: default_billing_cycle_day(),
            week_start: WeekStart::default(),
            data_caps: Vec::new(),
            alert_rules: Vec::new(),
            reverse_dns_enabled: false,
        }
    }
}

/// Partial settings update payload accepted by `update_settings`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase", optional_fields)]
pub struct SettingsPatch {
    /// Updated sampler polling interval in milliseconds.
    #[ts(optional, type = "number")]
    pub sample_interval_ms: Option<u64>,
    /// Updated UI theme preference.
    pub theme: Option<ThemePreference>,
    /// Updated loopback exclusion flag for per-app stats.
    pub exclude_loopback: Option<bool>,
    /// Updated retention window (`None` omits change, `Some(None)` sets keep forever).
    #[serde(default, deserialize_with = "deserialize_double_option")]
    #[ts(optional, type = "number | null")]
    pub retention_days: Option<Option<u32>>,
    /// Updated timezone preference (`"auto"` or IANA name).
    pub timezone: Option<String>,
    /// Updated close-to-tray preference.
    pub close_to_tray: Option<bool>,
    /// Updated start-minimized preference.
    pub start_minimized: Option<bool>,
    /// Updated autostart preference.
    pub autostart: Option<bool>,
    /// Updated notifications-enabled preference.
    pub notifications_enabled: Option<bool>,
    /// Updated list of dismissed banner IDs.
    pub dismissed_banners: Option<Vec<String>>,
    /// Updated billing cycle reset day (`1..=31`).
    pub billing_cycle_day: Option<u8>,
    /// Updated weekly cap start day.
    pub week_start: Option<WeekStart>,
    /// Updated list of configured data caps.
    pub data_caps: Option<Vec<DataCap>>,
    /// Updated list of configured rate alert rules.
    pub alert_rules: Option<Vec<AlertRule>>,
    /// Updated opt-in reverse DNS setting.
    pub reverse_dns_enabled: Option<bool>,
}

/// First day of the week used for weekly data caps.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum WeekStart {
    /// Week begins on Monday.
    #[default]
    Monday,
    /// Week begins on Sunday.
    Sunday,
}

/// Traffic direction evaluated by a data cap or rate alert rule.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum TrafficDirection {
    /// Combined receive + transmit traffic.
    #[default]
    Total,
    /// Receive (download) traffic only.
    Download,
    /// Transmit (upload) traffic only.
    Upload,
}

/// Reset cadence for a configured data cap.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum CapPeriod {
    /// Resets daily at local midnight.
    Daily,
    /// Resets weekly at local midnight on `weekStart`.
    Weekly,
    /// Resets monthly on the 1st at local midnight.
    #[default]
    Monthly,
    /// Resets monthly on `billingCycleDay` (clamped to month length) at local midnight.
    BillingCycle,
}

/// Target scope for a data cap.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(tag = "kind", content = "target", rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum CapScope {
    /// Host-wide aggregate across all non-loopback interfaces.
    #[default]
    Total,
    /// Single network interface by name (e.g. `"wlan0"`).
    Interface(String),
    /// Single application by `appId`.
    App(String),
}

/// User-configured bandwidth data cap persisted in `settings.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DataCap {
    /// Stable unique identifier.
    pub id: String,
    /// Human-readable label shown in Live & Settings.
    pub name: String,
    /// Whether this cap is actively evaluated.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Traffic scope (`total`, `interface`, or `app`).
    #[serde(default)]
    pub scope: CapScope,
    /// Traffic direction (`total`, `download`, or `upload`).
    #[serde(default)]
    pub direction: TrafficDirection,
    /// Reset period (`daily`, `weekly`, `monthly`, or `billingCycle`).
    #[serde(default)]
    pub period: CapPeriod,
    /// Usage limit in bytes.
    #[ts(type = "number")]
    pub limit_bytes: u64,
    /// Percentage thresholds that trigger alerts (default `[80, 100]`).
    #[serde(default = "default_cap_thresholds")]
    pub thresholds_percent: Vec<u8>,
}

impl Default for DataCap {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            scope: CapScope::Total,
            direction: TrafficDirection::Total,
            period: CapPeriod::Monthly,
            limit_bytes: 50 * 1024 * 1024 * 1024,
            thresholds_percent: default_cap_thresholds(),
        }
    }
}

/// Target scope for a real-time rate alert rule.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(tag = "kind", content = "target", rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum AlertScope {
    /// Host-wide aggregate throughput.
    #[default]
    Total,
    /// Single application by `appId`.
    App(String),
}

/// User-configured sustained throughput alert rule persisted in `settings.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AlertRule {
    /// Stable unique identifier.
    pub id: String,
    /// Human-readable label shown in Settings and alert messages.
    pub name: String,
    /// Whether this rule is actively evaluated.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Traffic scope (`total` or `app`).
    #[serde(default)]
    pub scope: AlertScope,
    /// Traffic direction (`total`, `download`, or `upload`).
    #[serde(default)]
    pub direction: TrafficDirection,
    /// Sustained throughput threshold in bytes per second.
    #[ts(type = "number")]
    pub threshold_bytes_per_sec: u64,
    /// Minimum continuous duration in seconds above threshold before firing.
    pub duration_secs: u32,
    /// Minimum cooldown in seconds before re-firing.
    pub cooldown_secs: u32,
}

impl Default for AlertRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            scope: AlertScope::Total,
            direction: TrafficDirection::Total,
            threshold_bytes_per_sec: 10 * 1024 * 1024,
            duration_secs: 10,
            cooldown_secs: 300,
        }
    }
}

/// Current status level of a data cap.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum CapState {
    /// Usage is below all configured warning thresholds and under 100%.
    #[default]
    Ok,
    /// Usage crossed at least one warning threshold below 100%.
    Warning,
    /// Usage reached or exceeded 100% of the cap limit.
    Exceeded,
}

/// Live evaluation status for a single enabled [`DataCap`], emitted via `"network://caps"`.
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct CapStatus {
    /// Matching [`DataCap::id`].
    pub cap_id: String,
    /// Persisted + unflushed bytes used in the current period.
    #[ts(type = "number")]
    pub used_bytes: u64,
    /// Configured cap limit in bytes.
    #[ts(type = "number")]
    pub limit_bytes: u64,
    /// Percentage of `limit_bytes` used (`0.0..`).
    pub percent: f64,
    /// Current period start timestamp in UTC milliseconds (inclusive).
    #[ts(type = "number")]
    pub period_start_ms: i64,
    /// Current period end timestamp in UTC milliseconds (exclusive).
    #[ts(type = "number")]
    pub period_end_ms: i64,
    /// Derived status level (`ok`, `warning`, or `exceeded`).
    pub state: CapState,
    /// Linear end-of-period usage projection in bytes (available after >=10% of the period elapses).
    #[ts(type = "number | null")]
    pub projected_bytes: Option<u64>,
}

/// Origin category of a fired [`AlertRecord`].
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum AlertKind {
    /// Fired by crossing a [`DataCap`] threshold.
    Cap,
    /// Fired by sustaining an [`AlertRule`] throughput threshold.
    Rate,
}

/// Persisted alert history entry and payload for `"fluxus://alert"` events.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct AlertRecord {
    /// Unique alert record ID.
    pub id: String,
    /// Alert category (`cap` or `rate`).
    pub kind: AlertKind,
    /// Short alert title.
    pub title: String,
    /// Descriptive alert message.
    pub message: String,
    /// Unix epoch timestamp in milliseconds when the alert fired.
    #[ts(type = "number")]
    pub fired_at_ms: i64,
}

/// Describes a single settings field that was clamped or normalized during validation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct FieldAdjustment {
    /// CamelCase field name that was adjusted.
    pub field: String,
    /// Human-readable reason explaining the adjustment.
    pub reason: String,
}

/// Result returned by `update_settings` containing the persisted `Settings` and any adjusted fields.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct UpdateSettingsResult {
    /// Validated and persisted settings.
    pub settings: Settings,
    /// Fields that were clamped or normalized instead of silently rejected.
    pub adjusted: Vec<FieldAdjustment>,
}

/// Row counts across all SQLite tables in `fluxus.db`.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DbTableCounts {
    /// Row count in `usage_hourly`.
    #[ts(type = "number")]
    pub usage_hourly: u64,
    /// Row count in `apps`.
    #[ts(type = "number")]
    pub apps: u64,
    /// Row count in `app_usage_iface_hourly`.
    #[ts(type = "number")]
    pub app_usage_iface_hourly: u64,
    /// Row count in `cap_events`.
    #[ts(type = "number")]
    pub cap_events: u64,
    /// Row count in `alerts`.
    #[ts(type = "number")]
    pub alerts: u64,
    /// Row count in `meta`.
    #[ts(type = "number")]
    pub meta: u64,
}

/// Storage statistics and metadata for the active SQLite usage database.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DbInfo {
    /// Filesystem path to the SQLite database file.
    pub path: String,
    /// Main database file size in bytes.
    #[ts(type = "number")]
    pub size_bytes: u64,
    /// Write-ahead log (`-wal`) file size in bytes (`0` if absent).
    #[ts(type = "number")]
    pub wal_size_bytes: u64,
    /// Live row counts per database table.
    pub row_counts: DbTableCounts,
    /// Earliest persisted bucket timestamp in milliseconds, if any data exists.
    #[ts(type = "number | null")]
    pub oldest_bucket_ms: Option<i64>,
    /// Latest persisted bucket timestamp in milliseconds, if any data exists.
    #[ts(type = "number | null")]
    pub newest_bucket_ms: Option<i64>,
    /// Current database schema version stored in `meta`.
    pub schema_version: u32,
}

/// File size metrics reported after running `VACUUM`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct VacuumResult {
    /// Combined DB + WAL size in bytes before vacuuming.
    #[ts(type = "number")]
    pub size_before_bytes: u64,
    /// Combined DB + WAL size in bytes after vacuuming.
    #[ts(type = "number")]
    pub size_after_bytes: u64,
}

/// Result returned when staging a validated backup database for restore on next launch.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct RestoreResult {
    /// Machine/user status string (`"restart required"`).
    pub status: String,
    /// Always `true` when staged successfully; Fluxus applies the staged file on next launch.
    pub restart_required: bool,
    /// Path to the timestamped pre-restore safety backup of the current database.
    pub safety_backup_path: String,
}

/// Runtime status of the per-app `NETLINK_SOCK_DIAG` collector.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum PerAppStatus {
    /// Per-app collector has not completed startup initialization yet.
    #[default]
    Initializing,
    /// Per-app collector is running normally.
    Active,
    /// Per-app collector is disabled due to missing kernel support or permissions.
    Unavailable,
}

/// Privacy-safe runtime and environment diagnostics for support and bug reports.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DiagnosticsInfo {
    /// Fluxus application version.
    pub app_version: String,
    /// Tauri framework version.
    pub tauri_version: String,
    /// System WebView runtime version.
    pub webview_version: String,
    /// Linux kernel release string (from `/proc/sys/kernel/osrelease`; no hostname).
    pub kernel: String,
    /// Linux distribution name (from `/etc/os-release`).
    pub distro: String,
    /// Whether `NETLINK_SOCK_DIAG` is currently available.
    pub sock_diag_available: bool,
    /// Current per-app collector status.
    pub per_app_status: PerAppStatus,
    /// Database path (with home directory redacted to `~`).
    pub db_path: String,
    /// Settings file path (with home directory redacted to `~`).
    pub settings_path: String,
    /// Whether the background network sampler is currently running.
    pub sampler_running: bool,
    /// Whether the Linux StatusNotifier/AppIndicator tray host is available.
    pub tray_available: bool,
    /// Seconds elapsed since Fluxus started.
    #[ts(type = "number")]
    pub uptime_secs: u64,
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
    /// Active interface scope (`None` for host-wide aggregate across non-loopback interfaces).
    pub interface: Option<String>,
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
            interface: None,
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
        Settings::export_all(&cfg).expect("export Settings bindings");
        SettingsPatch::export_all(&cfg).expect("export SettingsPatch bindings");
        FieldAdjustment::export_all(&cfg).expect("export FieldAdjustment bindings");
        UpdateSettingsResult::export_all(&cfg).expect("export UpdateSettingsResult bindings");
        DbTableCounts::export_all(&cfg).expect("export DbTableCounts bindings");
        DbInfo::export_all(&cfg).expect("export DbInfo bindings");
        VacuumResult::export_all(&cfg).expect("export VacuumResult bindings");
        RestoreResult::export_all(&cfg).expect("export RestoreResult bindings");
        PerAppStatus::export_all(&cfg).expect("export PerAppStatus bindings");
        DiagnosticsInfo::export_all(&cfg).expect("export DiagnosticsInfo bindings");
        AppsTick::export_all(&cfg).expect("export AppsTick bindings");
        AppUsage::export_all(&cfg).expect("export AppUsage bindings");
        AppHourlyUsageRow::export_all(&cfg).expect("export AppHourlyUsageRow bindings");
        ExportScope::export_all(&cfg).expect("export ExportScope bindings");
        CapStatus::export_all(&cfg).expect("export CapStatus bindings");
        AlertRecord::export_all(&cfg).expect("export AlertRecord bindings");
        ConnectionFilter::export_all(&cfg).expect("export ConnectionFilter bindings");
        ConnectionPage::export_all(&cfg).expect("export ConnectionPage bindings");
    }
}

/// Filter, pagination, and listening-port options for [`get_connections`].
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase", optional_fields)]
pub struct ConnectionFilter {
    /// Optional application ID to filter by.
    pub app_id: Option<String>,
    /// Optional list of TCP states to include (e.g. `["ESTABLISHED", "TIME_WAIT"]`).
    pub state: Option<Vec<String>>,
    /// Optional case-insensitive search substring across app, address, port, service, or hostname.
    pub search: Option<String>,
    /// Maximum items to return (default `200`, clamped to `1..=500`).
    pub limit: Option<u32>,
    /// Pagination offset into the filtered, sorted connection list.
    pub offset: Option<u32>,
    /// Whether to include the lightweight listening ports list in the response.
    pub include_listening: Option<bool>,
}

/// Live TCP connection snapshot for the on-demand Connection Inspector (never persisted or exported).
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct ConnectionInfo {
    /// Stable kernel socket cookie (or fallback inode key) formatted as a string.
    pub cookie: String,
    /// Owning application identifier.
    pub app_id: String,
    /// Owning application display name.
    pub app_name: String,
    /// IP family (`"ipv4"` or `"ipv6"`).
    pub family: String,
    /// Kernel TCP state name (for example `"ESTABLISHED"` or `"TIME_WAIT"`).
    pub state: String,
    /// Local IP address.
    pub local_addr: String,
    /// Local TCP port.
    pub local_port: u16,
    /// Remote peer IP address.
    pub remote_addr: String,
    /// Remote peer TCP port.
    pub remote_port: u16,
    /// Well-known or `/etc/services` TCP service name for `remotePort`, if known.
    pub service_name: Option<String>,
    /// Reverse-DNS hostname for `remoteAddr` (only populated when `reverseDnsEnabled` is true).
    pub hostname: Option<String>,
    /// Current receive rate in bytes per second.
    pub rx_bytes_per_sec: f64,
    /// Current transmit rate in bytes per second.
    pub tx_bytes_per_sec: f64,
    /// Cumulative received bytes since first seen by Fluxus.
    #[ts(type = "number")]
    pub rx_bytes: u64,
    /// Cumulative transmitted bytes since first seen by Fluxus.
    #[ts(type = "number")]
    pub tx_bytes: u64,
    /// Seconds elapsed since Fluxus first observed this socket.
    #[ts(type = "number")]
    pub age_secs: u64,
}

/// Lightweight listening TCP socket entry (shown only when `includeListening` is true).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct ListeningPortInfo {
    /// Owning application identifier.
    pub app_id: String,
    /// Owning application display name.
    pub app_name: String,
    /// IP family (`"ipv4"` or `"ipv6"`).
    pub family: String,
    /// Bound local IP address.
    pub local_addr: String,
    /// Bound local TCP port.
    pub local_port: u16,
    /// Well-known or `/etc/services` TCP service name for `localPort`, if known.
    pub service_name: Option<String>,
}

/// Paginated response returned by `get_connections`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct ConnectionPage {
    /// Connections in the requested page.
    pub items: Vec<ConnectionInfo>,
    /// Total number of matching connections before pagination.
    #[ts(type = "number")]
    pub total: usize,
    /// Effective page size used (`1..=500`).
    pub limit: u32,
    /// Offset applied.
    pub offset: u32,
    /// Lightweight list of listening TCP ports (empty unless `includeListening` is true).
    pub listening: Vec<ListeningPortInfo>,
}
