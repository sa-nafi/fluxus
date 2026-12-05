use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock as StdRwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, OptionalExtension, backup::Backup, params};

use crate::interfaces::InterfaceDelta;
use crate::models::{
    AlertKind, AlertRecord, AppHourlyUsageRow, AppUsage, CapScope, DayUsage, DbInfo, DbTableCounts,
    ExportFormat, ExportScope, HourlyUsageRow, InterfaceUsage, MonthUsage, RestoreResult,
    TotalUsage, VacuumResult,
};
use crate::per_app::AppDelta;

/// Interval between periodic SQLite flushes.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
const DAILY_PRUNE_INTERVAL: Duration = Duration::from_secs(86_400);
const CURRENT_SCHEMA_VERSION: u32 = 4;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_DAY: i64 = 86_400;
const SQLITE_MAGIC_HEADER: &[u8; 16] = b"SQLite format 3\0";
const MIN_BACKUP_FILE_BYTES: u64 = 100;
const MAX_BACKUP_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
static BACKUP_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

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
    path: Option<PathBuf>,
    vacuum_busy: Arc<AtomicBool>,
}

struct VacuumBusyGuard<'a>(&'a AtomicBool);

impl Drop for VacuumBusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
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
        Self::init(conn, Some(path.to_path_buf()))
    }

    /// Opens an in-memory SQLite database initialized with the Fluxus schema (for tests).
    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory().context("failed to open in-memory SQLite DB")?;
        Self::init(conn, None)
    }

    fn init(mut conn: Connection, path: Option<PathBuf>) -> anyhow::Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("failed to enable WAL mode")?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .context("failed to set synchronous pragma")?;
        conn.pragma_update(None, "busy_timeout", 5_000)
            .context("failed to set busy_timeout pragma")?;

        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
            vacuum_busy: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Returns the filesystem path of the SQLite database, or `None` for in-memory storage.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns `true` while a `VACUUM` operation is currently running.
    pub fn is_vacuum_busy(&self) -> bool {
        self.vacuum_busy.load(Ordering::Acquire)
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
        app_buckets: &HashMap<(i64, String, String), (u64, u64)>,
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
                    "INSERT INTO app_usage_iface_hourly (bucket_start, app_id, interface, rx_bytes, tx_bytes)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(bucket_start, app_id, interface) DO UPDATE SET
                       rx_bytes = rx_bytes + excluded.rx_bytes,
                       tx_bytes = tx_bytes + excluded.tx_bytes",
                )
                .context("prepare app_usage_iface_hourly upsert")?;

            for ((bucket_start, app_id, interface), &(rx, tx_bytes)) in app_buckets {
                if rx == 0 && tx_bytes == 0 {
                    continue;
                }
                let rx_i64 = u64_to_i64_saturated(rx);
                let tx_i64 = u64_to_i64_saturated(tx_bytes);
                stmt.execute(params![bucket_start, app_id, interface, rx_i64, tx_i64])
                    .with_context(|| {
                        format!(
                            "upsert app_usage_iface_hourly for bucket={bucket_start} app={app_id} interface={interface}"
                        )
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

    /// Returns top applications by combined persisted bytes within `[from_ms, to_ms]`,
    /// optionally scoped to a single `interface` (excluding legacy `"*"` rows when filtered).
    pub fn top_apps(
        &self,
        from_ms: i64,
        to_ms: i64,
        limit: u32,
        interface: Option<&str>,
    ) -> anyhow::Result<Vec<AppUsage>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);
        let iface_filter = normalize_interface_filter(interface);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<AppUsage> {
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
        };

        if let Some(iface) = iface_filter {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT u.app_id,
                            COALESCE(a.display_name, u.app_id) AS name,
                            a.exe_path,
                            COALESCE(SUM(u.rx_bytes), 0) AS total_rx,
                            COALESCE(SUM(u.tx_bytes), 0) AS total_tx,
                            a.first_seen,
                            a.last_seen
                     FROM app_usage_iface_hourly u
                     LEFT JOIN apps a ON a.app_id = u.app_id
                     WHERE u.bucket_start >= ?1
                       AND u.bucket_start <= ?2
                       AND u.interface = ?3
                       AND u.interface != '*'
                     GROUP BY u.app_id
                     ORDER BY (total_rx + total_tx) DESC, u.app_id ASC
                     LIMIT ?4",
                )
                .context("prepare filtered top_apps")?;
            let rows = stmt
                .query_map(
                    params![from_secs, to_secs, iface, i64::from(limit)],
                    map_row,
                )
                .context("execute filtered top_apps")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect filtered top_apps rows")
        } else {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT u.app_id,
                            COALESCE(a.display_name, u.app_id) AS name,
                            a.exe_path,
                            COALESCE(SUM(u.rx_bytes), 0) AS total_rx,
                            COALESCE(SUM(u.tx_bytes), 0) AS total_tx,
                            a.first_seen,
                            a.last_seen
                     FROM app_usage_iface_hourly u
                     LEFT JOIN apps a ON a.app_id = u.app_id
                     WHERE u.bucket_start >= ?1 AND u.bucket_start <= ?2
                     GROUP BY u.app_id
                     ORDER BY (total_rx + total_tx) DESC, u.app_id ASC
                     LIMIT ?3",
                )
                .context("prepare top_apps")?;
            let rows = stmt
                .query_map(params![from_secs, to_secs, i64::from(limit)], map_row)
                .context("execute top_apps")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect top_apps rows")
        }
    }

    /// Returns total persisted per-app receive and transmit bytes across all apps within `[from_ms, to_ms]`,
    /// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
    pub fn apps_range_total(
        &self,
        from_ms: i64,
        to_ms: i64,
        interface: Option<&str>,
    ) -> anyhow::Result<TotalUsage> {
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);
        let iface_filter = normalize_interface_filter(interface);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let (rx, tx): (i64, i64) = if let Some(iface) = iface_filter {
            conn.query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_iface_hourly
                 WHERE bucket_start >= ?1
                   AND bucket_start <= ?2
                   AND interface = ?3
                   AND interface != '*'",
                params![from_secs, to_secs, iface],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query filtered apps_range_total")?
        } else {
            conn.query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_iface_hourly
                 WHERE bucket_start >= ?1 AND bucket_start <= ?2",
                params![from_secs, to_secs],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query apps_range_total")?
        };

        Ok(TotalUsage {
            rx_bytes: i64_to_u64(rx),
            tx_bytes: i64_to_u64(tx),
        })
    }

    /// Returns persisted usage for `app_id` grouped by local calendar day (`YYYY-MM-DD`) within `[from_ms, to_ms]`,
    /// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
    ///
    /// Uses the same fixed `tz_offset_minutes` convention and DST caveat as [`Self::usage_by_day`].
    pub fn app_usage_by_day(
        &self,
        app_id: &str,
        from_ms: i64,
        to_ms: i64,
        tz_offset_minutes: i32,
        interface: Option<&str>,
    ) -> anyhow::Result<Vec<DayUsage>> {
        let offset_secs = i64::from(tz_offset_minutes) * 60;
        let (from_secs, to_secs) = ms_range_to_secs(from_ms, to_ms);
        let iface_filter = normalize_interface_filter(interface);

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<DayUsage> {
            let date: String = row.get(0)?;
            let rx: i64 = row.get(1)?;
            let tx: i64 = row.get(2)?;
            Ok(DayUsage {
                date,
                rx_bytes: i64_to_u64(rx),
                tx_bytes: i64_to_u64(tx),
            })
        };

        if let Some(iface) = iface_filter {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT strftime('%Y-%m-%d', bucket_start + ?1, 'unixepoch') AS local_day,
                            COALESCE(SUM(rx_bytes), 0),
                            COALESCE(SUM(tx_bytes), 0)
                     FROM app_usage_iface_hourly
                     WHERE app_id = ?2
                       AND bucket_start >= ?3
                       AND bucket_start <= ?4
                       AND interface = ?5
                       AND interface != '*'
                     GROUP BY local_day
                     ORDER BY local_day ASC",
                )
                .context("prepare filtered app_usage_by_day")?;
            let rows = stmt
                .query_map(
                    params![offset_secs, app_id, from_secs, to_secs, iface],
                    map_row,
                )
                .context("execute filtered app_usage_by_day")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect filtered app_usage_by_day rows")
        } else {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT strftime('%Y-%m-%d', bucket_start + ?1, 'unixepoch') AS local_day,
                            COALESCE(SUM(rx_bytes), 0),
                            COALESCE(SUM(tx_bytes), 0)
                     FROM app_usage_iface_hourly
                     WHERE app_id = ?2 AND bucket_start >= ?3 AND bucket_start <= ?4
                     GROUP BY local_day
                     ORDER BY local_day ASC",
                )
                .context("prepare app_usage_by_day")?;
            let rows = stmt
                .query_map(params![offset_secs, app_id, from_secs, to_secs], map_row)
                .context("execute app_usage_by_day")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect app_usage_by_day rows")
        }
    }

    /// Returns all-time persisted receive and transmit byte totals for `app_id`,
    /// optionally scoped to `interface` (excluding legacy `"*"` rows when filtered).
    pub fn app_total_usage(
        &self,
        app_id: &str,
        interface: Option<&str>,
    ) -> anyhow::Result<TotalUsage> {
        let iface_filter = normalize_interface_filter(interface);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let (rx, tx): (i64, i64) = if let Some(iface) = iface_filter {
            conn.query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_iface_hourly
                 WHERE app_id = ?1 AND interface = ?2 AND interface != '*'",
                params![app_id, iface],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query filtered app_total_usage")?
        } else {
            conn.query_row(
                "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                 FROM app_usage_iface_hourly
                 WHERE app_id = ?1",
                params![app_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query app_total_usage")?
        };

        Ok(TotalUsage {
            rx_bytes: i64_to_u64(rx),
            tx_bytes: i64_to_u64(tx),
        })
    }

    /// Exports all stored interface hourly rows as CSV or pretty-printed JSON.
    pub fn export_usage(&self, format: ExportFormat) -> anyhow::Result<String> {
        self.export_usage_with_options(format, ExportScope::Interfaces, None)
    }

    /// Exports stored hourly rows for `scope` as CSV or pretty-printed JSON.
    pub fn export_usage_with_scope(
        &self,
        format: ExportFormat,
        scope: ExportScope,
    ) -> anyhow::Result<String> {
        self.export_usage_with_options(format, scope, None)
    }

    /// Exports stored hourly rows for `scope` and optional `interface` filter as CSV or JSON.
    pub fn export_usage_with_options(
        &self,
        format: ExportFormat,
        scope: ExportScope,
        interface: Option<&str>,
    ) -> anyhow::Result<String> {
        let iface_filter = normalize_interface_filter(interface);
        match scope {
            ExportScope::Interfaces => {
                let rows = self.all_hourly_rows(iface_filter)?;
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
                let rows = self.all_app_hourly_rows(iface_filter)?;
                match format {
                    ExportFormat::Csv => {
                        let mut out = String::from(
                            "bucket_start,app_id,interface,display_name,exe_path,rx_bytes,tx_bytes\n",
                        );
                        for row in rows {
                            let app_id = csv_escape(&row.app_id);
                            let iface = csv_escape(&row.interface);
                            let name = csv_escape(&row.name);
                            let exe_path = csv_escape(row.exe_path.as_deref().unwrap_or(""));
                            out.push_str(&format!(
                                "{},{},{},{},{},{},{}\n",
                                row.bucket_start,
                                app_id,
                                iface,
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
                "DELETE FROM app_usage_iface_hourly WHERE bucket_start < ?1",
                params![cutoff],
            )
            .context("prune old app_usage_iface_hourly rows")?;
        tx.execute(
            "DELETE FROM apps
             WHERE NOT EXISTS (
                 SELECT 1 FROM app_usage_iface_hourly u WHERE u.app_id = apps.app_id
             )",
            [],
        )
        .context("prune orphaned apps rows")?;
        tx.commit().context("commit prune transaction")?;
        Ok(iface_deleted + app_deleted)
    }

    /// Removes all persisted usage rows, cap events, and alert history while leaving schema metadata intact.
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
        tx.execute("DELETE FROM app_usage_iface_hourly", [])
            .context("clear app_usage_iface_hourly table")?;
        tx.execute("DELETE FROM apps", [])
            .context("clear apps table")?;
        tx.execute("DELETE FROM cap_events", [])
            .context("clear cap_events table")?;
        tx.execute("DELETE FROM alerts", [])
            .context("clear alerts table")?;
        tx.commit().context("commit clear_usage transaction")?;
        Ok(())
    }

    /// Sums persisted `(rx_bytes, tx_bytes)` over UTC hour buckets `[from_secs, to_secs)` for `scope`.
    pub fn sum_usage_in_range(
        &self,
        from_secs: i64,
        to_secs: i64,
        scope: &CapScope,
    ) -> anyhow::Result<(u64, u64)> {
        if to_secs <= from_secs {
            return Ok((0, 0));
        }

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let (rx, tx): (i64, i64) = match scope {
            CapScope::Total => conn
                .query_row(
                    "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                     FROM usage_hourly
                     WHERE bucket_start >= ?1 AND bucket_start < ?2",
                    params![from_secs, to_secs],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .context("query total cap range sum")?,
            CapScope::Interface(iface) => conn
                .query_row(
                    "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                     FROM usage_hourly
                     WHERE interface = ?3 AND bucket_start >= ?1 AND bucket_start < ?2",
                    params![from_secs, to_secs, iface],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .context("query interface cap range sum")?,
            CapScope::App(app_id) => conn
                .query_row(
                    "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
                     FROM app_usage_iface_hourly
                     WHERE app_id = ?3 AND bucket_start >= ?1 AND bucket_start < ?2",
                    params![from_secs, to_secs, app_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .context("query app cap range sum")?,
        };

        Ok((i64_to_u64(rx), i64_to_u64(tx)))
    }

    /// Records a cap threshold crossing if not already recorded for `(cap_id, period_start_secs, threshold)`.
    ///
    /// Returns `true` when this call inserted a new row (meaning the alert should fire).
    pub fn record_cap_event_if_new(
        &self,
        cap_id: &str,
        period_start_secs: i64,
        threshold: u8,
        fired_at_ms: i64,
    ) -> anyhow::Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let inserted = conn
            .execute(
                "INSERT OR IGNORE INTO cap_events (cap_id, period_start, threshold, fired_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![cap_id, period_start_secs, i64::from(threshold), fired_at_ms],
            )
            .context("insert cap_event")?;
        Ok(inserted > 0)
    }

    /// Persists an [`AlertRecord`] and trims history to at most `max_keep` newest rows.
    pub fn insert_alert_and_prune(
        &self,
        alert: &AlertRecord,
        max_keep: usize,
    ) -> anyhow::Result<()> {
        let kind_str = match alert.kind {
            AlertKind::Cap => "cap",
            AlertKind::Rate => "rate",
        };
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let tx = conn.transaction().context("begin insert alert tx")?;
        tx.execute(
            "INSERT OR REPLACE INTO alerts (id, kind, title, message, fired_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                alert.id,
                kind_str,
                alert.title,
                alert.message,
                alert.fired_at_ms
            ],
        )
        .context("insert alert row")?;

        let keep = i64::try_from(max_keep).unwrap_or(200);
        tx.execute(
            "DELETE FROM alerts
             WHERE id NOT IN (
                 SELECT id FROM alerts ORDER BY fired_at DESC, rowid DESC LIMIT ?1
             )",
            params![keep],
        )
        .context("prune old alerts")?;
        tx.commit().context("commit insert alert tx")?;
        Ok(())
    }

    /// Returns up to `limit` most recent [`AlertRecord`] entries ordered newest first.
    pub fn list_alerts(&self, limit: usize) -> anyhow::Result<Vec<AlertRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, kind, title, message, fired_at
                 FROM alerts
                 ORDER BY fired_at DESC, rowid DESC
                 LIMIT ?1",
            )
            .context("prepare list_alerts")?;
        let limit_i64 = i64::try_from(limit).unwrap_or(200);
        let rows = stmt
            .query_map(params![limit_i64], |row| {
                let id: String = row.get(0)?;
                let kind_str: String = row.get(1)?;
                let title: String = row.get(2)?;
                let message: String = row.get(3)?;
                let fired_at_ms: i64 = row.get(4)?;
                let kind = if kind_str == "rate" {
                    AlertKind::Rate
                } else {
                    AlertKind::Cap
                };
                Ok(AlertRecord {
                    id,
                    kind,
                    title,
                    message,
                    fired_at_ms,
                })
            })
            .context("execute list_alerts")?;
        rows.collect::<Result<Vec<_>, _>>()
            .context("collect list_alerts rows")
    }

    /// Deletes all persisted alert history entries, returning the number of rows removed.
    pub fn clear_alerts(&self) -> anyhow::Result<u64> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
        let deleted = conn
            .execute("DELETE FROM alerts", [])
            .context("clear alerts table")?;
        Ok(deleted as u64)
    }

    /// Returns file size, table row counts, bucket time bounds, and schema version for this database.
    pub fn db_info(&self) -> anyhow::Result<DbInfo> {
        let (path_str, size_bytes, wal_size_bytes) = match &self.path {
            Some(path) => (
                path.display().to_string(),
                fs::metadata(path).map(|m| m.len()).unwrap_or(0),
                fs::metadata(wal_sidecar_path(path))
                    .map(|m| m.len())
                    .unwrap_or(0),
            ),
            None => (":memory:".to_string(), 0, 0),
        };

        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let usage_hourly = query_table_count(&conn, "usage_hourly")?;
        let apps = query_table_count(&conn, "apps")?;
        let app_usage_iface_hourly = query_table_count(&conn, "app_usage_iface_hourly")?;
        let cap_events = query_table_count(&conn, "cap_events")?;
        let alerts = query_table_count(&conn, "alerts")?;
        let meta = query_table_count(&conn, "meta")?;

        let (oldest_sec, newest_sec): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT MIN(bucket_start), MAX(bucket_start)
                 FROM (
                     SELECT bucket_start FROM usage_hourly
                     UNION ALL
                     SELECT bucket_start FROM app_usage_iface_hourly
                 )",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("query bucket bounds")?;

        let schema_version = read_schema_version(&conn)?;

        Ok(DbInfo {
            path: path_str,
            size_bytes,
            wal_size_bytes,
            row_counts: DbTableCounts {
                usage_hourly,
                apps,
                app_usage_iface_hourly,
                cap_events,
                alerts,
                meta,
            },
            oldest_bucket_ms: oldest_sec.map(|s| s.saturating_mul(1_000)),
            newest_bucket_ms: newest_sec.map(|s| s.saturating_mul(1_000)),
            schema_version,
        })
    }

    /// Runs `VACUUM` while setting the busy flag so background writes queue in memory safely.
    pub fn vacuum(&self) -> anyhow::Result<VacuumResult> {
        if self
            .vacuum_busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            anyhow::bail!("Database vacuum is already in progress");
        }
        let _guard = VacuumBusyGuard(&self.vacuum_busy);

        let size_before_bytes = total_db_disk_bytes(self.path.as_deref());
        {
            let conn = self
                .conn
                .lock()
                .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
            conn.execute_batch(
                "PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .context("vacuum SQLite database")?;
        }
        let size_after_bytes = total_db_disk_bytes(self.path.as_deref());

        Ok(VacuumResult {
            size_before_bytes,
            size_after_bytes,
        })
    }

    /// Creates a consistent online SQLite backup at `dest_path` using SQLite's backup API.
    pub fn backup_to(&self, dest_path: &Path) -> anyhow::Result<()> {
        if dest_path.as_os_str().is_empty() {
            anyhow::bail!("Backup destination path cannot be empty");
        }
        if let Some(live_path) = self.path.as_deref()
            && paths_refer_to_same_file(live_path, dest_path)
        {
            anyhow::bail!("Backup destination cannot overwrite the active database");
        }

        let parent = dest_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create backup directory {}", parent.display()))?;

        let tmp_path = unique_temp_path(dest_path, "backup");
        let res = (|| -> anyhow::Result<()> {
            if let Some(live_path) = self.path.as_deref() {
                let src_conn = Connection::open_with_flags(
                    live_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .with_context(|| {
                    format!(
                        "open read-only source connection at {}",
                        live_path.display()
                    )
                })?;
                run_online_backup(&src_conn, &tmp_path)?;
            } else {
                let src_conn = self
                    .conn
                    .lock()
                    .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;
                run_online_backup(&src_conn, &tmp_path)?;
            }

            if let Ok(file) = File::open(&tmp_path) {
                let _ = file.sync_all();
            }
            fs::rename(&tmp_path, dest_path).with_context(|| {
                format!(
                    "failed to move backup from {} to {}",
                    tmp_path.display(),
                    dest_path.display()
                )
            })?;
            Ok(())
        })();

        if res.is_err() {
            cleanup_sqlite_temp(&tmp_path);
        }
        res
    }

    /// Validates `src_path`, creates a safety backup of the current DB, and stages the new file
    /// to be applied on next launch before the database is opened.
    pub fn stage_restore(&self, src_path: &Path) -> anyhow::Result<RestoreResult> {
        let Some(live_path) = self.path.as_deref() else {
            anyhow::bail!("Cannot stage restore for an in-memory database");
        };

        validate_backup_file(src_path)?;

        if paths_refer_to_same_file(live_path, src_path) {
            anyhow::bail!("Cannot restore from the currently active database file");
        }

        let safety_backup_path = safety_backup_path(live_path);
        self.backup_to(&safety_backup_path)
            .context("failed to create pre-restore safety backup")?;

        let staged_path = staged_restore_path(live_path);
        let staged_tmp = unique_temp_path(&staged_path, "staged");

        let stage_res = (|| -> anyhow::Result<()> {
            let src_conn = Connection::open_with_flags(
                src_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .with_context(|| format!("open restore source {}", src_path.display()))?;
            run_online_backup(&src_conn, &staged_tmp)?;
            if let Ok(file) = File::open(&staged_tmp) {
                let _ = file.sync_all();
            }
            fs::rename(&staged_tmp, &staged_path).with_context(|| {
                format!(
                    "failed to finalize staged restore at {}",
                    staged_path.display()
                )
            })?;
            Ok(())
        })();

        if stage_res.is_err() {
            cleanup_sqlite_temp(&staged_tmp);
            return Err(stage_res
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("stage error")));
        }

        Ok(RestoreResult {
            status: "restart required".to_string(),
            restart_required: true,
            safety_backup_path: safety_backup_path.display().to_string(),
        })
    }

    fn all_app_hourly_rows(
        &self,
        interface: Option<&str>,
    ) -> anyhow::Result<Vec<AppHourlyUsageRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<AppHourlyUsageRow> {
            let bucket_start: i64 = row.get(0)?;
            let app_id: String = row.get(1)?;
            let interface: String = row.get(2)?;
            let name: String = row.get(3)?;
            let exe_path: Option<String> = row.get(4)?;
            let rx: i64 = row.get(5)?;
            let tx: i64 = row.get(6)?;
            Ok(AppHourlyUsageRow {
                bucket_start,
                app_id,
                interface,
                name,
                exe_path,
                rx_bytes: i64_to_u64(rx),
                tx_bytes: i64_to_u64(tx),
            })
        };

        if let Some(iface) = interface {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT u.bucket_start,
                            u.app_id,
                            u.interface,
                            COALESCE(a.display_name, u.app_id) AS name,
                            a.exe_path,
                            u.rx_bytes,
                            u.tx_bytes
                     FROM app_usage_iface_hourly u
                     LEFT JOIN apps a ON a.app_id = u.app_id
                     WHERE u.interface = ?1 AND u.interface != '*'
                     ORDER BY u.bucket_start ASC, u.app_id ASC, u.interface ASC",
                )
                .context("prepare filtered all_app_hourly_rows")?;
            let rows = stmt
                .query_map(params![iface], map_row)
                .context("execute filtered all_app_hourly_rows")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect filtered all_app_hourly_rows")
        } else {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT u.bucket_start,
                            u.app_id,
                            u.interface,
                            COALESCE(a.display_name, u.app_id) AS name,
                            a.exe_path,
                            u.rx_bytes,
                            u.tx_bytes
                     FROM app_usage_iface_hourly u
                     LEFT JOIN apps a ON a.app_id = u.app_id
                     ORDER BY u.bucket_start ASC, u.app_id ASC, u.interface ASC",
                )
                .context("prepare all_app_hourly_rows")?;
            let rows = stmt
                .query_map([], map_row)
                .context("execute all_app_hourly_rows")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect all_app_hourly_rows")
        }
    }

    fn all_hourly_rows(&self, interface: Option<&str>) -> anyhow::Result<Vec<HourlyUsageRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("storage mutex poisoned"))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<HourlyUsageRow> {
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
        };

        if let Some(iface) = interface {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT bucket_start, interface, rx_bytes, tx_bytes
                     FROM usage_hourly
                     WHERE interface = ?1
                     ORDER BY bucket_start ASC, interface ASC",
                )
                .context("prepare filtered all_hourly_rows")?;
            let rows = stmt
                .query_map(params![iface], map_row)
                .context("execute filtered all_hourly_rows")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect filtered all_hourly_rows")
        } else {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT bucket_start, interface, rx_bytes, tx_bytes
                     FROM usage_hourly
                     ORDER BY bucket_start ASC, interface ASC",
                )
                .context("prepare all_hourly_rows")?;
            let rows = stmt
                .query_map([], map_row)
                .context("execute all_hourly_rows")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect all_hourly_rows")
        }
    }
}

