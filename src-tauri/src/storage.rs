use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, params};

use crate::interfaces::InterfaceDelta;
use crate::models::{
    AppHourlyUsageRow, AppUsage, DayUsage, ExportFormat, ExportScope, HourlyUsageRow,
    InterfaceUsage, MonthUsage, TotalUsage,
};
use crate::per_app::AppDelta;

/// Interval between periodic SQLite flushes.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
const CURRENT_SCHEMA_VERSION: u32 = 2;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_DAY: i64 = 86_400;

/// Buffered per-app metadata awaiting persistence in the next SQLite transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAppMeta {
    /// Human-readable display name.
    pub display_name: String,
    /// Canonical executable path when known.
    pub exe_path: Option<String>,
    /// Earliest UTC timestamp in seconds observed in this batch.
    pub first_seen: i64,
    /// Latest UTC timestamp in seconds observed in this batch.
    pub last_seen: i64,
}

/// SQLite-backed usage storage with WAL mode and versioned migrations.
///
/// The internal `std::sync::Mutex` is only ever locked inside synchronous methods
/// executed on the dedicated writer thread or via `spawn_blocking`, never across `.await`.
#[derive(Debug)]
pub struct UsageStorage {
    conn: Mutex<Connection>,
}

impl UsageStorage {
    /// Opens (or creates) a persistent SQLite database at `path`, creating parent directories as needed.
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create storage directory {}", parent.display())
            })?;
        }

        let conn = Connection::open(path)
            .with_context(|| format!("failed to open SQLite database at {}", path.display()))?;
        Self::init(conn)
    }

    /// Opens an in-memory SQLite database initialized with the Fluxus schema (for tests).
    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory().context("failed to open in-memory SQLite DB")?;
        Self::init(conn)
    }

    fn init(mut conn: Connection) -> anyhow::Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("failed to enable WAL mode")?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .context("failed to set synchronous pragma")?;
        conn.pragma_update(None, "busy_timeout", 5_000)
            .context("failed to set busy_timeout pragma")?;

        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Flushes accumulated hourly `(bucket_start, interface) -> (rx_bytes, tx_bytes)` deltas in one transaction.
    pub fn flush_buckets(
        &self,
        buckets: &HashMap<(i64, String), (u64, u64)>,
    ) -> anyhow::Result<()> {
        self.flush_all(buckets, &HashMap::new(), &HashMap::new())
    }

    /// Flushes accumulated interface and per-app hourly deltas plus app metadata in one transaction.
    pub fn flush_all(
        &self,
        iface_buckets: &HashMap<(i64, String), (u64, u64)>,
        app_buckets: &HashMap<(i64, String), (u64, u64)>,
        app_meta: &HashMap<String, PendingAppMeta>,
    ) -> anyhow::Result<()> {
        if iface_buckets.is_empty() && app_buckets.is_empty() && app_meta.is_empty() {
            return Ok(());
        }

        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let tx = conn.transaction().context("begin flush transaction")?;

        if !iface_buckets.is_empty() {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO usage_hourly (bucket_start, interface, rx_bytes, tx_bytes)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(bucket_start, interface) DO UPDATE SET
                       rx_bytes = rx_bytes + excluded.rx_bytes,
                       tx_bytes = tx_bytes + excluded.tx_bytes",
                )
                .context("prepare usage_hourly upsert")?;

            for ((bucket_start, interface), &(rx, tx_bytes)) in iface_buckets {
                let rx_i64 = u64_to_i64_saturated(rx);
                let tx_i64 = u64_to_i64_saturated(tx_bytes);
                stmt.execute(params![bucket_start, interface, rx_i64, tx_i64])
                    .with_context(|| {
                        format!(
                            "upsert usage_hourly for bucket={bucket_start} interface={interface}"
                        )
                    })?;
            }
        }

        if !app_meta.is_empty() {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO apps (app_id, display_name, exe_path, first_seen, last_seen)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(app_id) DO UPDATE SET
                       display_name = excluded.display_name,
                       exe_path     = COALESCE(excluded.exe_path, apps.exe_path),
                       first_seen   = MIN(apps.first_seen, excluded.first_seen),
                       last_seen    = MAX(apps.last_seen, excluded.last_seen)",
                )
                .context("prepare apps upsert")?;

            for (app_id, meta) in app_meta {
                stmt.execute(params![
                    app_id,
                    meta.display_name,
                    meta.exe_path,
                    meta.first_seen,
                    meta.last_seen
                ])
                .with_context(|| format!("upsert apps metadata for app_id={app_id}"))?;
            }
        }

        if !app_buckets.is_empty() {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO app_usage_hourly (bucket_start, app_id, rx_bytes, tx_bytes)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(bucket_start, app_id) DO UPDATE SET
                       rx_bytes = rx_bytes + excluded.rx_bytes,
                       tx_bytes = tx_bytes + excluded.tx_bytes",
                )
                .context("prepare app_usage_hourly upsert")?;

            for ((bucket_start, app_id), &(rx, tx_bytes)) in app_buckets {
                if rx == 0 && tx_bytes == 0 {
                    continue;
                }
                let rx_i64 = u64_to_i64_saturated(rx);
                let tx_i64 = u64_to_i64_saturated(tx_bytes);
                stmt.execute(params![bucket_start, app_id, rx_i64, tx_i64])
                    .with_context(|| {
                        format!("upsert app_usage_hourly for bucket={bucket_start} app={app_id}")
                    })?;
            }
        }

        tx.commit().context("commit flush transaction")?;
        Ok(())
    }

    /// Returns all-time persisted receive and transmit byte totals.
    pub fn total_usage(&self) -> anyhow::Result<TotalUsage> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let (rx, tx): (i64, i64) = conn
            .query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM usage_hourly",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query total_usage")?;

        Ok(TotalUsage {
            rx_bytes: i64_to_u64(rx),
            tx_bytes: i64_to_u64(tx),
        })
    }

    /// Returns persisted usage grouped by local calendar day (`YYYY-MM-DD`) within `[from_ms, to_ms]`.
    ///
    /// `tz_offset_minutes` is signed minutes east of UTC (e.g., `+330` for `+05:30`, `-480` for `-08:00`;
    /// negate `Date.prototype.getTimezoneOffset()` in JS).
    ///
    /// Note: Using a fixed `tz_offset_minutes` does not account for historical DST transitions across
    /// multi-day/month ranges; `bucket_start` remains pure UTC so future IANA-aware grouping is possible.
    pub fn usage_by_day(
        &self,
        from_ms: i64,
        to_ms: i64,
        tz_offset_minutes: i32,
    ) -> anyhow::Result<Vec<DayUsage>> {
        let offset_secs = i64::from(tz_offset_minutes) * 60;
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT strftime('%Y-%m-%d', bucket_start + ?1, 'unixepoch') AS local_day,
                        COALESCE(SUM(rx_bytes), 0),
                        COALESCE(SUM(tx_bytes), 0)
                 FROM usage_hourly
                 WHERE bucket_start >= ?2 AND bucket_start <= ?3
                 GROUP BY local_day
                 ORDER BY local_day ASC",
            )
            .context("prepare usage_by_day")?;

        let rows = stmt
            .query_map(params![offset_secs, from_secs, to_secs], |row| {
                let date: String = row.get(0)?;
                let rx: i64 = row.get(1)?;
                let tx: i64 = row.get(2)?;
                Ok(DayUsage {
                    date,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute usage_by_day")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect usage_by_day rows")
    }

    /// Returns persisted usage grouped by local calendar month (`YYYY-MM`) within `[from_ms, to_ms]`.
    ///
    /// Uses the same fixed `tz_offset_minutes` convention and DST caveat as [`Self::usage_by_day`].
    pub fn usage_by_month(
        &self,
        from_ms: i64,
        to_ms: i64,
        tz_offset_minutes: i32,
    ) -> anyhow::Result<Vec<MonthUsage>> {
        let offset_secs = i64::from(tz_offset_minutes) * 60;
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT strftime('%Y-%m', bucket_start + ?1, 'unixepoch') AS local_month,
                        COALESCE(SUM(rx_bytes), 0),
                        COALESCE(SUM(tx_bytes), 0)
                 FROM usage_hourly
                 WHERE bucket_start >= ?2 AND bucket_start <= ?3
                 GROUP BY local_month
                 ORDER BY local_month ASC",
            )
            .context("prepare usage_by_month")?;

        let rows = stmt
            .query_map(params![offset_secs, from_secs, to_secs], |row| {
                let month: String = row.get(0)?;
                let rx: i64 = row.get(1)?;
                let tx: i64 = row.get(2)?;
                Ok(MonthUsage {
                    month,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute usage_by_month")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect usage_by_month rows")
    }

    /// Returns persisted usage grouped by interface within `[from_ms, to_ms]`.
    pub fn usage_by_interface(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> anyhow::Result<Vec<InterfaceUsage>> {
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT interface,
                        COALESCE(SUM(rx_bytes), 0) AS total_rx,
                        COALESCE(SUM(tx_bytes), 0) AS total_tx
                 FROM usage_hourly
                 WHERE bucket_start >= ?1 AND bucket_start <= ?2
                 GROUP BY interface
                 ORDER BY (total_rx + total_tx) DESC, interface ASC",
            )
            .context("prepare usage_by_interface")?;

        let rows = stmt
            .query_map(params![from_secs, to_secs], |row| {
                let interface: String = row.get(0)?;
                let rx: i64 = row.get(1)?;
                let tx: i64 = row.get(2)?;
                Ok(InterfaceUsage {
                    interface,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute usage_by_interface")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect usage_by_interface rows")
    }

    /// Returns top applications by combined persisted bytes within `[from_ms, to_ms]`.
    pub fn top_apps(&self, from_ms: i64, to_ms: i64, limit: u32) -> anyhow::Result<Vec<AppUsage>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT u.app_id,
                        COALESCE(a.display_name, u.app_id) AS name,
                        a.exe_path,
                        COALESCE(SUM(u.rx_bytes), 0) AS total_rx,
                        COALESCE(SUM(u.tx_bytes), 0) AS total_tx,
                        a.first_seen,
                        a.last_seen
                 FROM app_usage_hourly u
                 LEFT JOIN apps a ON a.app_id = u.app_id
                 WHERE u.bucket_start >= ?1 AND u.bucket_start <= ?2
                 GROUP BY u.app_id
                 ORDER BY (total_rx + total_tx) DESC, u.app_id ASC
                 LIMIT ?3",
            )
            .context("prepare top_apps")?;

        let rows = stmt
            .query_map(params![from_secs, to_secs, i64::from(limit)], |row| {
                let app_id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let exe_path: Option<String> = row.get(2)?;
                let rx: i64 = row.get(3)?;
                let tx: i64 = row.get(4)?;
                let first_seen: Option<i64> = row.get(5)?;
                let last_seen: Option<i64> = row.get(6)?;
                Ok(AppUsage {
                    app_id,
                    name,
                    exe_path,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                    first_seen,
                    last_seen,
                })
            })
            .context("execute top_apps")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect top_apps rows")
    }

    /// Returns total persisted per-app receive and transmit bytes across all apps within `[from_ms, to_ms]`.
    pub fn apps_range_total(&self, from_ms: i64, to_ms: i64) -> anyhow::Result<TotalUsage> {
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let (rx, tx): (i64, i64) = conn
            .query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_hourly
                 WHERE bucket_start >= ?1 AND bucket_start <= ?2",
                params![from_secs, to_secs],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query apps_range_total")?;

        Ok(TotalUsage {
            rx_bytes: i64_to_u64(rx),
            tx_bytes: i64_to_u64(tx),
        })
    }

    /// Returns persisted usage for `app_id` grouped by local calendar day (`YYYY-MM-DD`) within `[from_ms, to_ms]`.
    ///
    /// Uses the same fixed `tz_offset_minutes` convention and DST caveat as [`Self::usage_by_day`].
    pub fn app_usage_by_day(
        &self,
        app_id: &str,
        from_ms: i64,
        to_ms: i64,
        tz_offset_minutes: i32,
    ) -> anyhow::Result<Vec<DayUsage>> {
        let offset_secs = i64::from(tz_offset_minutes) * 60;
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT strftime('%Y-%m-%d', bucket_start + ?1, 'unixepoch') AS local_day,
                        COALESCE(SUM(rx_bytes), 0),
                        COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_hourly
                 WHERE app_id = ?2 AND bucket_start >= ?3 AND bucket_start <= ?4
                 GROUP BY local_day
                 ORDER BY local_day ASC",
            )
            .context("prepare app_usage_by_day")?;

        let rows = stmt
            .query_map(params![offset_secs, app_id, from_secs, to_secs], |row| {
                let date: String = row.get(0)?;
                let rx: i64 = row.get(1)?;
                let tx: i64 = row.get(2)?;
                Ok(DayUsage {
                    date,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute app_usage_by_day")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect app_usage_by_day rows")
    }

    /// Returns all-time persisted receive and transmit byte totals for `app_id`.
    pub fn app_total_usage(&self, app_id: &str) -> anyhow::Result<TotalUsage> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let (rx, tx): (i64, i64) = conn
            .query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_hourly
                 WHERE app_id = ?1",
                params![app_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query app_total_usage")?;

        Ok(TotalUsage {
            rx_bytes: i64_to_u64(rx),
            tx_bytes: i64_to_u64(tx),
        })
    }

    /// Exports all stored interface hourly rows as CSV or pretty-printed JSON.
    pub fn export_usage(&self, format: ExportFormat) -> anyhow::Result<String> {
        self.export_usage_with_scope(format, ExportScope::Interfaces)
    }

    /// Exports stored hourly rows for the requested `scope` as CSV or pretty-printed JSON.
    pub fn export_usage_with_scope(
        &self,
        format: ExportFormat,
        scope: ExportScope,
    ) -> anyhow::Result<String> {
        match scope {
            ExportScope::Interfaces => {
                let rows = self.all_hourly_rows()?;
                match format {
                    ExportFormat::Csv => {
                        let mut out = String::from("bucket_start,interface,rx_bytes,tx_bytes\n");
                        for row in rows {
                            let iface = csv_escape(&row.interface);
                            out.push_str(&format!(
                                "{},{},{},{}\n",
                                row.bucket_start, iface, row.rx_bytes, row.tx_bytes
                            ));
                        }
                        Ok(out)
                    }
                    ExportFormat::Json => {
                        serde_json::to_string_pretty(&rows).context("serialize hourly usage export")
                    }
                }
            }
            ExportScope::Apps => {
                let rows = self.all_app_hourly_rows()?;
                match format {
                    ExportFormat::Csv => {
                        let mut out = String::from(
                            "bucket_start,app_id,display_name,exe_path,rx_bytes,tx_bytes\n",
                        );
                        for row in rows {
                            let app_id = csv_escape(&row.app_id);
                            let name = csv_escape(&row.name);
                            let exe_path = csv_escape(row.exe_path.as_deref().unwrap_or(""));
                            out.push_str(&format!(
                                "{},{},{},{},{},{}\n",
                                row.bucket_start,
                                app_id,
                                name,
                                exe_path,
                                row.rx_bytes,
                                row.tx_bytes
                            ));
                        }
                        Ok(out)
                    }
                    ExportFormat::Json => serde_json::to_string_pretty(&rows)
                        .context("serialize app hourly usage export"),
                }
            }
        }
    }

    /// Deletes hourly buckets older than `retention_days` relative to `now_secs`
    /// and cleans up `apps` rows that have no remaining usage rows.
    ///
    /// Passing `0` keeps all rows and deletes nothing.
    pub fn prune_older_than_days(
        &self,
        retention_days: u32,
        now_secs: i64,
    ) -> anyhow::Result<usize> {
        if retention_days == 0 {
            return Ok(0);
        }

        let cutoff = now_secs.saturating_sub(i64::from(retention_days) * SECONDS_PER_DAY);
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let tx = conn.transaction().context("begin prune transaction")?;
        let iface_deleted = tx
            .execute(
                "DELETE FROM usage_hourly WHERE bucket_start < ?1",
                params![cutoff],
            )
            .context("prune old usage_hourly rows")?;
        let app_deleted = tx
            .execute(
                "DELETE FROM app_usage_hourly WHERE bucket_start < ?1",
                params![cutoff],
            )
            .context("prune old app_usage_hourly rows")?;
        tx.execute(
            "DELETE FROM apps
             WHERE NOT EXISTS (
                 SELECT 1 FROM app_usage_hourly u WHERE u.app_id = apps.app_id
             )",
            [],
        )
        .context("prune orphaned apps rows")?;
        tx.commit().context("commit prune transaction")?;
        Ok(iface_deleted + app_deleted)
    }

    /// Removes all persisted interface and per-app usage rows while leaving schema metadata intact.
    pub fn clear_usage(&self) -> anyhow::Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let tx = conn
            .transaction()
            .context("begin clear_usage transaction")?;
        tx.execute("DELETE FROM usage_hourly", [])
            .context("clear usage_hourly table")?;
        tx.execute("DELETE FROM app_usage_hourly", [])
            .context("clear app_usage_hourly table")?;
        tx.execute("DELETE FROM apps", [])
            .context("clear apps table")?;
        tx.commit().context("commit clear_usage transaction")?;
        Ok(())
    }

    fn all_app_hourly_rows(&self) -> anyhow::Result<Vec<AppHourlyUsageRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT u.bucket_start,
                        u.app_id,
                        COALESCE(a.display_name, u.app_id) AS name,
                        a.exe_path,
                        u.rx_bytes,
                        u.tx_bytes
                 FROM app_usage_hourly u
                 LEFT JOIN apps a ON a.app_id = u.app_id
                 ORDER BY u.bucket_start ASC, u.app_id ASC",
            )
            .context("prepare all_app_hourly_rows")?;

        let rows = stmt
            .query_map([], |row| {
                let bucket_start: i64 = row.get(0)?;
                let app_id: String = row.get(1)?;
                let name: String = row.get(2)?;
                let exe_path: Option<String> = row.get(3)?;
                let rx: i64 = row.get(4)?;
                let tx: i64 = row.get(5)?;
                Ok(AppHourlyUsageRow {
                    bucket_start,
                    app_id,
                    name,
                    exe_path,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute all_app_hourly_rows")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect all_app_hourly_rows")
    }

    fn all_hourly_rows(&self) -> anyhow::Result<Vec<HourlyUsageRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT bucket_start, interface, rx_bytes, tx_bytes
                 FROM usage_hourly
                 ORDER BY bucket_start ASC, interface ASC",
            )
            .context("prepare all_hourly_rows")?;

        let rows = stmt
            .query_map([], |row| {
                let bucket_start: i64 = row.get(0)?;
                let interface: String = row.get(1)?;
                let rx: i64 = row.get(2)?;
                let tx: i64 = row.get(3)?;
                Ok(HourlyUsageRow {
                    bucket_start,
                    interface,
                    rx_bytes: i64_to_u64(rx),
                    tx_bytes: i64_to_u64(tx),
                })
            })
            .context("execute all_hourly_rows")?;

        rows.collect::<Result<Vec<_>, _>>()
            .context("collect all_hourly_rows")
    }
}

/// Callback invoked when the background writer hits a non-fatal persistence error.
pub type StorageWarningCallback = Arc<dyn Fn(&str) + Send + Sync>;

enum WriterMsg {
    Record {
        timestamp_secs: i64,
        deltas: Vec<InterfaceDelta>,
    },
    RecordApps {
        timestamp_secs: i64,
        deltas: Vec<AppDelta>,
    },
    Flush(mpsc::SyncSender<Result<(), String>>),
    ClearPending(mpsc::SyncSender<Result<(), String>>),
    Shutdown,
}

/// Non-blocking handle to the dedicated SQLite delta accumulator and flush thread.
pub struct StorageWriter {
    tx: Mutex<Option<mpsc::Sender<WriterMsg>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    retention_days: Arc<AtomicU32>,
}

impl std::fmt::Debug for StorageWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageWriter")
            .field(
                "retention_days",
                &self.retention_days.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl StorageWriter {
    /// Spawns a dedicated background writer thread backed by `storage`.
    pub fn spawn(storage: Arc<UsageStorage>) -> anyhow::Result<Self> {
        Self::spawn_with_warning(storage, None)
    }

    /// Spawns a dedicated background writer thread that reports flush errors via `on_warning`.
    pub fn spawn_with_warning(
        storage: Arc<UsageStorage>,
        on_warning: Option<StorageWarningCallback>,
    ) -> anyhow::Result<Self> {
        Self::spawn_with_options(storage, FLUSH_INTERVAL, on_warning)
    }

    #[cfg(test)]
    fn spawn_with_interval(
        storage: Arc<UsageStorage>,
        flush_interval: Duration,
    ) -> anyhow::Result<Self> {
        Self::spawn_with_options(storage, flush_interval, None)
    }

    fn spawn_with_options(
        storage: Arc<UsageStorage>,
        flush_interval: Duration,
        on_warning: Option<StorageWarningCallback>,
    ) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel::<WriterMsg>();
        let retention_days = Arc::new(AtomicU32::new(0));
        let thread_retention = Arc::clone(&retention_days);

        let thread = thread::Builder::new()
            .name("fluxus-storage-writer".to_string())
            .spawn(move || writer_loop(storage, rx, flush_interval, thread_retention, on_warning))
            .context("spawn storage writer thread")?;

        Ok(Self {
            tx: Mutex::new(Some(tx)),
            thread: Mutex::new(Some(thread)),
            retention_days,
        })
    }

    /// Enqueues per-tick interface deltas without blocking on disk IO.
    pub fn record(&self, timestamp_secs: i64, deltas: Vec<InterfaceDelta>) {
        if deltas.is_empty() {
            return;
        }
        let sender = self
            .tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned());
        if let Some(tx) = sender
            && tx
                .send(WriterMsg::Record {
                    timestamp_secs,
                    deltas,
                })
                .is_err()
        {
            tracing::warn!("storage writer channel closed; dropping tick deltas");
        }
    }

    /// Enqueues per-tick per-app deltas without blocking on disk IO.
    pub fn record_apps(&self, timestamp_secs: i64, deltas: Vec<AppDelta>) {
        if !deltas.iter().any(|d| d.rx_delta > 0 || d.tx_delta > 0) {
            return;
        }
        let sender = self
            .tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned());
        if let Some(tx) = sender
            && tx
                .send(WriterMsg::RecordApps {
                    timestamp_secs,
                    deltas,
                })
                .is_err()
        {
            tracing::warn!("storage writer channel closed; dropping app tick deltas");
        }
    }

    /// Forces an immediate flush of all pending in-memory deltas to SQLite.
    pub fn flush(&self) -> anyhow::Result<()> {
        let sender = self
            .tx
            .lock()
            .map_err(|_| anyhow::anyhow!("storage writer mutex poisoned"))?
            .as_ref()
            .cloned();
        let Some(tx) = sender else {
            return Ok(());
        };
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        tx.send(WriterMsg::Flush(ack_tx))
            .map_err(|_| anyhow::anyhow!("storage writer thread stopped"))?;
        ack_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("storage writer dropped flush ack"))?
            .map_err(|err| anyhow::anyhow!(err))
    }

    /// Discards any unflushed in-memory deltas queued before resetting stored usage data.
    pub fn clear_pending(&self) -> anyhow::Result<()> {
        let sender = self
            .tx
            .lock()
            .map_err(|_| anyhow::anyhow!("storage writer mutex poisoned"))?
            .as_ref()
            .cloned();
        let Some(tx) = sender else {
            return Ok(());
        };
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        tx.send(WriterMsg::ClearPending(ack_tx))
            .map_err(|_| anyhow::anyhow!("storage writer thread stopped"))?;
        ack_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("storage writer dropped clear ack"))?
            .map_err(|err| anyhow::anyhow!(err))
    }

    /// Sets the retention window in days (`None` or `Some(0)` keeps all history).
    pub fn set_retention_days(&self, days: Option<u32>) {
        self.retention_days
            .store(days.unwrap_or(0), Ordering::Relaxed);
    }

    /// Flushes all pending deltas and stops the writer thread cleanly.
    pub fn shutdown(&self) {
        let tx = self.tx.lock().ok().and_then(|mut guard| guard.take());
        if let Some(tx) = tx {
            let _ = tx.send(WriterMsg::Shutdown);
        }
        let thread = self.thread.lock().ok().and_then(|mut guard| guard.take());
        if let Some(thread) = thread
            && thread.join().is_err()
        {
            tracing::warn!("storage writer thread panicked during shutdown");
        }
    }
}

