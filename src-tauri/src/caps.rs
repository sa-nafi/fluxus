use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{
    DateTime, Datelike, Days, Duration as ChronoDuration, Local, LocalResult, NaiveDate, TimeZone,
    Utc,
};
use chrono_tz::Tz;
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::models::{
    AlertKind, AlertRecord, AlertRule, AlertScope, AppsTick, CapPeriod, CapScope, CapState,
    CapStatus, NetworkTick, Settings, TrafficDirection, WeekStart,
};
use crate::settings::{MAX_DATA_CAPS, SettingsStore};
use crate::storage::{PendingUsageSnapshot, StorageWriter, UsageStorage};

/// Tauri event name emitted after each data cap evaluation (`Vec<CapStatus>`).
pub const NETWORK_CAPS_EVENT: &str = "network://caps";
/// Tauri event name emitted when a cap threshold or rate alert fires (`AlertRecord`).
pub const ALERT_EVENT: &str = "fluxus://alert";
/// Maximum number of persisted alert history records retained in SQLite.
pub const MAX_ALERT_HISTORY: usize = 200;

/// Evaluates data caps and rate alert rules, persists alert history, and dispatches notifications.
#[derive(Debug)]
pub struct AlertManager {
    storage: Option<Arc<UsageStorage>>,
    writer: Option<Arc<StorageWriter>>,
    settings: Arc<SettingsStore>,
    app: Option<AppHandle>,
    latest_caps: RwLock<Vec<CapStatus>>,
    rate_tracker: Mutex<RateAlertTracker>,
}

impl AlertManager {
    /// Creates a new [`AlertManager`] wired to storage, settings, and optional Tauri `AppHandle`.
    pub fn new(
        storage: Option<Arc<UsageStorage>>,
        writer: Option<Arc<StorageWriter>>,
        settings: Arc<SettingsStore>,
        app: Option<AppHandle>,
    ) -> Self {
        Self {
            storage,
            writer,
            settings,
            app,
            latest_caps: RwLock::new(Vec::new()),
            rate_tracker: Mutex::new(RateAlertTracker::new()),
        }
    }