/// Callback invoked when the background writer hits a non-fatal persistence error.
pub type StorageWarningCallback = Arc<dyn Fn(&str) + Send + Sync>;
/// Callback invoked after the background writer commits a non-empty or periodic flush.
pub type StorageFlushCallback = Arc<dyn Fn() + Send + Sync>;

/// Thread-safe snapshot of unflushed in-memory deltas held by [`StorageWriter`].
#[derive(Debug, Clone, Default)]
pub struct PendingUsageSnapshot {
    /// Unflushed `(bucket_start, interface) -> (rx_bytes, tx_bytes)` deltas.
    pub ifaces: HashMap<(i64, String), (u64, u64)>,
    /// Unflushed `(bucket_start, app_id, interface) -> (rx_bytes, tx_bytes)` deltas.
    pub app_buckets: HashMap<(i64, String, String), (u64, u64)>,
}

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
    pending_snapshot: Arc<StdRwLock<PendingUsageSnapshot>>,
    on_flush: Arc<StdRwLock<Option<StorageFlushCallback>>>,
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
        let pending_snapshot = Arc::new(StdRwLock::new(PendingUsageSnapshot::default()));
        let thread_snapshot = Arc::clone(&pending_snapshot);
        let on_flush: Arc<StdRwLock<Option<StorageFlushCallback>>> = Arc::new(StdRwLock::new(None));
        let thread_on_flush = Arc::clone(&on_flush);

        let thread = thread::Builder::new()
            .name("fluxus-storage-writer".to_string())
            .spawn(move || {
                writer_loop(
                    storage,
                    rx,
                    flush_interval,
                    thread_retention,
                    on_warning,
                    thread_snapshot,
                    thread_on_flush,
                )
            })
            .context("spawn storage writer thread")?;

        Ok(Self {
            tx: Mutex::new(Some(tx)),
            thread: Mutex::new(Some(thread)),
            retention_days,
            pending_snapshot,
            on_flush,
        })
    }

    /// Registers a callback invoked after every successful SQLite flush.
    pub fn set_on_flush(&self, cb: StorageFlushCallback) {
        if let Ok(mut guard) = self.on_flush.write() {
            *guard = Some(cb);
        }
    }

    /// Returns a cloned snapshot of unflushed deltas currently buffered in memory.
    pub fn pending_snapshot(&self) -> PendingUsageSnapshot {
        self.pending_snapshot
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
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
    app_buckets: HashMap<(i64, String, String), (u64, u64)>,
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
                .entry((bucket_start, delta.app_id.clone(), delta.interface))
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

fn sync_pending_snapshot(snapshot: &StdRwLock<PendingUsageSnapshot>, pending: &PendingDeltas) {
    if let Ok(mut guard) = snapshot.write() {
        guard.ifaces = pending.ifaces.clone();
        guard.app_buckets = pending.app_buckets.clone();
    }
}

fn invoke_on_flush(on_flush: &StdRwLock<Option<StorageFlushCallback>>) {
    let cb = on_flush.read().ok().and_then(|guard| guard.clone());
    if let Some(cb) = cb {
        cb();
    }
}

fn writer_loop(
    storage: Arc<UsageStorage>,
    rx: mpsc::Receiver<WriterMsg>,
    flush_interval: Duration,
    retention_days: Arc<AtomicU32>,
    on_warning: Option<StorageWarningCallback>,
    pending_snapshot: Arc<StdRwLock<PendingUsageSnapshot>>,
    on_flush: Arc<StdRwLock<Option<StorageFlushCallback>>>,
) {
    let mut pending = PendingDeltas::default();
    let mut last_flush = Instant::now();
    let mut last_prune: Option<Instant> = None;
    let mut last_error: Option<String> = None;

    loop {
        let timeout = flush_interval.saturating_sub(last_flush.elapsed());
        match rx.recv_timeout(timeout) {
            Ok(WriterMsg::Record {
                timestamp_secs,
                deltas,
            }) => {
                pending.accumulate_ifaces(timestamp_secs, deltas);
                sync_pending_snapshot(&pending_snapshot, &pending);
                if last_flush.elapsed() >= flush_interval && !storage.is_vacuum_busy() {
                    let res =
                        flush_and_prune(&storage, &mut pending, &retention_days, &mut last_prune);
                    sync_pending_snapshot(&pending_snapshot, &pending);
                    notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                    if res.is_ok() {
                        invoke_on_flush(&on_flush);
                    }
                    last_flush = Instant::now();
                }
            }
            Ok(WriterMsg::RecordApps {
                timestamp_secs,
                deltas,
            }) => {
                pending.accumulate_apps(timestamp_secs, deltas);
                sync_pending_snapshot(&pending_snapshot, &pending);
                if last_flush.elapsed() >= flush_interval && !storage.is_vacuum_busy() {
                    let res =
                        flush_and_prune(&storage, &mut pending, &retention_days, &mut last_prune);
                    sync_pending_snapshot(&pending_snapshot, &pending);
                    notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                    if res.is_ok() {
                        invoke_on_flush(&on_flush);
                    }
                    last_flush = Instant::now();
                }
            }
            Ok(WriterMsg::Flush(ack)) => {
                drain_pending_records(&rx, &mut pending);
                let res = flush_pending_only(&storage, &mut pending);
                sync_pending_snapshot(&pending_snapshot, &pending);
                notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                if res.is_ok() {
                    invoke_on_flush(&on_flush);
                }
                last_flush = Instant::now();
                let _ = ack.send(res.map_err(|err| err.to_string()));
            }
            Ok(WriterMsg::ClearPending(ack)) => {
                drain_pending_records(&rx, &mut pending);
                pending.clear();
                sync_pending_snapshot(&pending_snapshot, &pending);
                last_flush = Instant::now();
                let _ = ack.send(Ok(()));
            }
            Ok(WriterMsg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                drain_pending_records(&rx, &mut pending);
                let res = flush_pending_only(&storage, &mut pending);
                sync_pending_snapshot(&pending_snapshot, &pending);
                notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if !storage.is_vacuum_busy() {
                    let res =
                        flush_and_prune(&storage, &mut pending, &retention_days, &mut last_prune);
                    sync_pending_snapshot(&pending_snapshot, &pending);
                    notify_flush_result(&res, &mut last_error, on_warning.as_ref());
                    if res.is_ok() {
                        invoke_on_flush(&on_flush);
                    }
                    last_flush = Instant::now();
                }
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

fn flush_pending_only(storage: &UsageStorage, pending: &mut PendingDeltas) -> anyhow::Result<()> {
    if !pending.is_empty() {
        if let Err(err) =
            storage.flush_all(&pending.ifaces, &pending.app_buckets, &pending.app_meta)
        {
            tracing::warn!(error = %err, "failed to flush usage deltas to SQLite");
            return Err(err);
        }
        pending.clear();
    }
    Ok(())
}

fn flush_and_prune(
    storage: &UsageStorage,
    pending: &mut PendingDeltas,
    retention_days: &AtomicU32,
    last_prune: &mut Option<Instant>,
) -> anyhow::Result<()> {
    flush_pending_only(storage, pending)?;

    let days = retention_days.load(Ordering::Relaxed);
    let prune_due = last_prune.is_none_or(|prev| prev.elapsed() >= DAILY_PRUNE_INTERVAL);
    if days > 0 && prune_due {
        match storage.prune_older_than_days(days, current_utc_secs()) {
            Ok(deleted) => {
                *last_prune = Some(Instant::now());
                if deleted > 0 {
                    tracing::info!(deleted, retention_days = days, "auto-pruned old usage rows");
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to prune expired usage rows");
            }
        }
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
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', '2')",
            [],
        )
        .context("write schema_version v2")?;
        tx.commit().context("commit v2 schema migration")?;
    }

    if current_version < 3 {
        let tx = conn.transaction().context("begin v3 schema migration")?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_usage_iface_hourly (
                 bucket_start INTEGER NOT NULL,
                 app_id       TEXT    NOT NULL,
                 interface    TEXT    NOT NULL,
                 rx_bytes     INTEGER NOT NULL,
                 tx_bytes     INTEGER NOT NULL,
                 PRIMARY KEY (bucket_start, app_id, interface)
             );
             CREATE INDEX IF NOT EXISTS idx_app_usage_iface_hourly_app_bucket
                 ON app_usage_iface_hourly(app_id, bucket_start);
             CREATE INDEX IF NOT EXISTS idx_app_usage_iface_hourly_iface_bucket
                 ON app_usage_iface_hourly(interface, bucket_start);",
        )
        .context("create v3 interface-aware per-app table")?;

        let legacy_exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'app_usage_hourly')",
                [],
                |row| row.get(0),
            )
            .context("check legacy app_usage_hourly table")?;

        if legacy_exists {
            tx.execute(
                "INSERT OR IGNORE INTO app_usage_iface_hourly (bucket_start, app_id, interface, rx_bytes, tx_bytes)
                 SELECT bucket_start, app_id, '*', rx_bytes, tx_bytes
                 FROM app_usage_hourly",
                [],
            )
            .context("copy legacy app_usage_hourly rows with interface='*'")?;
            tx.execute("DROP TABLE app_usage_hourly", [])
                .context("drop migrated legacy app_usage_hourly table")?;
        }

        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', '3')",
            [],
        )
        .context("write schema_version v3")?;
        tx.commit().context("commit v3 schema migration")?;
    }

    if current_version < 4 {
        let tx = conn.transaction().context("begin v4 schema migration")?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS cap_events (
                 cap_id       TEXT    NOT NULL,
                 period_start INTEGER NOT NULL,
                 threshold    INTEGER NOT NULL,
                 fired_at     INTEGER NOT NULL,
                 PRIMARY KEY (cap_id, period_start, threshold)
             );
             CREATE TABLE IF NOT EXISTS alerts (
                 id       TEXT    PRIMARY KEY,
                 kind     TEXT    NOT NULL,
                 title    TEXT    NOT NULL,
                 message  TEXT    NOT NULL,
                 fired_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_alerts_fired_at
                 ON alerts(fired_at DESC);",
        )
        .context("create v4 cap_events and alerts tables")?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?1)",
            params![CURRENT_SCHEMA_VERSION.to_string()],
        )
        .context("write schema_version v4")?;
        tx.commit().context("commit v4 schema migration")?;
    }

    Ok(())
}