impl Drop for StorageWriter {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Default)]
struct PendingDeltas {
    ifaces: HashMap<(i64, String), (u64, u64)>,
    app_buckets: HashMap<(i64, String), (u64, u64)>,
    app_meta: HashMap<String, PendingAppMeta>,
}

impl PendingDeltas {
    fn is_empty(&self) -> bool {
        self.ifaces.is_empty() && self.app_buckets.is_empty() && self.app_meta.is_empty()
    }

    fn clear(&mut self) {
        self.ifaces.clear();
        self.app_buckets.clear();
        self.app_meta.clear();
    }

    fn accumulate_ifaces(&mut self, timestamp_secs: i64, deltas: Vec<InterfaceDelta>) {
        let bucket_start = align_hour_utc(timestamp_secs);
        for delta in deltas {
            if delta.name == "lo" || (delta.rx_bytes == 0 && delta.tx_bytes == 0) {
                continue;
            }
            let entry = self
                .ifaces
                .entry((bucket_start, delta.name))
                .or_insert((0, 0));
            entry.0 = entry.0.saturating_add(delta.rx_bytes);
            entry.1 = entry.1.saturating_add(delta.tx_bytes);
        }
    }

    fn accumulate_apps(&mut self, timestamp_secs: i64, deltas: Vec<AppDelta>) {
        let bucket_start = align_hour_utc(timestamp_secs);
        for delta in deltas {
            if delta.rx_delta == 0 && delta.tx_delta == 0 {
                continue;
            }
            let entry = self
                .app_buckets
                .entry((bucket_start, delta.app_id.clone()))
                .or_insert((0, 0));
            entry.0 = entry.0.saturating_add(delta.rx_delta);
            entry.1 = entry.1.saturating_add(delta.tx_delta);

            self.app_meta
                .entry(delta.app_id)
                .and_modify(|meta| {
                    meta.display_name = delta.name.clone();
                    if delta.exe_path.is_some() {
                        meta.exe_path = delta.exe_path.clone();
                    }
                    meta.first_seen = meta.first_seen.min(timestamp_secs);
                    meta.last_seen = meta.last_seen.max(timestamp_secs);
                })
                .or_insert(PendingAppMeta {
                    display_name: delta.name,
                    exe_path: delta.exe_path,
                    first_seen: timestamp_secs,
                    last_seen: timestamp_secs,
                });
        }
    }
}

