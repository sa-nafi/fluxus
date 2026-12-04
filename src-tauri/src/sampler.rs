use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};
use tokio::sync::{RwLock, watch};
use tokio::time::MissedTickBehavior;

use crate::interfaces::{self, RateCalculator, RawReading};
use crate::models::NetworkTick;
use crate::storage::{self, StorageWriter};

/// Tauri event name emitted once per sampling tick.
pub const NETWORK_TICK_EVENT: &str = "network://tick";
/// Default sampling interval in milliseconds.
pub const DEFAULT_INTERVAL_MS: u64 = 1_000;
/// Minimum allowed sampling interval in milliseconds.
pub const MIN_INTERVAL_MS: u64 = 250;
/// Maximum allowed sampling interval in milliseconds.
pub const MAX_INTERVAL_MS: u64 = 10_000;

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
pub fn spawn(app: AppHandle, storage_writer: Option<Arc<StorageWriter>>) -> SamplerHandle {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (interval_tx, interval_rx) = watch::channel(DEFAULT_INTERVAL_MS);
    let latest_tick = Arc::new(RwLock::new(None));

    let loop_latest = Arc::clone(&latest_tick);
    let loop_writer = storage_writer.clone();
    tauri::async_runtime::spawn(run_loop(
        shutdown_rx,
        interval_rx,
        loop_latest,
        loop_writer,
        interfaces::read_interfaces,
        move |tick| {
            app.emit(NETWORK_TICK_EVENT, tick)
                .map_err(|err| err.to_string())
        },
    ));

    SamplerHandle {
        shutdown_tx,
        interval_tx,
        latest_tick,
        storage_writer,
    }
}

async fn run_loop<R, E>(
    mut shutdown_rx: watch::Receiver<bool>,
    mut interval_rx: watch::Receiver<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    storage_writer: Option<Arc<StorageWriter>>,
    read_fn: R,
    mut emit_fn: E,
) where
    R: Fn() -> anyhow::Result<Vec<RawReading>> + Copy + Send + Sync + 'static,
    E: FnMut(&NetworkTick) -> Result<(), String> + Send,
{
    let initial_ms = *interval_rx.borrow_and_update();
    let mut ticker = tokio::time::interval(Duration::from_millis(initial_ms));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut calculator = RateCalculator::new();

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
                let period = Duration::from_millis(*interval_rx.borrow_and_update());
                ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            }
            _ = ticker.tick() => {
                match tokio::task::spawn_blocking(read_fn).await {
                    Ok(Ok(readings)) => {
                        let (tick, deltas) = calculator.update_with_deltas(readings, Instant::now());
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

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (interval_tx, interval_rx) = watch::channel(250);
        let latest_tick = Arc::new(RwLock::new(None));
        let handle = SamplerHandle {
            shutdown_tx,
            interval_tx,
            latest_tick: Arc::clone(&latest_tick),
            storage_writer: None,
        };

        let emitted = Arc::new(std::sync::Mutex::new(Vec::<NetworkTick>::new()));
        let emitted_clone = Arc::clone(&emitted);

        let join = tokio::spawn(run_loop(
            shutdown_rx,
            interval_rx,
            Arc::clone(&latest_tick),
            None,
            flaky_reader,
            move |tick| {
                emitted_clone
                    .lock()
                    .expect("lock emitted")
                    .push(tick.clone());
                Ok(())
            },
        ));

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