/// Applies a staged database restore file (if present) before opening `db_path`.
///
/// Removes stale `-wal` and `-shm` sidecars after re-validating the staged file so
/// the next `UsageStorage::open` opens a clean database without replaying old WAL frames.
pub fn apply_staged_restore(db_path: &Path) -> anyhow::Result<bool> {
    let staged_path = staged_restore_path(db_path);
    if !staged_path.exists() {
        return Ok(false);
    }

    if let Err(err) = validate_backup_file(&staged_path) {
        let invalid_path = db_path.with_file_name(format!(
            "{}.staged.invalid",
            db_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("fluxus.db")
        ));
        let _ = fs::rename(&staged_path, &invalid_path);
        return Err(err).context("staged restore file failed pre-launch validation");
    }

    for sidecar in [wal_sidecar_path(db_path), shm_sidecar_path(db_path)] {
        if sidecar.exists() {
            fs::remove_file(&sidecar).with_context(|| {
                format!(
                    "failed to remove stale SQLite sidecar {}",
                    sidecar.display()
                )
            })?;
        }
    }

    fs::rename(&staged_path, db_path).with_context(|| {
        format!(
            "failed to promote staged restore {} to {}",
            staged_path.display(),
            db_path.display()
        )
    })?;
    Ok(true)
}

