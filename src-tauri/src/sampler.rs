use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter};
use tokio::sync::{RwLock, watch};
use tokio::time::MissedTickBehavior;

use crate::interfaces::{self, RateCalculator, RawReading};
use crate::models::{NetworkTick, WarningEvent};
use crate::storage::{self, StorageWriter};

/// Tauri event name emitted once per sampling tick.
pub const NETWORK_TICK_EVENT: &str = "network://tick";
/// Tauri event name emitted when a non-fatal backend warning occurs.
pub const WARNING_EVENT: &str = "fluxus://warning";
/// Default sampling interval in milliseconds.
pub const DEFAULT_INTERVAL_MS: u64 = 1_000;
/// Minimum allowed sampling interval in milliseconds.
pub const MIN_INTERVAL_MS: u64 = 250;
/// Maximum allowed sampling interval in milliseconds.
pub const MAX_INTERVAL_MS: u64 = 10_000;
/// Number of missed intervals before treating elapsed gap as suspend/resume re-baseline.
const MAX_GAP_MULTIPLIER: u32 = 5;
const MAX_RETAINED_WARNINGS: usize = 50;

/// Thread-safe store for non-fatal backend warnings (retains startup warnings for initial fetch).
#[derive(Debug, Default)]
pub struct WarningState {
    warnings: Mutex<Vec<WarningEvent>>,
}

impl WarningState {
    /// Creates an empty `WarningState`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a warning and returns the created `WarningEvent`.
    pub fn record(&self, code: impl Into<String>, message: impl Into<String>) -> WarningEvent {
        let event = WarningEvent {
            code: code.into(),
            message: message.into(),
            timestamp_ms: current_timestamp_ms(),
        };
        if let Ok(mut guard) = self.warnings.lock() {
            if guard.len() >= MAX_RETAINED_WARNINGS {
                guard.remove(0);
            }
            guard.push(event.clone());
        }
        event
    }

    /// Returns a snapshot of recorded warnings.
    pub fn list(&self) -> Vec<WarningEvent> {
        self.warnings
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

/// Records a warning and emits `"fluxus://warning"` to the frontend.
pub fn emit_warning(app: &AppHandle, state: &WarningState, code: &str, message: impl Into<String>) {
    let event = state.record(code, message);
    if let Err(err) = app.emit(WARNING_EVENT, &event) {
        tracing::warn!(error = %err, code, "failed to emit warning event");
    }
}

/// Handle to the background network sampler task, stored in Tauri managed state.
#[derive(Debug)]
pub struct SamplerHandle {
    shutdown_tx: watch::Sender<bool>,
    interval_tx: watch::Sender<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    storage_writer: Option<Arc<StorageWriter>>,
}

impl SamplerHandle {
    /// Returns the latest computed `NetworkTick`, or a zeroed tick if none has been sampled yet.
    pub async fn snapshot(&self) -> NetworkTick {
        self.latest_tick
            .read()
            .await
            .clone()
            .unwrap_or_else(NetworkTick::zeroed)
    }

    /// Returns interface names from the most recent tick, if one has been sampled.
    pub async fn interface_names(&self) -> Option<Vec<String>> {
        self.latest_tick
            .read()
            .await
            .as_ref()
            .map(|tick| tick.interfaces.iter().map(|i| i.name.clone()).collect())
    }

    /// Updates the sampling interval in milliseconds (clamped to `250..=10_000`).
    pub fn set_interval_ms(&self, ms: u64) -> Result<(), String> {
        let clamped = clamp_interval_ms(ms);
        self.interval_tx
            .send(clamped)
            .map_err(|_| "sampler is not running".to_string())
    }

    /// Returns a handle to the storage writer, if persistence is attached.
    pub fn storage_writer(&self) -> Option<Arc<StorageWriter>> {
        self.storage_writer.clone()
    }

    /// Configures usage history retention in days (`None` or `Some(0)` keeps all history).
    pub fn set_retention_days(&self, days: Option<u32>) {
        if let Some(writer) = &self.storage_writer {
            writer.set_retention_days(days);
        }
    }

    /// Signals the background sampler task to stop and flushes pending usage deltas.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(writer) = &self.storage_writer {
            writer.shutdown();
        }
    }
}

impl Drop for SamplerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Clamps a requested sampling interval to `[MIN_INTERVAL_MS, MAX_INTERVAL_MS]`.
pub fn clamp_interval_ms(ms: u64) -> u64 {
    ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)
}

/// Spawns the background network sampling task on Tauri's async runtime.
pub fn spawn(
    app: AppHandle,
    initial_interval_ms: u64,
    storage_writer: Option<Arc<StorageWriter>>,
    warnings: Arc<WarningState>,
) -> SamplerHandle {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (interval_tx, interval_rx) = watch::channel(clamp_interval_ms(initial_interval_ms));
    let latest_tick = Arc::new(RwLock::new(None));

    let loop_latest = Arc::clone(&latest_tick);
    let loop_writer = storage_writer.clone();
    let emit_app = app.clone();
    let warn_app = app;
    tauri::async_runtime::spawn(run_loop(
        shutdown_rx,
        interval_rx,
        loop_latest,
        loop_writer,
        interfaces::read_interfaces,
        move |tick| {
            emit_app
                .emit(NETWORK_TICK_EVENT, tick)
                .map_err(|err| err.to_string())
        },
        move |code, message| {
            emit_warning(&warn_app, &warnings, code, message);
        },
    ));

    SamplerHandle {
        shutdown_tx,
        interval_tx,
        latest_tick,
        storage_writer,
    }
}