    /// Returns the most recently evaluated [`CapStatus`] list.
    pub fn latest_cap_statuses(&self) -> Vec<CapStatus> {
        self.latest_caps
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Evaluates all enabled data caps using persisted + unflushed deltas, updates cache,
    /// emits `"network://caps"`, and fires any newly crossed threshold alerts.
    pub fn evaluate_caps(&self) -> anyhow::Result<Vec<CapStatus>> {
        let now_ms = current_utc_millis();
        let settings = self.settings.get()?;
        let pending = self
            .writer
            .as_ref()
            .map(|w| w.pending_snapshot())
            .unwrap_or_default();

        let (statuses, fired_alerts) =
            evaluate_caps_with_clock(self.storage.as_deref(), &pending, &settings, now_ms)?;

        if let Ok(mut guard) = self.latest_caps.write() {
            *guard = statuses.clone();
        }

        if let Some(app) = &self.app
            && let Err(err) = app.emit(NETWORK_CAPS_EVENT, &statuses)
        {
            tracing::warn!(error = %err, "failed to emit network://caps event");
        }

        for alert in fired_alerts {
            self.dispatch_alert(&alert, settings.notifications_enabled);
        }

        Ok(statuses)
    }

    /// Evaluates host-wide (`Total`) rate alert rules against `tick` without blocking on DB reads.
    pub fn evaluate_network_tick(&self, tick: &NetworkTick) {
        let Ok(settings) = self.settings.get() else {
            return;
        };
        if settings.alert_rules.is_empty() {
            return;
        }
        let now_ms = tick.timestamp_ms;
        let fired = {
            let Ok(mut tracker) = self.rate_tracker.lock() else {
                return;
            };
            tracker.evaluate_network(&settings.alert_rules, tick, now_ms)
        };
        self.persist_and_dispatch_rate_alerts(fired, settings.notifications_enabled);
    }

    /// Evaluates per-app (`App`) rate alert rules against `tick` without blocking on DB reads.
    pub fn evaluate_apps_tick(&self, tick: &AppsTick) {
        let Ok(settings) = self.settings.get() else {
            return;
        };
        if settings.alert_rules.is_empty() {
            return;
        }
        let now_ms = tick.timestamp_ms;
        let fired = {
            let Ok(mut tracker) = self.rate_tracker.lock() else {
                return;
            };
            tracker.evaluate_apps(&settings.alert_rules, tick, now_ms)
        };
        self.persist_and_dispatch_rate_alerts(fired, settings.notifications_enabled);
    }

    fn persist_and_dispatch_rate_alerts(
        &self,
        alerts: Vec<AlertRecord>,
        notifications_enabled: bool,
    ) {
        if alerts.is_empty() {
            return;
        }

        for alert in &alerts {
            self.dispatch_alert(alert, notifications_enabled);
        }

        if let Some(storage) = self.storage.clone() {
            let to_store = alerts;
            tokio::task::spawn_blocking(move || {
                for alert in to_store {
                    if let Err(err) = storage.insert_alert_and_prune(&alert, MAX_ALERT_HISTORY) {
                        tracing::warn!(error = %err, alert_id = %alert.id, "failed to persist rate alert");
                    }
                }
            });
        }
    }

    fn dispatch_alert(&self, alert: &AlertRecord, notifications_enabled: bool) {
        let Some(app) = &self.app else {
            return;
        };

        if let Err(err) = app.emit(ALERT_EVENT, alert) {
            tracing::warn!(error = %err, alert_id = %alert.id, "failed to emit fluxus://alert");
        }

        if notifications_enabled
            && let Err(err) = app
                .notification()
                .builder()
                .title(&alert.title)
                .body(&alert.message)
                .show()
        {
            tracing::debug!(
                error = %err,
                alert_id = %alert.id,
                "desktop notification unavailable; relying on in-app alert toast"
            );
        }
    }
}

/// Evaluates enabled data caps against `storage` + `pending` at `now_ms`.
///
/// Exposed for deterministic unit and integration testing without a Tauri `AppHandle`.
pub fn evaluate_caps_with_clock(
    storage: Option<&UsageStorage>,
    pending: &PendingUsageSnapshot,
    settings: &Settings,
    now_ms: i64,
) -> anyhow::Result<(Vec<CapStatus>, Vec<AlertRecord>)> {
    let mut statuses = Vec::new();
    let mut fired_alerts = Vec::new();

    for cap in settings
        .data_caps
        .iter()
        .filter(|c| c.enabled)
        .take(MAX_DATA_CAPS)
    {
        let (period_start_ms, period_end_ms) = compute_period_bounds(
            cap.period,
            settings.week_start,
            settings.billing_cycle_day,
            &settings.timezone,
            now_ms,
        );
        let period_start_secs = period_start_ms.div_euclid(1_000);
        let period_end_secs = period_end_ms.div_euclid(1_000);

        let (db_rx, db_tx) = match storage {
            Some(db) => db.sum_usage_in_range(period_start_secs, period_end_secs, &cap.scope)?,
            None => (0, 0),
        };
        let (pend_rx, pend_tx) =
            pending_usage_in_range(pending, period_start_secs, period_end_secs, &cap.scope);

        let total_rx = db_rx.saturating_add(pend_rx);
        let total_tx = db_tx.saturating_add(pend_tx);
        let used_bytes = match cap.direction {
            TrafficDirection::Total => total_rx.saturating_add(total_tx),
            TrafficDirection::Download => total_rx,
            TrafficDirection::Upload => total_tx,
        };

        let limit_bytes = cap.limit_bytes.max(1);
        let percent = (used_bytes as f64 / limit_bytes as f64) * 100.0;
        let projected_bytes =
            compute_projected_bytes(used_bytes, period_start_ms, period_end_ms, now_ms);

        let mut thresholds = cap.thresholds_percent.clone();
        thresholds.sort_unstable();
        thresholds.dedup();

        let state = if used_bytes >= limit_bytes || percent >= 100.0 {
            CapState::Exceeded
        } else if thresholds.iter().any(|&t| percent >= f64::from(t)) {
            CapState::Warning
        } else {
            CapState::Ok
        };

        for threshold in thresholds {
            if percent < f64::from(threshold) {
                continue;
            }
            let should_fire = match storage {
                Some(db) => {
                    db.record_cap_event_if_new(&cap.id, period_start_secs, threshold, now_ms)?
                }
                None => false,
            };
            if should_fire {
                let record = AlertRecord {
                    id: format!("cap-{}-{}-{}", cap.id, period_start_secs, threshold),
                    kind: AlertKind::Cap,
                    title: if threshold >= 100 {
                        format!("Data cap exceeded: {}", cap.name)
                    } else {
                        format!("Data cap at {threshold}%: {}", cap.name)
                    },
                    message: format!(
                        "{} reached {:.0}% ({} of {}).",
                        cap.name,
                        percent,
                        format_bytes_human(used_bytes),
                        format_bytes_human(limit_bytes),
                    ),
                    fired_at_ms: now_ms,
                };
                if let Some(db) = storage {
                    db.insert_alert_and_prune(&record, MAX_ALERT_HISTORY)?;
                }
                fired_alerts.push(record);
            }
        }

        statuses.push(CapStatus {
            cap_id: cap.id.clone(),
            used_bytes,
            limit_bytes,
            percent,
            period_start_ms,
            period_end_ms,
            state,
            projected_bytes,
        });
    }

    Ok((statuses, fired_alerts))
}

/// Computes `(period_start_ms, period_end_ms)` in UTC milliseconds for `period` in `timezone`.
///
/// Boundaries are anchored to exact local midnight (`00:00:00`) using `chrono` / `chrono-tz`.
/// Because SQLite usage buckets (`bucket_start`) are UTC hour-aligned, timezones with `:30` or `:45`
/// offsets have an edge attribution tolerance of at most one hour at period boundaries.
pub fn compute_period_bounds(
    period: CapPeriod,
    week_start: WeekStart,
    billing_cycle_day: u8,
    timezone: &str,
    now_ms: i64,
) -> (i64, i64) {
    let now_utc = DateTime::<Utc>::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);
    let trimmed = timezone.trim();
    if trimmed.is_empty() || trimmed == "auto" {
        return compute_bounds_in_tz(&Local, period, week_start, billing_cycle_day, now_utc);
    }
    if let Ok(tz) = trimmed.parse::<Tz>() {
        return compute_bounds_in_tz(&tz, period, week_start, billing_cycle_day, now_utc);
    }
    compute_bounds_in_tz(&Local, period, week_start, billing_cycle_day, now_utc)
}