/// Validates a candidate SQLite backup file for magic header, size, integrity, schema version,
/// and required Fluxus tables/columns without modifying the file.
pub fn validate_backup_file(src_path: &Path) -> anyhow::Result<u32> {
    let meta = fs::metadata(src_path)
        .with_context(|| format!("cannot inspect backup file {}", src_path.display()))?;
    if !meta.is_file() {
        anyhow::bail!("Backup source is not a regular file");
    }
    let len = meta.len();
    if !(MIN_BACKUP_FILE_BYTES..=MAX_BACKUP_FILE_BYTES).contains(&len) {
        anyhow::bail!(
            "Backup file size ({len} bytes) is outside valid range ({MIN_BACKUP_FILE_BYTES}..={MAX_BACKUP_FILE_BYTES})"
        );
    }

    let mut header = [0_u8; 16];
    let mut file = File::open(src_path)
        .with_context(|| format!("cannot open backup file {}", src_path.display()))?;
    file.read_exact(&mut header)
        .context("failed to read SQLite header from backup file")?;
    if &header != SQLITE_MAGIC_HEADER {
        anyhow::bail!("Selected file is not a valid SQLite database");
    }

    let conn = Connection::open_with_flags(
        src_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("failed to open SQLite backup at {}", src_path.display()))?;

    let integrity_rows: Vec<String> = {
        let mut stmt = conn
            .prepare("PRAGMA integrity_check")
            .context("prepare PRAGMA integrity_check")?;
        stmt.query_map([], |row| row.get::<_, String>(0))
            .context("run PRAGMA integrity_check")?
            .collect::<Result<Vec<_>, _>>()
            .context("collect PRAGMA integrity_check rows")?
    };
    if integrity_rows.as_slice() != ["ok"] {
        anyhow::bail!(
            "SQLite integrity check failed: {}",
            integrity_rows.join("; ")
        );
    }

    let tables: HashSet<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .context("query sqlite_master tables")?;
        stmt.query_map([], |row| row.get::<_, String>(0))
            .context("read sqlite_master tables")?
            .collect::<Result<Vec<_>, _>>()
            .context("collect sqlite_master tables")?
            .into_iter()
            .collect()
    };

    for required in ["meta", "usage_hourly"] {
        if !tables.contains(required) {
            anyhow::bail!("Backup database is missing required table \"{required}\"");
        }
    }

    let version_str: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .context("read schema_version from backup meta table")?;

    let schema_version = version_str
        .ok_or_else(|| anyhow::anyhow!("Backup database is missing schema_version metadata"))?
        .parse::<u32>()
        .context("Backup schema_version is not a valid integer")?;

    if schema_version < 1 {
        anyhow::bail!("Backup schema version {schema_version} is too old to restore");
    }
    if schema_version > CURRENT_SCHEMA_VERSION {
        anyhow::bail!(
            "Backup schema version {schema_version} is newer than supported version {CURRENT_SCHEMA_VERSION}"
        );
    }

    verify_table_columns(
        &conn,
        "usage_hourly",
        &["bucket_start", "interface", "rx_bytes", "tx_bytes"],
    )?;

    if schema_version >= 2 {
        if !tables.contains("apps") {
            anyhow::bail!("Backup database is missing required table \"apps\"");
        }
        verify_table_columns(
            &conn,
            "apps",
            &[
                "app_id",
                "display_name",
                "exe_path",
                "first_seen",
                "last_seen",
            ],
        )?;

        if schema_version == 2 {
            if !tables.contains("app_usage_hourly") {
                anyhow::bail!("Backup database is missing required table \"app_usage_hourly\"");
            }
            verify_table_columns(
                &conn,
                "app_usage_hourly",
                &["bucket_start", "app_id", "rx_bytes", "tx_bytes"],
            )?;
        } else {
            if !tables.contains("app_usage_iface_hourly") {
                anyhow::bail!(
                    "Backup database is missing required table \"app_usage_iface_hourly\""
                );
            }
            verify_table_columns(
                &conn,
                "app_usage_iface_hourly",
                &[
                    "bucket_start",
                    "app_id",
                    "interface",
                    "rx_bytes",
                    "tx_bytes",
                ],
            )?;
        }
    }

    if schema_version >= 4 {
        if !tables.contains("cap_events") {
            anyhow::bail!("Backup database is missing required table \"cap_events\"");
        }
        verify_table_columns(
            &conn,
            "cap_events",
            &["cap_id", "period_start", "threshold", "fired_at"],
        )?;
        if !tables.contains("alerts") {
            anyhow::bail!("Backup database is missing required table \"alerts\"");
        }
        verify_table_columns(
            &conn,
            "alerts",
            &["id", "kind", "title", "message", "fired_at"],
        )?;
    }

    Ok(schema_version)
}