fn writer_loop(
    storage: Arc<UsageStorage>,
    rx: mpsc::Receiver<WriterMsg>,
    flush_interval: Duration,
    retention_days: Arc<AtomicU32>,
    on_warning: Option<StorageWarningCallback>,
) {
    let mut pending = PendingDeltas::default();
    let mut last_flush = Instant::now();
    let mut last_error: Option<String> = None;

    loop {
        let timeout = flush_interval.saturating_sub(last_flush.elapsed());
        match rx.recv_timeout(timeout) {
            Ok(WriterMsg::Record {
                timestamp_secs,
                deltas,
            }) => {
                pending.accumulate_ifaces(timestamp_secs, deltas);
                if last_flush.elapsed() >= flush_interval {
                    let res = flush_and_prune(&storage, &mut pending, &retention_days);
                    notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                    last_flush = Instant::now();
                }
            }
            Ok(WriterMsg::RecordApps {
                timestamp_secs,
                deltas,
            }) => {
                pending.accumulate_apps(timestamp_secs, deltas);
                if last_flush.elapsed() >= flush_interval {
                    let res = flush_and_prune(&storage, &mut pending, &retention_days);
                    notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                    last_flush = Instant::now();
                }
            }
            Ok(WriterMsg::Flush(ack)) => {
                drain_pending_records(&rx, &mut pending);
                let res = flush_and_prune(&storage, &mut pending, &retention_days);
                notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                last_flush = Instant::now();
                let _ = ack.send(res.map_err(|err| err.to_string()));
            }
            Ok(WriterMsg::ClearPending(ack)) => {
                drain_pending_records(&rx, &mut pending);
                pending.clear();
                last_flush = Instant::now();
                let _ = ack.send(Ok(()));
            }
            Ok(WriterMsg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                drain_pending_records(&rx, &mut pending);
                let res = flush_and_prune(&storage, &mut pending, &retention_days);
                notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                let res = flush_and_prune(&storage, &mut pending, &retention_days);
                notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                last_flush = Instant::now();
            }
        }
    }
}