fn compute_bounds_in_tz<Z: TimeZone>(
    tz: &Z,
    period: CapPeriod,
    week_start: WeekStart,
    billing_cycle_day: u8,
    now_utc: DateTime<Utc>,
) -> (i64, i64) {
    let local_date = now_utc.with_timezone(tz).date_naive();
    let clamped_cycle_day = billing_cycle_day.clamp(1, 31);

    let (start_date, end_date) = match period {
        CapPeriod::Daily => (
            local_date,
            local_date
                .checked_add_days(Days::new(1))
                .unwrap_or(local_date),
        ),
        CapPeriod::Weekly => {
            let offset = match week_start {
                WeekStart::Monday => local_date.weekday().num_days_from_monday(),
                WeekStart::Sunday => local_date.weekday().num_days_from_sunday(),
            };
            let start = local_date
                .checked_sub_days(Days::new(u64::from(offset)))
                .unwrap_or(local_date);
            let end = start.checked_add_days(Days::new(7)).unwrap_or(start);
            (start, end)
        }
        CapPeriod::Monthly => {
            let start = NaiveDate::from_ymd_opt(local_date.year(), local_date.month(), 1)
                .unwrap_or(local_date);
            let (ny, nm) = next_year_month(local_date.year(), local_date.month());
            let end = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap_or(local_date);
            (start, end)
        }
        CapPeriod::BillingCycle => {
            let this_cycle =
                clamped_date_in_month(local_date.year(), local_date.month(), clamped_cycle_day);
            if local_date >= this_cycle {
                let (ny, nm) = next_year_month(local_date.year(), local_date.month());
                let next_cycle = clamped_date_in_month(ny, nm, clamped_cycle_day);
                (this_cycle, next_cycle)
            } else {
                let (py, pm) = prev_year_month(local_date.year(), local_date.month());
                let prev_cycle = clamped_date_in_month(py, pm, clamped_cycle_day);
                (prev_cycle, this_cycle)
            }
        }
    };

    (
        local_midnight_utc_ms(tz, start_date),
        local_midnight_utc_ms(tz, end_date),
    )
}