fn verify_table_columns(
    conn: &Connection,
    table: &str,
    expected_columns: &[&str],
) -> anyhow::Result<()> {
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn
        .prepare(&sql)
        .with_context(|| format!("inspect columns for {table}"))?;
    let cols: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .with_context(|| format!("query columns for {table}"))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("collect columns for {table}"))?
        .into_iter()
        .collect();

    for expected in expected_columns {
        if !cols.contains(*expected) {
            anyhow::bail!("Backup table \"{table}\" is missing column \"{expected}\"");
        }
    }
    Ok(())
}

fn run_online_backup(src_conn: &Connection, dest_path: &Path) -> anyhow::Result<()> {
    let mut dst_conn = Connection::open(dest_path)
        .with_context(|| format!("open backup destination {}", dest_path.display()))?;
    let backup = Backup::new(src_conn, &mut dst_conn).context("initialize SQLite online backup")?;
    backup
        .run_to_completion(
            100,
            Duration::from_millis(10),
            None::<fn(rusqlite::backup::Progress)>,
        )
        .context("execute SQLite online backup")?;
    Ok(())
}

fn query_table_count(conn: &Connection, table: &str) -> anyhow::Result<u64> {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let count: i64 = conn
        .query_row(&sql, [], |row| row.get(0))
        .with_context(|| format!("count rows in {table}"))?;
    Ok(i64_to_u64(count))
}