fn notify_flush_result(
    res: &anyhow::Result<()>,
    last_error: &mut Option<String>,
    on_warning: Option<&StorageWarningCallback>,
) {
    match res {
        Ok(()) => {
            *last_error = None;
        }
        Err(err) => {
            let msg = format!("Failed to persist network usage to SQLite: {err}");
            if last_error.as_deref() != Some(&msg) {
                *last_error = Some(msg.clone());
                if let Some(cb) = on_warning {
                    cb(&msg);
                }
            }
        }
    }
}

fn drain_pending_records(rx: &mpsc::Receiver<WriterMsg>, pending: &mut PendingDeltas) {
    while let Ok(msg) = rx.try_recv() {
        match msg {
            WriterMsg::Record {
                timestamp_secs,
                deltas,
            } => pending.accumulate_ifaces(timestamp_secs, deltas),
            WriterMsg::RecordApps {
                timestamp_secs,
                deltas,
            } => pending.accumulate_apps(timestamp_secs, deltas),
            WriterMsg::ClearPending(ack) => {
                pending.clear();
                let _ = ack.send(Ok(()));
            }
            WriterMsg::Flush(_) | WriterMsg::Shutdown => {}
        }
    }
}

fn flush_and_prune(
    storage: &UsageStorage,
    pending: &mut PendingDeltas,
    retention_days: &AtomicU32,
) -> anyhow::Result<()> {
    if !pending.is_empty() {
        if let Err(err) =
            storage.flush_all(&pending.ifaces, &pending.app_buckets, &pending.app_meta)
        {
            tracing::warn!(error = %err, "failed to flush usage deltas to SQLite");
            return Err(err);
        }
        pending.clear();
    }

    let days = retention_days.load(Ordering::Relaxed);
    if days > 0
        && let Err(err) = storage.prune_older_than_days(days, current_utc_secs())
    {
        tracing::warn!(error = %err, "failed to prune expired usage rows");
    }

    Ok(())
}