/// Spawns a sampler loop on the current Tokio runtime using custom reader/emitter callbacks.
///
/// Exposed for integration testing without requiring a live Tauri `AppHandle`.
pub fn spawn_with_reader<R, E, W>(
    initial_interval_ms: u64,
    storage_writer: Option<Arc<StorageWriter>>,
    read_fn: R,
    emit_fn: E,
    warn_fn: W,
) -> (SamplerHandle, tokio::task::JoinHandle<()>)
where
    R: Fn() -> anyhow::Result<Vec<RawReading>> + Copy + Send + Sync + 'static,
    E: FnMut(&NetworkTick) -> Result<(), String> + Send + 'static,
    W: FnMut(&str, String) + Send + 'static,
{
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (interval_tx, interval_rx) = watch::channel(clamp_interval_ms(initial_interval_ms));
    let latest_tick = Arc::new(RwLock::new(None));

    let join = tokio::spawn(run_loop(
        shutdown_rx,
        interval_rx,
        Arc::clone(&latest_tick),
        storage_writer.clone(),
        read_fn,
        emit_fn,
        warn_fn,
    ));

    (
        SamplerHandle {
            shutdown_tx,
            interval_tx,
            latest_tick,
            storage_writer,
        },
        join,
    )
}

async fn run_loop<R, E, W>(
    mut shutdown_rx: watch::Receiver<bool>,
    mut interval_rx: watch::Receiver<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    storage_writer: Option<Arc<StorageWriter>>,
    read_fn: R,
    mut emit_fn: E,
    mut warn_fn: W,
) where
    R: Fn() -> anyhow::Result<Vec<RawReading>> + Copy + Send + Sync + 'static,
    E: FnMut(&NetworkTick) -> Result<(), String> + Send,
    W: FnMut(&str, String) + Send,
{
    let mut period = Duration::from_millis(*interval_rx.borrow_and_update());
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut calculator = RateCalculator::new();
    let mut in_read_error = false;

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                match changed {
                    Ok(()) if *shutdown_rx.borrow_and_update() => break,
                    Ok(()) => {}
                    Err(_) => break,
                }
            }
            changed = interval_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                period = Duration::from_millis(*interval_rx.borrow_and_update());
                ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            }
            _ = ticker.tick() => {
                match tokio::task::spawn_blocking(read_fn).await {
                    Ok(Ok(readings)) => {
                        in_read_error = false;
                        let max_gap = Some(period.saturating_mul(MAX_GAP_MULTIPLIER));
                        let (tick, deltas) = calculator.update_with_max_gap(
                            readings,
                            Instant::now(),
                            max_gap,
                        );
                        if let Some(writer) = &storage_writer {
                            writer.record(storage::current_utc_secs(), deltas);
                        }
                        {
                            let mut guard = latest_tick.write().await;
                            *guard = Some(tick.clone());
                        }
                        if let Err(err) = emit_fn(&tick) {
                            tracing::warn!(error = %err, "failed to emit network tick");
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(error = %err, "failed to read network interfaces; skipping tick");
                        if !in_read_error {
                            in_read_error = true;
                            warn_fn(
                                "PROCFS_READ_ERROR",
                                format!("Unable to read network interfaces: {err}"),
                            );
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "interface reader task failed; skipping tick");
                    }
                }
            }
        }
    }

    tracing::info!("network sampler stopped");
}

fn current_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn clamps_sample_interval_bounds() {
        assert_eq!(clamp_interval_ms(0), 250);
        assert_eq!(clamp_interval_ms(249), 250);
        assert_eq!(clamp_interval_ms(250), 250);
        assert_eq!(clamp_interval_ms(1_000), 1_000);
        assert_eq!(clamp_interval_ms(10_000), 10_000);
        assert_eq!(clamp_interval_ms(25_000), 10_000);
    }

    #[tokio::test]
    async fn recovers_from_transient_read_error_and_stops_on_shutdown() {
        static CALL_COUNT: AtomicUsize = AtomicUsize::new(0);
        CALL_COUNT.store(0, Ordering::SeqCst);

        fn flaky_reader() -> anyhow::Result<Vec<RawReading>> {
            let n = CALL_COUNT.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                anyhow::bail!("transient procfs failure");
            }
            Ok(vec![RawReading {
                name: "eth0".to_string(),
                rx_bytes: 1000 * (n as u64),
                tx_bytes: 500 * (n as u64),
                is_up: true,
            }])
        }

        let emitted = Arc::new(std::sync::Mutex::new(Vec::<NetworkTick>::new()));
        let emitted_clone = Arc::clone(&emitted);
        let warned = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let warned_clone = Arc::clone(&warned);

        let (handle, join) = spawn_with_reader(
            250,
            None,
            flaky_reader,
            move |tick| {
                emitted_clone
                    .lock()
                    .expect("lock emitted")
                    .push(tick.clone());
                Ok(())
            },
            move |code, _| {
                warned_clone
                    .lock()
                    .expect("lock warned")
                    .push(code.to_string());
            },
        );

        // Wait until at least one successful tick after the transient error
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if !emitted.lock().expect("lock emitted").is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("sampler should emit after recovering from transient error");

        assert_eq!(
            warned.lock().expect("lock warned").as_slice(),
            &["PROCFS_READ_ERROR"]
        );

        let snap = handle.snapshot().await;
        assert_eq!(snap.interfaces.len(), 1);
        assert_eq!(snap.interfaces[0].name, "eth0");

        handle.shutdown();
        tokio::time::timeout(Duration::from_secs(1), join)
            .await
            .expect("sampler loop should stop promptly")
            .expect("sampler task should not panic");
    }
}