fn read_schema_version(conn: &Connection) -> anyhow::Result<u32> {
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .context("read schema_version")?;
    match version {
        Some(v) => v.parse::<u32>().context("parse schema_version"),
        None => Ok(CURRENT_SCHEMA_VERSION),
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = OsString::from(path.as_os_str());
    os.push(suffix);
    PathBuf::from(os)
}

fn wal_sidecar_path(db_path: &Path) -> PathBuf {
    append_suffix(db_path, "-wal")
}

fn shm_sidecar_path(db_path: &Path) -> PathBuf {
    append_suffix(db_path, "-shm")
}

fn staged_restore_path(db_path: &Path) -> PathBuf {
    append_suffix(db_path, ".staged")
}

fn safety_backup_path(db_path: &Path) -> PathBuf {
    append_suffix(db_path, &format!(".pre-restore-{}.bak", current_utc_secs()))
}

fn total_db_disk_bytes(path: Option<&Path>) -> u64 {
    let Some(p) = path else {
        return 0;
    };
    let main_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let wal_bytes = fs::metadata(wal_sidecar_path(p))
        .map(|m| m.len())
        .unwrap_or(0);
    main_bytes.saturating_add(wal_bytes)
}

fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn unique_temp_path(target: &Path, tag: &str) -> PathBuf {
    let seq = BACKUP_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fluxus.db");
    parent.join(format!(".{name}.{tag}.tmp.{}.{}", std::process::id(), seq))
}

fn cleanup_sqlite_temp(tmp_path: &Path) {
    let _ = fs::remove_file(tmp_path);
    let _ = fs::remove_file(wal_sidecar_path(tmp_path));
    let _ = fs::remove_file(shm_sidecar_path(tmp_path));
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

fn normalize_interface_filter(interface: Option<&str>) -> Option<&str> {
    interface.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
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

        let rows = storage.all_hourly_rows(None).expect("read rows");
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

        let rows = storage.all_hourly_rows(None).expect("read rows");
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
                interface: "eth0".to_string(),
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
                interface: "eth0".to_string(),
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
                interface: "wlan0".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 2_000,
                tx_delta: 400,
            }],
        );
        writer.flush().expect("flush app batches");

        assert_eq!(
            storage
                .app_total_usage("/usr/bin/curl", None)
                .expect("app total"),
            TotalUsage {
                rx_bytes: 3_500,
                tx_bytes: 700,
            }
        );

        let rows = storage.all_app_hourly_rows(None).expect("app hourly rows");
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
            assert_eq!(version, CURRENT_SCHEMA_VERSION.to_string());
            let idx_exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_app_usage_iface_hourly_app_bucket'",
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
                    interface: "eth0".to_string(),
                    name: "curl-old".to_string(),
                    exe_path: Some("/usr/bin/curl".to_string()),
                    rx_delta: 2_000,
                    tx_delta: 500,
                },
                AppDelta {
                    app_id: "/usr/bin/git".to_string(),
                    interface: "wlan0".to_string(),
                    name: "git".to_string(),
                    exe_path: Some("/usr/bin/git".to_string()),
                    rx_delta: 4_000,
                    tx_delta: 1_000,
                },
                AppDelta {
                    app_id: "/usr/bin/ssh".to_string(),
                    interface: "eth0".to_string(),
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
                interface: "wlan0".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 4_000,
                tx_delta: 500,
            }],
        );
        writer.flush().expect("second flush");

        let top_two = storage
            .top_apps(0, 10_000_000, 2, None)
            .expect("top 2 apps");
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
                .apps_range_total(0, 10_000_000, None)
                .expect("apps range total"),
            TotalUsage {
                rx_bytes: 10_300,
                tx_bytes: 2_200,
            }
        );

        // Filtered by eth0 returns only curl (2000/500) + ssh (300/200)
        let top_eth = storage
            .top_apps(0, 10_000_000, 10, Some("eth0"))
            .expect("top eth0");
        assert_eq!(top_eth.len(), 2);
        assert_eq!(top_eth[0].app_id, "/usr/bin/curl");
        assert_eq!(top_eth[0].rx_bytes, 2_000);
        assert_eq!(
            storage
                .apps_range_total(0, 10_000_000, Some("eth0"))
                .expect("eth0 range total"),
            TotalUsage {
                rx_bytes: 2_300,
                tx_bytes: 700,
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
                interface: "eth0".to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 9_000,
                tx_delta: 1_000,
            }],
        );
        writer.flush().expect("flush");

        // +05:30 -> 2026-01-16 01:30
        let ist = storage
            .app_usage_by_day("/usr/bin/curl", 0, (utc_secs + 86_400) * 1_000, 330, None)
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
            .app_usage_by_day("/usr/bin/curl", 0, (utc_secs + 86_400) * 1_000, -480, None)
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
                interface: "eth0".to_string(),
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
            storage
                .app_total_usage("/usr/bin/curl", None)
                .expect("app total"),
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
                interface: "eth0".to_string(),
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
                interface: "eth0".to_string(),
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
                interface: "wlan0".to_string(),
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
        assert!(apps_csv.starts_with(
            "bucket_start,app_id,interface,display_name,exe_path,rx_bytes,tx_bytes\n"
        ));
        assert!(apps_csv.contains("/usr/bin/new"));

        let apps_json = storage
            .export_usage_with_scope(ExportFormat::Json, ExportScope::Apps)
            .expect("apps json");
        assert!(apps_json.contains("\"appId\": \"/usr/bin/old\""));
        assert!(apps_json.contains("\"interface\": \"wlan0\""));

        // Filtered apps CSV only exports wlan0 rows
        let filtered_csv = storage
            .export_usage_with_options(ExportFormat::Csv, ExportScope::Apps, Some("wlan0"))
            .expect("filtered apps csv");
        assert!(filtered_csv.contains("/usr/bin/new"));
        assert!(!filtered_csv.contains("/usr/bin/old"));

        // Prune > 5 days relative to day 1010 -> removes day 1000 row AND orphaned `/usr/bin/old` from `apps`
        let pruned = storage
            .prune_older_than_days(5, 1_010 * SECONDS_PER_DAY)
            .expect("prune");
        assert_eq!(pruned, 1);
        assert_eq!(
            storage
                .app_total_usage("/usr/bin/old", None)
                .expect("old gone"),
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

        // Reset clears usage_hourly, app_usage_iface_hourly, and apps
        storage.clear_usage().expect("clear_usage");
        assert!(
            storage
                .top_apps(0, 2_000 * SECONDS_PER_DAY * 1_000, 10, None)
                .expect("top_apps empty")
                .is_empty()
        );
        let conn = storage.conn.lock().expect("lock");
        let apps_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM apps", [], |r| r.get(0))
            .expect("count apps");
        assert_eq!(apps_left, 0);
    }

    fn temp_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "fluxus_storage_{label}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn db_info_reports_sizes_counts_bounds_and_schema_version() {
        let dir = temp_test_dir("db_info");
        let db_path = dir.join("fluxus.db");
        let storage = UsageStorage::open(&db_path).expect("open db");

        let mut iface = HashMap::new();
        iface.insert((3_600, "eth0".to_string()), (1_000, 500));
        let mut app_buckets = HashMap::new();
        app_buckets.insert(
            (7_200, "/usr/bin/curl".to_string(), "eth0".to_string()),
            (2_000, 300),
        );
        let mut app_meta = HashMap::new();
        app_meta.insert(
            "/usr/bin/curl".to_string(),
            PendingAppMeta {
                display_name: "Curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                first_seen: 7_200,
                last_seen: 7_250,
            },
        );
        storage
            .flush_all(&iface, &app_buckets, &app_meta)
            .expect("flush");

        let info = storage.db_info().expect("db_info");
        assert_eq!(info.path, db_path.display().to_string());
        assert!(info.size_bytes > 0);
        assert_eq!(info.row_counts.usage_hourly, 1);
        assert_eq!(info.row_counts.apps, 1);
        assert_eq!(info.row_counts.app_usage_iface_hourly, 1);
        assert_eq!(info.row_counts.cap_events, 0);
        assert_eq!(info.row_counts.alerts, 0);
        assert_eq!(info.row_counts.meta, 1);
        assert_eq!(info.oldest_bucket_ms, Some(3_600_000));
        assert_eq!(info.newest_bucket_ms, Some(7_200_000));
        assert_eq!(info.schema_version, CURRENT_SCHEMA_VERSION);

        drop(storage);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_produces_consistent_openable_db_while_writes_continue() {
        let dir = temp_test_dir("backup");
        let db_path = dir.join("fluxus.db");
        let backup_path = dir.join("backups/fluxus-backup.db");

        let storage = Arc::new(UsageStorage::open(&db_path).expect("open db"));
        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_millis(20))
                .expect("spawn writer");

        writer.record(
            3_600,
            vec![InterfaceDelta {
                name: "eth0".to_string(),
                rx_bytes: 10_000,
                tx_bytes: 2_500,
            }],
        );
        writer.flush().expect("initial flush");

        // Enqueue concurrent writes while running online backup
        for step in 1..=10_u64 {
            writer.record(
                3_600 + (step as i64),
                vec![InterfaceDelta {
                    name: "eth0".to_string(),
                    rx_bytes: 100,
                    tx_bytes: 50,
                }],
            );
        }
        storage.backup_to(&backup_path).expect("backup_to");
        writer.shutdown();

        assert!(backup_path.exists());
        assert_eq!(
            validate_backup_file(&backup_path).expect("validate backup"),
            CURRENT_SCHEMA_VERSION
        );
        let backed_up = UsageStorage::open(&backup_path).expect("open backed up db");
        let total = backed_up.total_usage().expect("backup total");
        assert!(total.rx_bytes >= 10_000);
        assert!(total.tx_bytes >= 2_500);

        drop(backed_up);
        drop(storage);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_validation_rejects_non_sqlite_older_newer_and_missing_tables() {
        let dir = temp_test_dir("restore_validate");

        // 1. Non-SQLite file
        let non_sqlite = dir.join("not_a_db.db");
        fs::write(&non_sqlite, vec![b'x'; 512]).expect("write text");
        assert!(validate_backup_file(&non_sqlite).is_err());

        // 2. Older schema_version (0)
        let older_db = dir.join("older.db");
        {
            let conn = Connection::open(&older_db).expect("open older");
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('schema_version', '0');
                 CREATE TABLE usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     interface TEXT NOT NULL,
                     rx_bytes INTEGER NOT NULL,
                     tx_bytes INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, interface)
                 );",
            )
            .expect("seed older");
        }
        assert!(validate_backup_file(&older_db).is_err());

        // 3. Newer schema_version (99)
        let newer_db = dir.join("newer.db");
        {
            let conn = Connection::open(&newer_db).expect("open newer");
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('schema_version', '99');
                 CREATE TABLE usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     interface TEXT NOT NULL,
                     rx_bytes INTEGER NOT NULL,
                     tx_bytes INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, interface)
                 );
                 CREATE TABLE apps (
                     app_id TEXT PRIMARY KEY,
                     display_name TEXT NOT NULL,
                     exe_path TEXT,
                     first_seen INTEGER NOT NULL,
                     last_seen INTEGER NOT NULL
                 );
                 CREATE TABLE app_usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     app_id TEXT NOT NULL,
                     rx_bytes INTEGER NOT NULL,
                     tx_bytes INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, app_id)
                 );",
            )
            .expect("seed newer");
        }
        assert!(validate_backup_file(&newer_db).is_err());

        // 4. Missing tables (v2 without apps/app_usage_hourly)
        let missing_tables_db = dir.join("missing.db");
        {
            let conn = Connection::open(&missing_tables_db).expect("open missing");
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('schema_version', '2');
                 CREATE TABLE usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     interface TEXT NOT NULL,
                     rx_bytes INTEGER NOT NULL,
                     tx_bytes INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, interface)
                 );",
            )
            .expect("seed missing tables");
        }
        assert!(validate_backup_file(&missing_tables_db).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_restore_creates_safety_backup_and_applies_on_next_start() {
        let dir = temp_test_dir("staged_restore");
        let db_path = dir.join("fluxus.db");
        let backup_path = dir.join("clean-backup.db");

        // Create original history and back it up
        {
            let storage = UsageStorage::open(&db_path).expect("open db");
            storage
                .flush_buckets(&bucket(3_600, "eth0", 50_000, 12_000))
                .expect("flush original");
            storage.backup_to(&backup_path).expect("create backup");
        }

        // Mutate live DB (clear + write different usage), then stage restore
        let safety_path = {
            let storage = UsageStorage::open(&db_path).expect("reopen db");
            storage.clear_usage().expect("clear");
            storage
                .flush_buckets(&bucket(7_200, "wlan0", 999, 111))
                .expect("write post-clear");

            let res = storage.stage_restore(&backup_path).expect("stage_restore");
            assert_eq!(res.status, "restart required");
            assert!(res.restart_required);
            assert!(Path::new(&res.safety_backup_path).exists());
            assert!(staged_restore_path(&db_path).exists());
            res.safety_backup_path
        };

        // Leave a stale -wal file to confirm apply_staged_restore removes it before open
        fs::write(wal_sidecar_path(&db_path), b"stale wal").expect("write dummy wal");

        // Simulate next launch: apply_staged_restore runs before UsageStorage::open
        let applied = apply_staged_restore(&db_path).expect("apply_staged_restore");
        assert!(applied);
        assert!(!staged_restore_path(&db_path).exists());

        let reopened = UsageStorage::open(&db_path).expect("open restored db");
        assert_eq!(
            reopened.total_usage().expect("restored total"),
            TotalUsage {
                rx_bytes: 50_000,
                tx_bytes: 12_000,
            }
        );

        let safety_db = UsageStorage::open(&safety_path).expect("open safety backup");
        assert_eq!(
            safety_db.total_usage().expect("safety total"),
            TotalUsage {
                rx_bytes: 999,
                tx_bytes: 111,
            }
        );

        drop(reopened);
        drop(safety_db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vacuum_with_busy_flag_queues_writer_deltas_safely() {
        let dir = temp_test_dir("vacuum");
        let db_path = dir.join("fluxus.db");
        let storage = Arc::new(UsageStorage::open(&db_path).expect("open db"));

        // Seed and delete rows so vacuum has work to do
        storage
            .flush_buckets(&bucket(3_600, "eth0", 1_000, 500))
            .expect("seed");
        storage.clear_usage().expect("clear");

        let writer =
            StorageWriter::spawn_with_interval(Arc::clone(&storage), Duration::from_millis(15))
                .expect("spawn writer");

        // Simulate active vacuum flag while writer receives deltas
        storage.vacuum_busy.store(true, Ordering::Release);
        writer.record(
            7_200,
            vec![InterfaceDelta {
                name: "eth0".to_string(),
                rx_bytes: 4_000,
                tx_bytes: 1_500,
            }],
        );
        thread::sleep(Duration::from_millis(40));
        storage.vacuum_busy.store(false, Ordering::Release);

        let vac = storage.vacuum().expect("vacuum");
        assert!(vac.size_after_bytes > 0);

        writer.flush().expect("flush queued deltas");
        assert_eq!(
            storage.total_usage().expect("queued deltas persisted"),
            TotalUsage {
                rx_bytes: 4_000,
                tx_bytes: 1_500,
            }
        );

        writer.shutdown();
        drop(storage);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v020_fixture_upgrades_non_destructively_for_db_and_settings() {
        let dir = temp_test_dir("v020_fixture");
        let db_path = dir.join("data/fluxus.db");
        let legacy_settings = dir.join("data/settings.json");
        let config_settings = dir.join("config/settings.json");

        fs::create_dir_all(db_path.parent().expect("data dir")).expect("mkdir data");
        {
            let conn = Connection::open(&db_path).expect("create v0.2.0 db");
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta (key, value) VALUES ('schema_version', '2');
                 CREATE TABLE usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     interface    TEXT    NOT NULL,
                     rx_bytes     INTEGER NOT NULL,
                     tx_bytes     INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, interface)
                 );
                 CREATE TABLE apps (
                     app_id       TEXT PRIMARY KEY,
                     display_name TEXT NOT NULL,
                     exe_path     TEXT,
                     first_seen   INTEGER NOT NULL,
                     last_seen    INTEGER NOT NULL
                 );
                 CREATE TABLE app_usage_hourly (
                     bucket_start INTEGER NOT NULL,
                     app_id       TEXT    NOT NULL,
                     rx_bytes     INTEGER NOT NULL,
                     tx_bytes     INTEGER NOT NULL,
                     PRIMARY KEY (bucket_start, app_id)
                 );
                 INSERT INTO usage_hourly VALUES (1768507200, 'wlan0', 80000, 12000);
                 INSERT INTO apps VALUES ('/usr/bin/curl', 'Curl', '/usr/bin/curl', 1768507200, 1768507500);
                 INSERT INTO app_usage_hourly VALUES (1768507200, '/usr/bin/curl', 64000, 8000);",
            )
            .expect("seed v0.2.0 schema and data");
        }
        fs::write(
            &legacy_settings,
            r#"{"sampleIntervalMs": 500, "theme": "dark", "appsBannerDismissed": true}"#,
        )
        .expect("seed v0.2.0 settings.json");

        let (settings_store, warnings) = crate::settings::SettingsStore::load_or_migrate(
            config_settings,
            Some(&legacy_settings),
        );
        assert!(warnings.is_empty());
        let migrated = settings_store.get().expect("migrated settings");
        assert_eq!(migrated.sample_interval_ms, 500);
        assert_eq!(
            migrated.dismissed_banners,
            vec![crate::models::APPS_LIMITATIONS_BANNER_ID.to_string()]
        );

        let storage = UsageStorage::open(&db_path).expect("open v0.2.0 db");
        assert_eq!(
            storage.total_usage().expect("iface total"),
            TotalUsage {
                rx_bytes: 80_000,
                tx_bytes: 12_000,
            }
        );
        // Host-wide queries sum across all interfaces including legacy '*'
        assert_eq!(
            storage
                .app_total_usage("/usr/bin/curl", None)
                .expect("app total"),
            TotalUsage {
                rx_bytes: 64_000,
                tx_bytes: 8_000,
            }
        );
        assert_eq!(
            storage
                .apps_range_total(0, 2_000_000_000_000, None)
                .expect("apps range total host-wide"),
            TotalUsage {
                rx_bytes: 64_000,
                tx_bytes: 8_000,
            }
        );
        // Filtered queries exclude legacy '*' rows
        assert_eq!(
            storage
                .app_total_usage("/usr/bin/curl", Some("wlan0"))
                .expect("app total filtered excludes legacy"),
            TotalUsage {
                rx_bytes: 0,
                tx_bytes: 0,
            }
        );
        assert!(
            storage
                .top_apps(0, 2_000_000_000_000, 10, Some("wlan0"))
                .expect("top_apps filtered excludes legacy")
                .is_empty()
        );
        assert!(
            storage
                .export_usage_with_options(ExportFormat::Csv, ExportScope::Apps, Some("wlan0"))
                .expect("filtered export excludes legacy")
                .lines()
                .count()
                == 1
        );

        // Verify legacy rows migrated with interface = '*' and old table removed
        {
            let conn = storage.conn.lock().expect("lock");
            let version: String = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get(0),
                )
                .expect("schema_version");
            assert_eq!(version, CURRENT_SCHEMA_VERSION.to_string());
            let old_exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'app_usage_hourly'",
                    [],
                    |r| r.get(0),
                )
                .expect("check old table dropped");
            assert_eq!(old_exists, 0);
            let iface: String = conn
                .query_row(
                    "SELECT interface FROM app_usage_iface_hourly WHERE app_id = '/usr/bin/curl'",
                    [],
                    |r| r.get(0),
                )
                .expect("legacy interface='*'");
            assert_eq!(iface, "*");
        }

        // Subsequent new wlan0 deltas add alongside legacy '*' without overwriting it
        let mut iface_map = HashMap::new();
        iface_map.insert(
            (
                1_768_510_800,
                "/usr/bin/curl".to_string(),
                "wlan0".to_string(),
            ),
            (10_000, 2_000),
        );
        storage
            .flush_all(&HashMap::new(), &iface_map, &HashMap::new())
            .expect("flush new wlan0 row");
        assert_eq!(
            storage
                .app_total_usage("/usr/bin/curl", None)
                .expect("combined total"),
            TotalUsage {
                rx_bytes: 74_000,
                tx_bytes: 10_000,
            }
        );
        assert_eq!(
            storage
                .app_total_usage("/usr/bin/curl", Some("wlan0"))
                .expect("wlan0 only total"),
            TotalUsage {
                rx_bytes: 10_000,
                tx_bytes: 2_000,
            }
        );

        drop(storage);
        let _ = fs::remove_dir_all(&dir);
    }
}