fn migrate(conn: &mut Connection) -> anyhow::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );",
    )
    .context("create meta table")?;

    let version_str: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .context("read schema_version from meta")?;

    let current_version = version_str
        .map(|s| s.parse::<u32>())
        .transpose()
        .context("parse schema_version")?
        .unwrap_or(0);

    if current_version < 1 {
        let tx = conn.transaction().context("begin v1 schema migration")?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS usage_hourly (
                 bucket_start INTEGER NOT NULL,
                 interface    TEXT    NOT NULL,
                 rx_bytes     INTEGER NOT NULL,
                 tx_bytes     INTEGER NOT NULL,
                 PRIMARY KEY (bucket_start, interface)
             );",
        )
        .context("create usage_hourly table")?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', '1')",
            [],
        )
        .context("write schema_version v1")?;
        tx.commit().context("commit v1 schema migration")?;
    }

    if current_version < 2 {
        let tx = conn.transaction().context("begin v2 schema migration")?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS apps (
                 app_id       TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL,
                 exe_path     TEXT,
                 first_seen   INTEGER NOT NULL,
                 last_seen    INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS app_usage_hourly (
                 bucket_start INTEGER NOT NULL,
                 app_id       TEXT    NOT NULL,
                 rx_bytes     INTEGER NOT NULL,
                 tx_bytes     INTEGER NOT NULL,
                 PRIMARY KEY (bucket_start, app_id)
             );
             CREATE INDEX IF NOT EXISTS idx_app_usage_hourly_app_bucket
                 ON app_usage_hourly(app_id, bucket_start);",
        )
        .context("create v2 per-app tables")?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?1)",
            params![CURRENT_SCHEMA_VERSION.to_string()],
        )
        .context("write schema_version v2")?;
        tx.commit().context("commit v2 schema migration")?;
    }

    Ok(())
}

/// Aligns a UTC Unix timestamp in seconds down to the start of its UTC hour.
pub fn align_hour_utc(timestamp_secs: i64) -> i64 {
    timestamp_secs - timestamp_secs.rem_euclid(SECONDS_PER_HOUR)
}

/// Returns current UTC Unix timestamp in seconds.
pub fn current_utc_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn ms_range_to_secs(from_ms: i64, to_ms: i64) -> (i64, i64) {
    (from_ms.div_euclid(1_000), to_ms.div_euclid(1_000))
}