fn local_midnight_utc_ms<Z: TimeZone>(tz: &Z, date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).expect("00:00:00 is always valid");
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => dt.timestamp_millis(),
        LocalResult::None => {
            // Handle spring-forward DST gaps starting exactly at midnight by advancing
            // minute-by-minute to the first valid local instant of that day.
            for mins in 1..=180 {
                let candidate = naive + ChronoDuration::minutes(mins);
                match tz.from_local_datetime(&candidate) {
                    LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => {
                        return dt.timestamp_millis();
                    }
                    LocalResult::None => continue,
                }
            }
            DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc).timestamp_millis()
        }
    }
}

fn next_year_month(year: i32, month: u32) -> (i32, u32) {
    if month >= 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

fn prev_year_month(year: i32, month: u32) -> (i32, u32) {
    if month <= 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("day 1 always valid");
    let (ny, nm) = next_year_month(year, month);
    let next_first = NaiveDate::from_ymd_opt(ny, nm, 1).expect("next day 1 always valid");
    u32::try_from(next_first.signed_duration_since(first).num_days()).unwrap_or(28)
}

fn clamped_date_in_month(year: i32, month: u32, day: u8) -> NaiveDate {
    let max_day = days_in_month(year, month);
    let clamped = u32::from(day).min(max_day).max(1);
    NaiveDate::from_ymd_opt(year, month, clamped).expect("clamped day is valid")
}

fn pending_usage_in_range(
    pending: &PendingUsageSnapshot,
    from_secs: i64,
    to_secs: i64,
    scope: &CapScope,
) -> (u64, u64) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    match scope {
        CapScope::Total => {
            for (&(bucket_start, _), &(r, t)) in &pending.ifaces {
                if bucket_start >= from_secs && bucket_start < to_secs {
                    rx = rx.saturating_add(r);
                    tx = tx.saturating_add(t);
                }
            }
        }
        CapScope::Interface(target) => {
            for ((bucket_start, iface), &(r, t)) in &pending.ifaces {
                if iface == target && *bucket_start >= from_secs && *bucket_start < to_secs {
                    rx = rx.saturating_add(r);
                    tx = tx.saturating_add(t);
                }
            }
        }
        CapScope::App(target) => {
            for ((bucket_start, app_id, _), &(r, t)) in &pending.app_buckets {
                if app_id == target && *bucket_start >= from_secs && *bucket_start < to_secs {
                    rx = rx.saturating_add(r);
                    tx = tx.saturating_add(t);
                }
            }
        }
    }
    (rx, tx)
}

