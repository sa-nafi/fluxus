use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock as StdRwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Notify, RwLock, watch};
use tokio::time::MissedTickBehavior;

use crate::app_identity::DesktopIndexStore;
use crate::caps::AlertManager;
use crate::ifaddrs::{self, IfAddrMap};
use crate::interfaces::{self, RateCalculator, RawReading};
use crate::models::{AppsTick, ListeningPortInfo, NetworkTick, PerAppStatus, WarningEvent};
use crate::per_app::{InterfaceRates, PerAppEngine, ProcAppResolver, TrackedConnection};
use crate::sockdiag::{SockDiag, SockDiagError};
use crate::storage::{self, StorageWriter};

/// Tauri event name emitted once per sampling tick.
pub const NETWORK_TICK_EVENT: &str = "network://tick";
/// Tauri event name emitted once per per-app sampling tick.
pub const NETWORK_APPS_EVENT: &str = "network://apps";
/// Tauri event name emitted when a non-fatal backend warning occurs.
pub const WARNING_EVENT: &str = "fluxus://warning";
/// Tauri event name emitted whenever application settings change.
pub const SETTINGS_CHANGED_EVENT: &str = "settings://changed";
/// Default sampling interval in milliseconds.
pub const DEFAULT_INTERVAL_MS: u64 = 1_000;
/// Minimum allowed sampling interval in milliseconds.
pub const MIN_INTERVAL_MS: u64 = 250;
/// Maximum allowed sampling interval in milliseconds.
pub const MAX_INTERVAL_MS: u64 = 10_000;
/// Periodic refresh interval for local interface-address mapping (`getifaddrs`).
const IFADDR_REFRESH_INTERVAL: Duration = Duration::from_secs(5);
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

/// Returns `true` when live ticks should be emitted to the frontend WebView.
pub fn should_emit_to_frontend(window_visible: bool) -> bool {
    window_visible
}

/// Handle to the background network sampler task, stored in Tauri managed state.
#[derive(Debug)]
pub struct SamplerHandle {
    shutdown_tx: watch::Sender<bool>,
    interval_tx: watch::Sender<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    latest_apps_tick: Arc<RwLock<Option<AppsTick>>>,
    latest_connections: Arc<RwLock<Vec<TrackedConnection>>>,
    latest_listening: Arc<RwLock<Vec<ListeningPortInfo>>>,
    exclude_loopback: Arc<AtomicBool>,
    window_visible: Arc<AtomicBool>,
    apps_scope: Arc<StdRwLock<Option<String>>>,
    scope_notify: Arc<Notify>,
    storage_writer: Option<Arc<StorageWriter>>,
    sampler_running: Arc<AtomicBool>,
    sock_diag_available: Arc<AtomicBool>,
    per_app_status: Arc<StdRwLock<PerAppStatus>>,
    started_at: Instant,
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

    /// Returns the latest computed [`AppsTick`], or a zeroed tick with current scope if none exists yet.
    pub async fn apps_snapshot(&self) -> AppsTick {
        self.latest_apps_tick
            .read()
            .await
            .clone()
            .unwrap_or_else(|| {
                let mut tick = AppsTick::zeroed();
                tick.interface = self.apps_scope();
                tick
            })
    }

    /// Returns the most recently sampled tracked TCP connections for the Connection Inspector.
    pub async fn connections_snapshot(&self) -> Vec<TrackedConnection> {
        self.latest_connections.read().await.clone()
    }

    /// Returns the most recently sampled listening TCP ports.
    pub async fn listening_snapshot(&self) -> Vec<ListeningPortInfo> {
        self.latest_listening.read().await.clone()
    }

    /// Controls whether loopback-only TCP sockets are excluded from per-app tracking.
    pub fn set_exclude_loopback(&self, exclude: bool) {
        self.exclude_loopback.store(exclude, Ordering::Relaxed);
    }

    /// Updates whether the main window is currently visible to gate frontend event emissions.
    pub fn set_window_visible(&self, visible: bool) {
        self.window_visible.store(visible, Ordering::Release);
    }

    /// Returns `true` when the main window is marked visible.
    pub fn is_window_visible(&self) -> bool {
        self.window_visible.load(Ordering::Acquire)
    }