fn u64_to_i64_saturated(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn i64_to_u64(v: i64) -> u64 {
    u64::try_from(v.max(0)).unwrap_or(0)
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interfaces::{RateCalculator, RawReading};

    fn bucket(
        bucket_start: i64,
        iface: &str,
        rx: u64,
        tx: u64,
    ) -> HashMap<(i64, String), (u64, u64)> {
        let mut map = HashMap::new();
        map.insert((bucket_start, iface.to_string()), (rx, tx));
        map
    }

    #[test]
    fn migration_runs_on_fresh_db_and_is_idempotent() {
        let temp_dir = std::env::temp_dir().join(format!(
            "fluxus_storage_mig_{}_{}",
            std::process::id(),
            current_utc_secs()
        ));
        let db_path = temp_dir.join("nested/fluxus.db");

        {
            let storage = UsageStorage::open(&db_path).expect("open fresh DB");
            storage
                .flush_buckets(&bucket(3_600, "eth0", 1_000, 500))
                .expect("flush initial row");
        }

        // Re-opening runs migration check again without wiping existing data
        let reopened = UsageStorage::open(&db_path).expect("reopen existing DB");
        let total = reopened.total_usage().expect("read total_usage");
        assert_eq!(
            total,
            TotalUsage {
                rx_bytes: 1_000,
                tx_bytes: 500
            }
        );

        let conn = reopened.conn.lock().expect("lock conn");
        let version: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .expect("schema_version present");
        assert_eq!(version, CURRENT_SCHEMA_VERSION.to_string());
        drop(conn);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn upsert_accumulates_across_multiple_flushes_in_same_hour() {
        let storage = UsageStorage::open_in_memory().expect("in-memory DB");

        storage
            .flush_buckets(&bucket(3_600, "eth0", 1_200, 300))
            .expect("first flush");
        storage
            .flush_buckets(&bucket(3_600, "eth0", 800, 700))
            .expect("second flush");

        let rows = storage.all_hourly_rows().expect("read rows");
        assert_eq!(
            rows,
            vec![HourlyUsageRow {
                bucket_start: 3_600,
                interface: "eth0".to_string(),
                rx_bytes: 2_000,
                tx_bytes: 1_000,
            }]
        );
    }

    #[test]
    fn rows_split_correctly_across_hour_boundary() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(60))
                .expect("spawn writer");

        writer.record(
            3_599,
            vec![InterfaceDelta {
                name: "wlan0".to_string(),
                rx_bytes: 400,
                tx_bytes: 100,
            }],
        );
        writer.record(
            3_600,
            vec![InterfaceDelta {
                name: "wlan0".to_string(),
                rx_bytes: 600,
                tx_bytes: 200,
            }],
        );
        writer.flush().expect("flush");

        let rows = storage.all_hourly_rows().expect("read rows");
        assert_eq!(
            rows,
            vec![
                HourlyUsageRow {
                    bucket_start: 0,
                    interface: "wlan0".to_string(),
                    rx_bytes: 400,
                    tx_bytes: 100,
                },
                HourlyUsageRow {
                    bucket_start: 3_600,
                    interface: "wlan0".to_string(),
                    rx_bytes: 600,
                    tx_bytes: 200,
                },
            ]
        );
    }

    #[test]
    fn day_and_month_grouping_respect_tz_offsets() {
        let storage = UsageStorage::open_in_memory().expect("in-memory DB");

        // 2026-01-31 18:00:00 UTC = 1769882400
        //   in +05:30: 2026-01-31 23:30:00 (2026-01-31 / 2026-01)
        //   in -08:00: 2026-01-31 10:00:00 (2026-01-31 / 2026-01)
        // 2026-01-31 19:00:00 UTC = 1769886000
        //   in +05:30: 2026-02-01 00:30:00 (2026-02-01 / 2026-02)
        //   in -08:00: 2026-01-31 11:00:00 (2026-01-31 / 2026-01)
        // 2026-02-01 07:00:00 UTC = 1769929200
        //   in +05:30: 2026-02-01 12:30:00 (2026-02-01 / 2026-02)
        //   in -08:00: 2026-01-31 23:00:00 (2026-01-31 / 2026-01)
        // 2026-02-01 08:00:00 UTC = 1769932800
        //   in +05:30: 2026-02-01 13:30:00 (2026-02-01 / 2026-02)
        //   in -08:00: 2026-02-01 00:00:00 (2026-02-01 / 2026-02)
        let mut rows = HashMap::new();
        rows.insert((1_769_882_400, "eth0".to_string()), (100, 10));
        rows.insert((1_769_886_000, "eth0".to_string()), (200, 20));
        rows.insert((1_769_929_200, "eth0".to_string()), (300, 30));
        rows.insert((1_769_932_800, "eth0".to_string()), (400, 40));
        storage
            .flush_buckets(&rows)
            .expect("flush timezone fixtures");

        let from_ms = 1_769_882_400 * 1_000;
        let to_ms = 1_769_932_800 * 1_000;

        // UTC+05:30 (+330 min): 18:00Z is Jan, 19:00Z+07:00Z+08:00Z are Feb
        let days_ist = storage
            .usage_by_day(from_ms, to_ms, 330)
            .expect("usage_by_day +05:30");
        assert_eq!(
            days_ist,
            vec![
                DayUsage {
                    date: "2026-01-31".to_string(),
                    rx_bytes: 100,
                    tx_bytes: 10,
                },
                DayUsage {
                    date: "2026-02-01".to_string(),
                    rx_bytes: 900,
                    tx_bytes: 90,
                },
            ]
        );
        let months_ist = storage
            .usage_by_month(from_ms, to_ms, 330)
            .expect("usage_by_month +05:30");
        assert_eq!(
            months_ist,
            vec![
                MonthUsage {
                    month: "2026-01".to_string(),
                    rx_bytes: 100,
                    tx_bytes: 10,
                },
                MonthUsage {
                    month: "2026-02".to_string(),
                    rx_bytes: 900,
                    tx_bytes: 90,
                },
            ]
        );

        // UTC-08:00 (-480 min): 18:00Z+19:00Z+07:00Z are Jan 31, 08:00Z is Feb 01
        let days_pst = storage
            .usage_by_day(from_ms, to_ms, -480)
            .expect("usage_by_day -08:00");
        assert_eq!(
            days_pst,
            vec![
                DayUsage {
                    date: "2026-01-31".to_string(),
                    rx_bytes: 600,
                    tx_bytes: 60,
                },
                DayUsage {
                    date: "2026-02-01".to_string(),
                    rx_bytes: 400,
                    tx_bytes: 40,
                },
            ]
        );
        let months_pst = storage
            .usage_by_month(from_ms, to_ms, -480)
            .expect("usage_by_month -08:00");
        assert_eq!(
            months_pst,
            vec![
                MonthUsage {
                    month: "2026-01".to_string(),
                    rx_bytes: 600,
                    tx_bytes: 60,
                },
                MonthUsage {
                    month: "2026-02".to_string(),
                    rx_bytes: 400,
                    tx_bytes: 40,
                },
            ]
        );
    }

    #[test]
    fn kernel_counter_reset_creates_no_spike_or_negative_value() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(60))
                .expect("spawn writer");

        let mut calc = RateCalculator::new();
        let t0 = Instant::now();

        // Baseline tick: 0 deltas persisted (never persist raw counters!)
        let (_, d0) = calc.update_with_deltas(
            vec![
                RawReading {
                    name: "lo".to_string(),
                    rx_bytes: 99_999,
                    tx_bytes: 99_999,
                    is_up: true,
                },
                RawReading {
                    name: "eth0".to_string(),
                    rx_bytes: 10_000,
                    tx_bytes: 5_000,
                    is_up: true,
                },
            ],
            t0,
        );
        writer.record(3_600, d0);

        // Normal traffic
        let (_, d1) = calc.update_with_deltas(
            vec![
                RawReading {
                    name: "lo".to_string(),
                    rx_bytes: 150_000,
                    tx_bytes: 150_000,
                    is_up: true,
                },
                RawReading {
                    name: "eth0".to_string(),
                    rx_bytes: 11_500,
                    tx_bytes: 5_500,
                    is_up: true,
                },
            ],
            t0 + Duration::from_secs(1),
        );
        writer.record(3_601, d1);

        // Counter reset backwards
        let (_, d2) = calc.update_with_deltas(
            vec![RawReading {
                name: "eth0".to_string(),
                rx_bytes: 200,
                tx_bytes: 100,
                is_up: true,
            }],
            t0 + Duration::from_secs(2),
        );
        writer.record(3_602, d2);

        // Next tick after reset accumulates against new baseline
        let (_, d3) = calc.update_with_deltas(
            vec![RawReading {
                name: "eth0".to_string(),
                rx_bytes: 700,
                tx_bytes: 300,
                is_up: true,
            }],
            t0 + Duration::from_secs(3),
        );
        writer.record(3_603, d3);

        writer.flush().expect("flush");

        // Total should be (11500-10000) + (700-200) = 2000 rx, (5500-5000) + (300-100) = 700 tx
        // and "lo" must be excluded.
        assert_eq!(
            storage.total_usage().expect("total"),
            TotalUsage {
                rx_bytes: 2_000,
                tx_bytes: 700
            }
        );
    }

    #[test]
    fn dropping_writer_flushes_pending_deltas() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        writer.record(
            7_200,
            vec![InterfaceDelta {
                name: "eth0".to_string(),
                rx_bytes: 4_096,
                tx_bytes: 1_024,
            }],
        );

        // Drop without explicit flush: graceful shutdown must flush before returning
        drop(writer);

        assert_eq!(
            storage.total_usage().expect("total after drop"),
            TotalUsage {
                rx_bytes: 4_096,
                tx_bytes: 1_024
            }
        );
    }

    #[test]
    fn export_and_pruning_work_as_expected() {
        let storage = UsageStorage::open_in_memory().expect("in-memory DB");
        let mut rows = HashMap::new();
        rows.insert((1_000 * SECONDS_PER_DAY, "eth0".to_string()), (100, 50));
        rows.insert((1_010 * SECONDS_PER_DAY, "wlan0".to_string()), (300, 150));
        storage.flush_buckets(&rows).expect("flush rows");

        let by_iface = storage
            .usage_by_interface(0, 2_000 * SECONDS_PER_DAY * 1_000)
            .expect("usage_by_interface");
        assert_eq!(
            by_iface,
            vec![
                InterfaceUsage {
                    interface: "wlan0".to_string(),
                    rx_bytes: 300,
                    tx_bytes: 150,
                },
                InterfaceUsage {
                    interface: "eth0".to_string(),
                    rx_bytes: 100,
                    tx_bytes: 50,
                },
            ]
        );

        let csv = storage.export_usage(ExportFormat::Csv).expect("csv export");
        assert!(csv.starts_with("bucket_start,interface,rx_bytes,tx_bytes\n"));
        assert!(csv.contains("eth0,100,50"));
        assert!(csv.contains("wlan0,300,150"));

        let json = storage
            .export_usage(ExportFormat::Json)
            .expect("json export");
        assert!(json.contains("\"rxBytes\": 300"));

        // Keep all when retention_days == 0
        assert_eq!(
            storage
                .prune_older_than_days(0, 1_010 * SECONDS_PER_DAY)
                .expect("keep all"),
            0
        );

        // Prune > 5 days relative to day 1010 -> removes day 1000, keeps day 1010
        assert_eq!(
            storage
                .prune_older_than_days(5, 1_010 * SECONDS_PER_DAY)
                .expect("prune > 5 days"),
            1
        );
        assert_eq!(
            storage.total_usage().expect("remaining"),
            TotalUsage {
                rx_bytes: 300,
                tx_bytes: 150
            }
        );
    }

    #[test]
    fn app_upsert_accumulates_within_hour_and_splits_across_hour_boundary() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        writer.record_apps(
            3_590,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 1_000,
                tx_delta: 200,
            }],
        );
        writer.record_apps(
            3_595,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 500,
                tx_delta: 100,
            }],
        );
        writer.record_apps(
            3_610,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 2_000,
                tx_delta: 400,
            }],
        );
        writer.flush().expect("flush app batches");

        assert_eq!(
            storage.app_total_usage("/usr/bin/curl").expect("app total"),
            TotalUsage {
                rx_bytes: 3_500,
                tx_bytes: 700,
            }
        );

        let rows = storage.all_app_hourly_rows().expect("app hourly rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].bucket_start, 0);
        assert_eq!(rows[0].rx_bytes, 1_500);
        assert_eq!(rows[0].tx_bytes, 300);
        assert_eq!(rows[1].bucket_start, 3_600);
        assert_eq!(rows[1].rx_bytes, 2_000);
        assert_eq!(rows[1].tx_bytes, 400);
    }

    #[test]
    fn migrates_phase1_db_to_v2_non_destructively_and_idempotently() {
        let temp_dir = std::env::temp_dir().join(format!(
            "fluxus_storage_v1_mig_{}_{}",
            std::process::id(),
            current_utc_secs()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("phase1.db");

        // Build an authentic Phase 1 database (`schema_version = '1'`).
        {
            let conn = Connection::open(&db_path).expect("create phase1 db");
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('schema_version', '1');
                 CREATE TABLE usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     interface TEXT NOT NULL,
                     rx_bytes INTEGER NOT NULL,
                     tx_bytes INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, interface)
                 );
                 INSERT INTO usage_hourly (bucket_start, interface, rx_bytes, tx_bytes)
                 VALUES (3600, 'eth0', 12345, 6789);",
            )
            .expect("seed phase1 schema");
        }

        // Open with v2 storage code -> must migrate cleanly without losing Phase 1 rows.
        {
            let storage = UsageStorage::open(&db_path).expect("migrate to v2");
            assert_eq!(
                storage.total_usage().expect("preserved phase1 total"),
                TotalUsage {
                    rx_bytes: 12_345,
                    tx_bytes: 6_789,
                }
            );
            let conn = storage.conn.lock().expect("lock conn");
            let version: String = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get(0),
                )
                .expect("schema_version");
            assert_eq!(version, "2");
            let idx_exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_app_usage_hourly_app_bucket'",
                    [],
                    |r| r.get(0),
                )
                .expect("check index");
            assert_eq!(idx_exists, 1);
        }

        // Re-open -> idempotent.
        let reopened = UsageStorage::open(&db_path).expect("reopen v2 db");
        assert_eq!(
            reopened.total_usage().expect("phase1 total after reopen"),
            TotalUsage {
                rx_bytes: 12_345,
                tx_bytes: 6_789,
            }
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn top_apps_ordering_limit_and_display_name_updates() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        writer.record_apps(
            3_600,
            vec![
                AppDelta {
                    app_id: "/usr/bin/curl".to_string(),
                    name: "curl-old".to_string(),
                    exe_path: Some("/usr/bin/curl".to_string()),
                    rx_delta: 2_000,
                    tx_delta: 500,
                },
                AppDelta {
                    app_id: "/usr/bin/git".to_string(),
                    name: "git".to_string(),
                    exe_path: Some("/usr/bin/git".to_string()),
                    rx_delta: 4_000,
                    tx_delta: 1_000,
                },
                AppDelta {
                    app_id: "/usr/bin/ssh".to_string(),
                    name: "ssh".to_string(),
                    exe_path: Some("/usr/bin/ssh".to_string()),
                    rx_delta: 300,
                    tx_delta: 200,
                },
            ],
        );
        writer.flush().expect("first flush");

        // Renamed display_name for same app_id updates `apps.display_name`
        writer.record_apps(
            7_200,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 4_000,
                tx_delta: 500,
            }],
        );
        writer.flush().expect("second flush");

        let top_two = storage.top_apps(0, 10_000_000, 2).expect("top 2 apps");
        assert_eq!(
            top_two,
            vec![
                AppUsage {
                    app_id: "/usr/bin/curl".to_string(),
                    name: "curl".to_string(),
                    exe_path: Some("/usr/bin/curl".to_string()),
                    rx_bytes: 6_000,
                    tx_bytes: 1_000,
                    first_seen: Some(3_600),
                    last_seen: Some(7_200),
                },
                AppUsage {
                    app_id: "/usr/bin/git".to_string(),
                    name: "git".to_string(),
                    exe_path: Some("/usr/bin/git".to_string()),
                    rx_bytes: 4_000,
                    tx_bytes: 1_000,
                    first_seen: Some(3_600),
                    last_seen: Some(3_600),
                },
            ]
        );

        assert_eq!(
            storage
                .apps_range_total(0, 10_000_000)
                .expect("apps range total"),
            TotalUsage {
                rx_bytes: 10_300,
                tx_bytes: 2_200,
            }
        );
    }

    #[test]
    fn app_usage_by_day_respects_tz_offsets() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        // 2026-01-15T20:00:00Z
        let utc_secs: i64 = 1_768_507_200;
        writer.record_apps(
            utc_secs,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 9_000,
                tx_delta: 1_000,
            }],
        );
        writer.flush().expect("flush");

        // +05:30 -> 2026-01-16 01:30
        let ist = storage
            .app_usage_by_day("/usr/bin/curl", 0, (utc_secs + 86_400) * 1_000, 330)
            .expect("ist");
        assert_eq!(
            ist,
            vec![DayUsage {
                date: "2026-01-16".to_string(),
                rx_bytes: 9_000,
                tx_bytes: 1_000,
            }]
        );

        // -08:00 -> 2026-01-15 12:00
        let pst = storage
            .app_usage_by_day("/usr/bin/curl", 0, (utc_secs + 86_400) * 1_000, -480)
            .expect("pst");
        assert_eq!(
            pst,
            vec![DayUsage {
                date: "2026-01-15".to_string(),
                rx_bytes: 9_000,
                tx_bytes: 1_000,
            }]
        );
    }

    #[test]
    fn shutdown_flushes_pending_interface_and_app_deltas_together() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        writer.record(
            7_200,
            vec![InterfaceDelta {
                name: "eth0".to_string(),
                rx_bytes: 5_000,
                tx_bytes: 1_000,
            }],
        );
        writer.record_apps(
            7_200,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 4_500,
                tx_delta: 900,
            }],
        );

        writer.shutdown();

        assert_eq!(
            storage.total_usage().expect("iface total"),
            TotalUsage {
                rx_bytes: 5_000,
                tx_bytes: 1_000,
            }
        );
        assert_eq!(
            storage.app_total_usage("/usr/bin/curl").expect("app total"),
            TotalUsage {
                rx_bytes: 4_500,
                tx_bytes: 900,
            }
        );
    }

    #[test]
    fn prune_and_reset_remove_app_data_and_skip_zero_deltas() {
        let storage = Arc::new(UsageStorage::open_in_memory().expect("in-memory DB"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_secs(300))
                .expect("spawn writer");

        // Zero-delta app must never be written
        writer.record_apps(
            1_000 * SECONDS_PER_DAY,
            vec![AppDelta {
                app_id: "/usr/bin/zero".to_string(),
                name: "zero".to_string(),
                exe_path: Some("/usr/bin/zero".to_string()),
                rx_delta: 0,
                tx_delta: 0,
            }],
        );
        // Old app at day 1000
        writer.record_apps(
            1_000 * SECONDS_PER_DAY,
            vec![AppDelta {
                app_id: "/usr/bin/old".to_string(),
                name: "old".to_string(),
                exe_path: Some("/usr/bin/old".to_string()),
                rx_delta: 500,
                tx_delta: 100,
            }],
        );
        // Newer app at day 1010
        writer.record_apps(
            1_010 * SECONDS_PER_DAY,
            vec![AppDelta {
                app_id: "/usr/bin/new".to_string(),
                name: "new".to_string(),
                exe_path: Some("/usr/bin/new".to_string()),
                rx_delta: 1_000,
                tx_delta: 200,
            }],
        );
        writer.flush().expect("flush");

        let conn_check = storage.conn.lock().expect("lock");
        let zero_count: i64 = conn_check
            .query_row(
                "SELECT COUNT(*) FROM apps WHERE app_id = '/usr/bin/zero'",
                [],
                |r| r.get(0),
            )
            .expect("zero count");
        assert_eq!(zero_count, 0);
        drop(conn_check);

        // Export apps CSV/JSON smoke check
        let apps_csv = storage
            .export_usage_with_scope(ExportFormat::Csv, ExportScope::Apps)
            .expect("apps csv");
        assert!(
            apps_csv.starts_with("bucket_start,app_id,display_name,exe_path,rx_bytes,tx_bytes\n")
        );
        assert!(apps_csv.contains("/usr/bin/new"));

        let apps_json = storage
            .export_usage_with_scope(ExportFormat::Json, ExportScope::Apps)
            .expect("apps json");
        assert!(apps_json.contains("\"appId\": \"/usr/bin/old\""));

        // Prune > 5 days relative to day 1010 -> removes day 1000 row AND orphaned `/usr/bin/old` from `apps`
        let pruned = storage
            .prune_older_than_days(5, 1_010 * SECONDS_PER_DAY)
            .expect("prune");
        assert_eq!(pruned, 1);
        assert_eq!(
            storage.app_total_usage("/usr/bin/old").expect("old gone"),
            TotalUsage {
                rx_bytes: 0,
                tx_bytes: 0,
            }
        );

        let conn = storage.conn.lock().expect("lock");
        let remaining_apps: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT app_id FROM apps ORDER BY app_id ASC")
                .expect("prep");
            stmt.query_map([], |r| r.get(0))
                .expect("query")
                .collect::<Result<Vec<_>, _>>()
                .expect("collect")
        };
        assert_eq!(remaining_apps, vec!["/usr/bin/new".to_string()]);
        drop(conn);

        // Reset clears usage_hourly, app_usage_hourly, and apps
        storage.clear_usage().expect("clear_usage");
        assert!(
            storage
                .top_apps(0, 2_000 * SECONDS_PER_DAY * 1_000, 10)
                .expect("top_apps empty")
                .is_empty()
        );
        let conn = storage.conn.lock().expect("lock");
        let apps_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM apps", [], |r| r.get(0))
            .expect("count apps");
        assert_eq!(apps_left, 0);
    }
}