fn compute_projected_bytes(
    used_bytes: u64,
    period_start_ms: i64,
    period_end_ms: i64,
    now_ms: i64,
) -> Option<u64> {
    let duration_ms = period_end_ms.saturating_sub(period_start_ms);
    if duration_ms <= 0 {
        return None;
    }
    let elapsed_ms = now_ms.saturating_sub(period_start_ms).clamp(0, duration_ms);
    if elapsed_ms <= 0 || (elapsed_ms as i128) * 10 < (duration_ms as i128) {
        return None;
    }
    let projected = (used_bytes as f64) * (duration_ms as f64) / (elapsed_ms as f64);
    if projected.is_finite() && projected >= 0.0 {
        Some(projected.round() as u64)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuleSignature {
    scope: AlertScope,
    direction: TrafficDirection,
    threshold_bytes_per_sec: u64,
    duration_secs: u32,
    cooldown_secs: u32,
}

#[derive(Debug, Clone)]
struct RuleRuntimeState {
    signature: RuleSignature,
    above_since_ms: Option<u64>,
    last_fired_ms: Option<u64>,
}

/// Pure in-memory rate alert evaluator with explicit timestamp input for deterministic testing.
#[derive(Debug, Default)]
pub struct RateAlertTracker {
    states: HashMap<String, RuleRuntimeState>,
}

impl RateAlertTracker {
    /// Creates an empty [`RateAlertTracker`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates enabled `AlertScope::Total` rules against `tick` at `now_ms`.
    pub fn evaluate_network(
        &mut self,
        rules: &[AlertRule],
        tick: &NetworkTick,
        now_ms: u64,
    ) -> Vec<AlertRecord> {
        let active_ids: HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        self.states.retain(|id, _| active_ids.contains(id.as_str()));

        let mut fired = Vec::new();
        for rule in rules {
            if !matches!(rule.scope, AlertScope::Total) {
                continue;
            }
            let rate = match rule.direction {
                TrafficDirection::Total => {
                    tick.total.rx_bytes_per_sec + tick.total.tx_bytes_per_sec
                }
                TrafficDirection::Download => tick.total.rx_bytes_per_sec,
                TrafficDirection::Upload => tick.total.tx_bytes_per_sec,
            };
            if let Some(alert) = self.evaluate_rule_sample(rule, rate, now_ms) {
                fired.push(alert);
            }
        }
        fired
    }

    /// Evaluates enabled `AlertScope::App` rules against `tick` at `now_ms`.
    pub fn evaluate_apps(
        &mut self,
        rules: &[AlertRule],
        tick: &AppsTick,
        now_ms: u64,
    ) -> Vec<AlertRecord> {
        let active_ids: HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        self.states.retain(|id, _| active_ids.contains(id.as_str()));

        let mut fired = Vec::new();
        for rule in rules {
            let AlertScope::App(ref target_app) = rule.scope else {
                continue;
            };
            let rate = tick
                .apps
                .iter()
                .find(|app| &app.app_id == target_app)
                .map_or(0.0, |app| match rule.direction {
                    TrafficDirection::Total => app.rx_bytes_per_sec + app.tx_bytes_per_sec,
                    TrafficDirection::Download => app.rx_bytes_per_sec,
                    TrafficDirection::Upload => app.tx_bytes_per_sec,
                });
            if let Some(alert) = self.evaluate_rule_sample(rule, rate, now_ms) {
                fired.push(alert);
            }
        }
        fired
    }

    fn evaluate_rule_sample(
        &mut self,
        rule: &AlertRule,
        rate_bytes_per_sec: f64,
        now_ms: u64,
    ) -> Option<AlertRecord> {
        if !rule.enabled {
            self.states.remove(&rule.id);
            return None;
        }

        let sig = RuleSignature {
            scope: rule.scope.clone(),
            direction: rule.direction,
            threshold_bytes_per_sec: rule.threshold_bytes_per_sec,
            duration_secs: rule.duration_secs,
            cooldown_secs: rule.cooldown_secs,
        };

        let entry = self
            .states
            .entry(rule.id.clone())
            .or_insert_with(|| RuleRuntimeState {
                signature: sig.clone(),
                above_since_ms: None,
                last_fired_ms: None,
            });

        if entry.signature != sig {
            entry.signature = sig;
            entry.above_since_ms = None;
        }

        let threshold = rule.threshold_bytes_per_sec.max(1) as f64;
        if rate_bytes_per_sec >= threshold {
            let since = *entry.above_since_ms.get_or_insert(now_ms);
            let required_ms = u64::from(rule.duration_secs.max(1)).saturating_mul(1_000);
            let cooldown_ms = u64::from(rule.cooldown_secs).saturating_mul(1_000);
            let cooldown_ok = entry
                .last_fired_ms
                .is_none_or(|prev| now_ms.saturating_sub(prev) >= cooldown_ms);

            if now_ms.saturating_sub(since) >= required_ms && cooldown_ok {
                entry.last_fired_ms = Some(now_ms);
                return Some(AlertRecord {
                    id: format!("rate-{}-{now_ms}", rule.id),
                    kind: AlertKind::Rate,
                    title: format!("Rate alert: {}", rule.name),
                    message: format!(
                        "{} sustained {}/s (threshold {}/s for {}s).",
                        rule.name,
                        format_bytes_human(rate_bytes_per_sec.round() as u64),
                        format_bytes_human(rule.threshold_bytes_per_sec),
                        rule.duration_secs.max(1),
                    ),
                    fired_at_ms: i64::try_from(now_ms).unwrap_or(i64::MAX),
                });
            }
        } else {
            entry.above_since_ms = None;
        }

        None
    }
}

fn format_bytes_human(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.2} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn current_utc_millis() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    i64::try_from(millis).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::models::{AggregateSample, AppSample, CollectionStats, DataCap};

    #[test]
    fn period_bounds_daily_weekly_monthly_and_billing_cycle_clamping() {
        // 2024-02-15 12:00:00 UTC (leap year Feb has 29 days)
        let feb_leap_ms = Utc
            .with_ymd_and_hms(2024, 2, 15, 12, 0, 0)
            .unwrap()
            .timestamp_millis();

        let (d_start, d_end) =
            compute_period_bounds(CapPeriod::Daily, WeekStart::Monday, 1, "UTC", feb_leap_ms);
        assert_eq!(
            d_start,
            Utc.with_ymd_and_hms(2024, 2, 15, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            d_end,
            Utc.with_ymd_and_hms(2024, 2, 16, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        // 2024-02-15 is Thursday: Monday start -> Feb 12; Sunday start -> Feb 11
        let (wm_start, wm_end) =
            compute_period_bounds(CapPeriod::Weekly, WeekStart::Monday, 1, "UTC", feb_leap_ms);
        assert_eq!(
            wm_start,
            Utc.with_ymd_and_hms(2024, 2, 12, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            wm_end,
            Utc.with_ymd_and_hms(2024, 2, 19, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        let (ws_start, ws_end) =
            compute_period_bounds(CapPeriod::Weekly, WeekStart::Sunday, 1, "UTC", feb_leap_ms);
        assert_eq!(
            ws_start,
            Utc.with_ymd_and_hms(2024, 2, 11, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            ws_end,
            Utc.with_ymd_and_hms(2024, 2, 18, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        let (m_start, m_end) =
            compute_period_bounds(CapPeriod::Monthly, WeekStart::Monday, 1, "UTC", feb_leap_ms);
        assert_eq!(
            m_start,
            Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            m_end,
            Utc.with_ymd_and_hms(2024, 3, 1, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        // Billing cycle day 31 in leap Feb -> Jan 31 to Feb 29
        let (bc_start, bc_end) = compute_period_bounds(
            CapPeriod::BillingCycle,
            WeekStart::Monday,
            31,
            "UTC",
            feb_leap_ms,
        );
        assert_eq!(
            bc_start,
            Utc.with_ymd_and_hms(2024, 1, 31, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            bc_end,
            Utc.with_ymd_and_hms(2024, 2, 29, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        // Billing cycle day 31 in non-leap Feb 2025 -> Jan 31 to Feb 28
        let feb_non_leap_ms = Utc
            .with_ymd_and_hms(2025, 2, 10, 8, 0, 0)
            .unwrap()
            .timestamp_millis();
        let (bc2_start, bc2_end) = compute_period_bounds(
            CapPeriod::BillingCycle,
            WeekStart::Monday,
            31,
            "UTC",
            feb_non_leap_ms,
        );
        assert_eq!(
            bc2_start,
            Utc.with_ymd_and_hms(2025, 1, 31, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            bc2_end,
            Utc.with_ymd_and_hms(2025, 2, 28, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        // Billing cycle day 31 on May 15 -> Apr 30 (30-day month) to May 31
        let may_ms = Utc
            .with_ymd_and_hms(2025, 5, 15, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let (bc3_start, bc3_end) = compute_period_bounds(
            CapPeriod::BillingCycle,
            WeekStart::Monday,
            31,
            "UTC",
            may_ms,
        );
        assert_eq!(
            bc3_start,
            Utc.with_ymd_and_hms(2025, 4, 30, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(
            bc3_end,
            Utc.with_ymd_and_hms(2025, 5, 31, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
    }

    #[test]
    fn period_bounds_handle_dst_and_half_hour_offsets() {
        // America/New_York spring forward: 2025-03-09 (23-hour local day)
        let ny_spring_ms = Utc
            .with_ymd_and_hms(2025, 3, 9, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let (s1, e1) = compute_period_bounds(
            CapPeriod::Daily,
            WeekStart::Monday,
            1,
            "America/New_York",
            ny_spring_ms,
        );
        assert_eq!(e1 - s1, 23 * 3_600 * 1_000);

        // America/New_York fall back: 2025-11-02 (25-hour local day)
        let ny_fall_ms = Utc
            .with_ymd_and_hms(2025, 11, 2, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let (s2, e2) = compute_period_bounds(
            CapPeriod::Daily,
            WeekStart::Monday,
            1,
            "America/New_York",
            ny_fall_ms,
        );
        assert_eq!(e2 - s2, 25 * 3_600 * 1_000);

        // Half-hour offset timezone: Asia/Kolkata (+05:30)
        // 2025-06-01 00:00:00 +05:30 == 2025-05-31 18:30:00 UTC
        let kolkata_ms = Utc
            .with_ymd_and_hms(2025, 6, 1, 10, 0, 0)
            .unwrap()
            .timestamp_millis();
        let (ks, ke) = compute_period_bounds(
            CapPeriod::Daily,
            WeekStart::Monday,
            1,
            "Asia/Kolkata",
            kolkata_ms,
        );
        assert_eq!(
            ks,
            Utc.with_ymd_and_hms(2025, 5, 31, 18, 30, 0)
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(ke - ks, 24 * 3_600 * 1_000);
    }

    #[test]
    fn cap_evaluator_fires_once_per_period_includes_pending_and_resets_next_period() {
        let storage = UsageStorage::open_in_memory().expect("open memory db");
        let day1_noon_ms = Utc
            .with_ymd_and_hms(2025, 6, 1, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let day1_hour_secs = Utc
            .with_ymd_and_hms(2025, 6, 1, 10, 0, 0)
            .unwrap()
            .timestamp();

        let mut iface_map = HashMap::new();
        iface_map.insert((day1_hour_secs, "eth0".to_string()), (6_000_000, 0));
        storage
            .flush_all(&iface_map, &HashMap::new(), &HashMap::new())
            .expect("flush db");

        // Unflushed 2.5 MB puts total at 8.5 MB (85% of 10 MB)
        let mut pending = PendingUsageSnapshot::default();
        pending
            .ifaces
            .insert((day1_hour_secs, "eth0".to_string()), (2_500_000, 0));

        let settings = Settings {
            timezone: "UTC".to_string(),
            data_caps: vec![DataCap {
                id: "cap-1".to_string(),
                name: "Daily 10MB".to_string(),
                enabled: true,
                scope: CapScope::Total,
                direction: TrafficDirection::Download,
                period: CapPeriod::Daily,
                limit_bytes: 10_000_000,
                thresholds_percent: vec![80, 100],
            }],
            ..Settings::default()
        };

        let (statuses, alerts) =
            evaluate_caps_with_clock(Some(&storage), &pending, &settings, day1_noon_ms)
                .expect("eval 1");
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].used_bytes, 8_500_000);
        assert_eq!(statuses[0].state, CapState::Warning);
        assert!(statuses[0].projected_bytes.is_some()); // 50% elapsed >= 10%
        assert_eq!(alerts.len(), 1);
        assert!(alerts[0].title.contains("80%"));

        // Re-evaluating in the same period (simulating restart) must NOT re-fire 80%
        let (statuses2, alerts2) =
            evaluate_caps_with_clock(Some(&storage), &pending, &settings, day1_noon_ms + 60_000)
                .expect("eval 2");
        assert_eq!(statuses2[0].state, CapState::Warning);
        assert!(alerts2.is_empty());

        // Reaching 10.5 MB fires only 100%, not 80% again
        pending
            .ifaces
            .insert((day1_hour_secs, "eth0".to_string()), (4_500_000, 0));
        let (statuses3, alerts3) =
            evaluate_caps_with_clock(Some(&storage), &pending, &settings, day1_noon_ms + 120_000)
                .expect("eval 3");
        assert_eq!(statuses3[0].state, CapState::Exceeded);
        assert_eq!(alerts3.len(), 1);
        assert!(alerts3[0].title.contains("exceeded"));

        // Next day (new period) resets usage & fires cleanly again
        let day2_hour_secs = Utc
            .with_ymd_and_hms(2025, 6, 2, 1, 0, 0)
            .unwrap()
            .timestamp();
        let day2_ms = Utc
            .with_ymd_and_hms(2025, 6, 2, 1, 30, 0)
            .unwrap()
            .timestamp_millis();
        let mut day2_pending = PendingUsageSnapshot::default();
        day2_pending
            .ifaces
            .insert((day2_hour_secs, "eth0".to_string()), (8_200_000, 0));
        let (statuses4, alerts4) =
            evaluate_caps_with_clock(Some(&storage), &day2_pending, &settings, day2_ms)
                .expect("eval 4");
        assert_eq!(statuses4[0].used_bytes, 8_200_000);
        // 1.5h / 24h = 6.25% elapsed (< 10%) -> no projection yet
        assert_eq!(statuses4[0].projected_bytes, None);
        assert_eq!(alerts4.len(), 1);
    }

    #[test]
    fn rate_alert_tracker_enforces_duration_and_cooldown() {
        let mut tracker = RateAlertTracker::new();
        let rules = vec![
            AlertRule {
                id: "net-high".to_string(),
                name: "High Download".to_string(),
                enabled: true,
                scope: AlertScope::Total,
                direction: TrafficDirection::Download,
                threshold_bytes_per_sec: 1_000,
                duration_secs: 3,
                cooldown_secs: 10,
            },
            AlertRule {
                id: "app-high".to_string(),
                name: "Curl Burst".to_string(),
                enabled: true,
                scope: AlertScope::App("/usr/bin/curl".to_string()),
                direction: TrafficDirection::Total,
                threshold_bytes_per_sec: 500,
                duration_secs: 2,
                cooldown_secs: 5,
            },
        ];

        let net_tick = |ts: u64, rx: f64| NetworkTick {
            timestamp_ms: ts,
            interfaces: Vec::new(),
            total: AggregateSample {
                rx_bytes_per_sec: rx,
                tx_bytes_per_sec: 0.0,
                rx_total: 0,
                tx_total: 0,
            },
        };

        // t=1000..3000 (elapsed 2s < 3s) -> does not fire yet
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(1_000, 1_500.0), 1_000)
                .is_empty()
        );
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(3_000, 1_500.0), 3_000)
                .is_empty()
        );

        // t=4000 (elapsed 3s >= 3s) -> fires once
        let fired = tracker.evaluate_network(&rules, &net_tick(4_000, 1_500.0), 4_000);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].kind, AlertKind::Rate);

        // t=8000 (within 10s cooldown) -> suppressed
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(8_000, 1_500.0), 8_000)
                .is_empty()
        );

        // Dip below threshold resets duration timer
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(14_000, 200.0), 14_000)
                .is_empty()
        );
        // Cooldown elapsed (>=10s since t=4000), but duration restarted at t=15000
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(15_000, 1_500.0), 15_000)
                .is_empty()
        );
        assert!(
            tracker
                .evaluate_network(&rules, &net_tick(17_000, 1_500.0), 17_000)
                .is_empty()
        );
        let fired2 = tracker.evaluate_network(&rules, &net_tick(18_000, 1_500.0), 18_000);
        assert_eq!(fired2.len(), 1);

        // App rule test
        let app_tick = |ts: u64, rate: f64| AppsTick {
            timestamp_ms: ts,
            interface: None,
            apps: vec![AppSample {
                app_id: "/usr/bin/curl".to_string(),
                name: "Curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                attributed: true,
                rx_bytes_per_sec: rate,
                tx_bytes_per_sec: 0.0,
                session_rx: 0,
                session_tx: 0,
                connection_count: 1,
                pids: vec![10],
            }],
            other: Default::default(),
            stats: CollectionStats {
                sockets_seen: 1,
                sockets_attributed: 1,
                collection_ms: 1,
            },
        };
        assert!(
            tracker
                .evaluate_apps(&rules, &app_tick(1_000, 600.0), 1_000)
                .is_empty()
        );
        let app_fired = tracker.evaluate_apps(&rules, &app_tick(3_000, 600.0), 3_000);
        assert_eq!(app_fired.len(), 1);
    }
}