    /// Sets the active per-app interface scope (`None` for all interfaces) and triggers immediate re-projection.
    pub fn set_apps_scope(&self, scope: Option<String>) {
        let normalized = scope.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        if let Ok(mut guard) = self.apps_scope.write() {
            *guard = normalized;
        }
        self.scope_notify.notify_one();
    }

    /// Returns the active per-app interface scope (`None` for all interfaces).
    pub fn apps_scope(&self) -> Option<String> {
        self.apps_scope.read().ok().and_then(|guard| guard.clone())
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

    /// Returns whether the background interface sampler loop is currently running.
    pub fn is_running(&self) -> bool {
        self.sampler_running.load(Ordering::Acquire)
    }

    /// Returns whether `NETLINK_SOCK_DIAG` per-app collection is currently available.
    pub fn sock_diag_available(&self) -> bool {
        self.sock_diag_available.load(Ordering::Acquire)
    }

    /// Returns the current per-app collector status.
    pub fn per_app_status(&self) -> PerAppStatus {
        self.per_app_status
            .read()
            .map(|guard| *guard)
            .unwrap_or(PerAppStatus::Unavailable)
    }

    /// Returns seconds elapsed since the sampler was started.
    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Signals the background sampler task to stop and flushes pending usage deltas.
    pub fn shutdown(&self) {
        self.sampler_running.store(false, Ordering::Release);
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
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    app: AppHandle,
    initial_interval_ms: u64,
    initial_exclude_loopback: bool,
    initial_window_visible: bool,
    storage_writer: Option<Arc<StorageWriter>>,
    warnings: Arc<WarningState>,
    desktop_index: Arc<DesktopIndexStore>,
    alert_manager: Option<Arc<AlertManager>>,
) -> SamplerHandle {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (interval_tx, interval_rx) = watch::channel(clamp_interval_ms(initial_interval_ms));
    let latest_tick = Arc::new(RwLock::new(None));
    let latest_apps_tick = Arc::new(RwLock::new(None));
    let latest_connections = Arc::new(RwLock::new(Vec::new()));
    let latest_listening = Arc::new(RwLock::new(Vec::new()));
    let exclude_loopback = Arc::new(AtomicBool::new(initial_exclude_loopback));
    let window_visible = Arc::new(AtomicBool::new(initial_window_visible));
    let apps_scope = Arc::new(StdRwLock::new(None));
    let scope_notify = Arc::new(Notify::new());
    let sampler_running = Arc::new(AtomicBool::new(true));
    let sock_diag_available = Arc::new(AtomicBool::new(false));
    let per_app_status = Arc::new(StdRwLock::new(PerAppStatus::Initializing));

    let loop_latest = Arc::clone(&latest_tick);
    let loop_writer = storage_writer.clone();
    let loop_running = Arc::clone(&sampler_running);
    let emit_app = app.clone();
    let net_visible = Arc::clone(&window_visible);
    let net_alerts = alert_manager.clone();
    let warn_app = app.clone();
    let warn_state = Arc::clone(&warnings);
    tauri::async_runtime::spawn(run_loop(
        shutdown_rx,
        interval_rx,
        loop_latest,
        loop_writer,
        loop_running,
        interfaces::read_interfaces,
        move |tick| {
            if let Some(alerts) = &net_alerts {
                alerts.evaluate_network_tick(tick);
            }
            if let Some(tray) = emit_app.try_state::<crate::tray::TrayController>() {
                tray.update_from_tick(&emit_app, tick);
            }
            if should_emit_to_frontend(net_visible.load(Ordering::Acquire)) {
                emit_app
                    .emit(NETWORK_TICK_EVENT, tick)
                    .map_err(|err| err.to_string())
            } else {
                Ok(())
            }
        },
        move |code, message| {
            emit_warning(&warn_app, &warn_state, code, message);
        },
    ));

    let apps_ctx = AppsLoopContext {
        shutdown_rx: shutdown_tx.subscribe(),
        interval_rx: interval_tx.subscribe(),
        latest_tick: Arc::clone(&latest_tick),
        latest_apps_tick: Arc::clone(&latest_apps_tick),
        latest_connections: Arc::clone(&latest_connections),
        latest_listening: Arc::clone(&latest_listening),
        exclude_loopback: Arc::clone(&exclude_loopback),
        apps_scope: Arc::clone(&apps_scope),
        scope_notify: Arc::clone(&scope_notify),
        sock_diag_available: Arc::clone(&sock_diag_available),
        per_app_status: Arc::clone(&per_app_status),
        storage_writer: storage_writer.clone(),
        desktop_index,
    };
    let apps_emit_app = app.clone();
    let apps_visible = Arc::clone(&window_visible);
    let apps_alerts = alert_manager;
    let apps_warn_app = app;
    tauri::async_runtime::spawn(run_apps_loop(
        apps_ctx,
        move |tick| {
            if let Some(alerts) = &apps_alerts {
                alerts.evaluate_apps_tick(tick);
            }
            if should_emit_to_frontend(apps_visible.load(Ordering::Acquire)) {
                apps_emit_app
                    .emit(NETWORK_APPS_EVENT, tick)
                    .map_err(|err| err.to_string())
            } else {
                Ok(())
            }
        },
        move |code, message| {
            emit_warning(&apps_warn_app, &warnings, code, message);
        },
    ));

    SamplerHandle {
        shutdown_tx,
        interval_tx,
        latest_tick,
        latest_apps_tick,
        latest_connections,
        latest_listening,
        exclude_loopback,
        window_visible,
        apps_scope,
        scope_notify,
        storage_writer,
        sampler_running,
        sock_diag_available,
        per_app_status,
        started_at: Instant::now(),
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
    let latest_apps_tick = Arc::new(RwLock::new(None));
    let latest_connections = Arc::new(RwLock::new(Vec::new()));
    let latest_listening = Arc::new(RwLock::new(Vec::new()));
    let exclude_loopback = Arc::new(AtomicBool::new(true));
    let window_visible = Arc::new(AtomicBool::new(true));
    let apps_scope = Arc::new(StdRwLock::new(None));
    let scope_notify = Arc::new(Notify::new());
    let sampler_running = Arc::new(AtomicBool::new(true));
    let sock_diag_available = Arc::new(AtomicBool::new(false));
    let per_app_status = Arc::new(StdRwLock::new(PerAppStatus::Initializing));

    let join = tokio::spawn(run_loop(
        shutdown_rx,
        interval_rx,
        Arc::clone(&latest_tick),
        storage_writer.clone(),
        Arc::clone(&sampler_running),
        read_fn,
        emit_fn,
        warn_fn,
    ));

    (
        SamplerHandle {
            shutdown_tx,
            interval_tx,
            latest_tick,
            latest_apps_tick,
            latest_connections,
            latest_listening,
            exclude_loopback,
            window_visible,
            apps_scope,
            scope_notify,
            storage_writer,
            sampler_running,
            sock_diag_available,
            per_app_status,
            started_at: Instant::now(),
        },
        join,
    )
}

#[allow(clippy::too_many_arguments)]
async fn run_loop<R, E, W>(
    mut shutdown_rx: watch::Receiver<bool>,
    mut interval_rx: watch::Receiver<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    storage_writer: Option<Arc<StorageWriter>>,
    sampler_running: Arc<AtomicBool>,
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

    sampler_running.store(false, Ordering::Release);
    tracing::info!("network sampler stopped");
}

struct AppsLoopContext {
    shutdown_rx: watch::Receiver<bool>,
    interval_rx: watch::Receiver<u64>,
    latest_tick: Arc<RwLock<Option<NetworkTick>>>,
    latest_apps_tick: Arc<RwLock<Option<AppsTick>>>,
    latest_connections: Arc<RwLock<Vec<TrackedConnection>>>,
    latest_listening: Arc<RwLock<Vec<ListeningPortInfo>>>,
    exclude_loopback: Arc<AtomicBool>,
    apps_scope: Arc<StdRwLock<Option<String>>>,
    scope_notify: Arc<Notify>,
    sock_diag_available: Arc<AtomicBool>,
    per_app_status: Arc<StdRwLock<PerAppStatus>>,
    storage_writer: Option<Arc<StorageWriter>>,
    desktop_index: Arc<DesktopIndexStore>,
}

struct PerAppCollector {
    sock_diag: SockDiag,
    resolver: ProcAppResolver,
    engine: PerAppEngine,
    ifaddrs: IfAddrMap,
    last_ifaddrs_refresh: Option<Instant>,
    last_iface_names: Vec<String>,
}

fn set_per_app_state(
    sock_diag_available: &AtomicBool,
    per_app_status: &StdRwLock<PerAppStatus>,
    available: bool,
    status: PerAppStatus,
) {
    sock_diag_available.store(available, Ordering::Release);
    if let Ok(mut guard) = per_app_status.write() {
        *guard = status;
    }
}

async fn run_apps_loop<E, W>(ctx: AppsLoopContext, mut emit_fn: E, mut warn_fn: W)
where
    E: FnMut(&AppsTick) -> Result<(), String> + Send,
    W: FnMut(&str, String) + Send,
{
    let AppsLoopContext {
        mut shutdown_rx,
        mut interval_rx,
        latest_tick,
        latest_apps_tick,
        latest_connections,
        latest_listening,
        exclude_loopback,
        apps_scope,
        scope_notify,
        sock_diag_available,
        per_app_status,
        storage_writer,
        desktop_index,
    } = ctx;
    let sock_diag = match tokio::task::spawn_blocking(SockDiag::new).await {
        Ok(Ok(sd)) => {
            set_per_app_state(
                &sock_diag_available,
                &per_app_status,
                true,
                PerAppStatus::Active,
            );
            sd
        }
        Ok(Err(err)) => {
            set_per_app_state(
                &sock_diag_available,
                &per_app_status,
                false,
                PerAppStatus::Unavailable,
            );
            tracing::warn!(error = %err, "sock_diag unavailable at startup; disabling per-app collection");
            warn_fn(
                "SOCK_DIAG_UNAVAILABLE",
                format!("Per-app bandwidth collection disabled: {err}"),
            );
            return;
        }
        Err(err) => {
            set_per_app_state(
                &sock_diag_available,
                &per_app_status,
                false,
                PerAppStatus::Unavailable,
            );
            tracing::warn!(error = %err, "sock_diag initialization task failed; disabling per-app collection");
            return;
        }
    };

    let mut collector = Some(Box::new(PerAppCollector {
        sock_diag,
        resolver: ProcAppResolver::with_desktop_index(desktop_index),
        engine: PerAppEngine::new(),
        ifaddrs: IfAddrMap::default(),
        last_ifaddrs_refresh: None,
        last_iface_names: Vec::new(),
    }));

    let mut period = Duration::from_millis(*interval_rx.borrow_and_update());
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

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
            _ = scope_notify.notified() => {
                let scope = apps_scope.read().ok().and_then(|g| g.clone());
                if let Some(state) = collector.as_mut()
                    && let Some(tick) = state.engine.set_scope(scope)
                {
                    {
                        let mut guard = latest_apps_tick.write().await;
                        *guard = Some(tick.clone());
                    }
                    if let Err(err) = emit_fn(&tick) {
                        tracing::warn!(error = %err, "failed to emit re-projected apps tick");
                    }
                }
            }
            _ = ticker.tick() => {
                let (iface_rates, iface_names) = {
                    let guard = latest_tick.read().await;
                    match guard.as_ref() {
                        Some(t) => (
                            InterfaceRates::from(t),
                            t.interfaces.iter().map(|i| i.name.clone()).collect::<Vec<_>>(),
                        ),
                        None => (InterfaceRates::default(), Vec::new()),
                    }
                };
                let exclude_lo = exclude_loopback.load(Ordering::Relaxed);
                let scope = apps_scope.read().ok().and_then(|g| g.clone());

                let Some(mut state) = collector.take() else {
                    break;
                };

                let blocking_res = tokio::task::spawn_blocking(move || {
                    let started = Instant::now();
                    let need_ifaddrs_refresh = state
                        .last_ifaddrs_refresh
                        .is_none_or(|t| t.elapsed() >= IFADDR_REFRESH_INTERVAL)
                        || state.last_iface_names != iface_names;
                    if need_ifaddrs_refresh {
                        match ifaddrs::read_ifaddrs() {
                            Ok(map) => {
                                state.ifaddrs = map;
                                state.last_ifaddrs_refresh = Some(Instant::now());
                                state.last_iface_names = iface_names;
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "failed to refresh interface address map");
                            }
                        }
                    }

                    state.engine.set_exclude_loopback(exclude_lo);
                    let _ = state.engine.set_scope(scope);
                    let max_gap = Some(period.saturating_mul(MAX_GAP_MULTIPLIER));
                    let res = match state.sock_diag.dump_tcp() {
                        Ok(sockets) => {
                            let raw_listening = state.sock_diag.take_listening();
                            let (mut tick, deltas, listening) =
                                state.engine.update_with_ifaddrs_and_listening(
                                    sockets,
                                    &raw_listening,
                                    &mut state.resolver,
                                    &state.ifaddrs,
                                    &iface_rates,
                                    Instant::now(),
                                    max_gap,
                                );
                            let elapsed_ms =
                                u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                            tick.stats.collection_ms = elapsed_ms;
                            state.engine.set_last_collection_ms(elapsed_ms);
                            let connections = state.engine.last_connections().to_vec();
                            Ok((tick, deltas, connections, listening))
                        }
                        Err(err) => Err(err),
                    };
                    (state, res)
                })
                .await;

                match blocking_res {
                    Ok((state, Ok((tick, deltas, connections, listening)))) => {
                        collector = Some(state);
                        if let Some(writer) = &storage_writer {
                            writer.record_apps(storage::current_utc_secs(), deltas);
                        }
                        {
                            let mut guard = latest_apps_tick.write().await;
                            *guard = Some(tick.clone());
                        }
                        {
                            let mut guard = latest_connections.write().await;
                            *guard = connections;
                        }
                        {
                            let mut guard = latest_listening.write().await;
                            *guard = listening;
                        }
                        log_apps_tick_debug(&tick);
                        if let Err(err) = emit_fn(&tick) {
                            tracing::warn!(error = %err, "failed to emit apps tick");
                        }
                    }
                    Ok((
                        state,
                        Err(err @ (SockDiagError::Transient(_) | SockDiagError::MalformedData(_))),
                    )) => {
                        collector = Some(state);
                        tracing::warn!(error = %err, "transient sock_diag error; skipping apps tick");
                    }
                    Ok((
                        _state,
                        Err(
                            err @ (SockDiagError::UnsupportedKernel(_)
                            | SockDiagError::PermissionOrSocket(_)),
                        ),
                    )) => {
                        tracing::warn!(error = %err, "permanent sock_diag error; disabling per-app collection");
                        set_per_app_state(
                            &sock_diag_available,
                            &per_app_status,
                            false,
                            PerAppStatus::Unavailable,
                        );
                        warn_fn(
                            "SOCK_DIAG_UNAVAILABLE",
                            format!("Per-app bandwidth collection disabled: {err}"),
                        );
                        break;
                    }
                    Err(err) => {
                        set_per_app_state(
                            &sock_diag_available,
                            &per_app_status,
                            false,
                            PerAppStatus::Unavailable,
                        );
                        tracing::warn!(error = %err, "per-app collector blocking task failed; stopping per-app collection");
                        break;
                    }
                }
            }
        }
    }

    tracing::info!("per-app sampler stopped");
}

fn log_apps_tick_debug(tick: &AppsTick) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let top: Vec<String> = tick
        .apps
        .iter()
        .take(5)
        .map(|app| {
            format!(
                "{}(rx={:.0}B/s tx={:.0}B/s sess_rx={} sess_tx={} conns={})",
                app.name,
                app.rx_bytes_per_sec,
                app.tx_bytes_per_sec,
                app.session_rx,
                app.session_tx,
                app.connection_count
            )
        })
        .collect();
    tracing::debug!(
        apps_count = tick.apps.len(),
        sockets_seen = tick.stats.sockets_seen,
        sockets_attributed = tick.stats.sockets_attributed,
        collection_ms = tick.stats.collection_ms,
        other_rx_bps = tick.other.rx_bytes_per_sec,
        other_tx_bps = tick.other.tx_bytes_per_sec,
        top_apps = %top.join(", "),
        "network://apps tick"
    );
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

    #[test]
    fn visibility_gating_only_emits_when_window_is_visible() {
        assert!(should_emit_to_frontend(true));
        assert!(!should_emit_to_frontend(false));
    }
}
