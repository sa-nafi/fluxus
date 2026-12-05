use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::app_identity::{AppIdentity, AppIdentityResolver, DesktopIndexStore, FallbackIdentity};
use crate::ifaddrs::IfAddrMap;
use crate::models::{
    AggregateSample, AppSample, AppsTick, CollectionStats, ListeningPortInfo, NetworkTick,
    OtherTraffic,
};
use crate::procmap::{PidKey, ProcMap};
use crate::services;
use crate::sockdiag::{Family, ListeningSocket, SocketStat, is_loopback};

const INET_DIAG_NOCOOKIE: u64 = u64::MAX;
const DEFAULT_MAX_APPS: usize = 100;
const DEFAULT_MAX_SESSION_APPS: usize = 2_000;

/// Per-tick byte delta computed for a single application or UID fallback group.
///
/// Kept for per-app persistence in sub-phase 2.4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDelta {
    /// Application identifier (`exe_path`, `"script:<path>"`, `"comm:<name>"`, or `"uid:<n>"`).
    pub app_id: String,
    /// Owning interface name derived from socket local address, or `"unknown"`.
    pub interface: String,
    /// Human-readable display name.
    pub name: String,
    /// Canonical executable path when process attribution succeeded.
    pub exe_path: Option<String>,
    /// Received payload byte delta during this sampling interval.
    pub rx_delta: u64,
    /// Transmitted acknowledged payload byte delta during this sampling interval.
    pub tx_delta: u64,
}

/// Per-tick throughput rates across the non-loopback aggregate and individual interfaces.
#[derive(Debug, Clone, Default)]
pub struct InterfaceRates {
    /// Aggregate throughput across non-loopback interfaces (used when scope is `None`).
    pub aggregate: AggregateSample,
    /// Per-interface `(rx_bytes_per_sec, tx_bytes_per_sec)` rates keyed by interface name.
    pub by_interface: HashMap<String, (f64, f64)>,
}

impl From<AggregateSample> for InterfaceRates {
    fn from(aggregate: AggregateSample) -> Self {
        Self {
            aggregate,
            by_interface: HashMap::new(),
        }
    }
}

impl From<&NetworkTick> for InterfaceRates {
    fn from(tick: &NetworkTick) -> Self {
        let mut by_interface = HashMap::with_capacity(tick.interfaces.len());
        for iface in &tick.interfaces {
            by_interface.insert(
                iface.name.clone(),
                (iface.rx_bytes_per_sec, iface.tx_bytes_per_sec),
            );
        }
        Self {
            aggregate: tick.total.clone(),
            by_interface,
        }
    }
}

/// Configuration for [`PerAppEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerAppConfig {
    /// Whether loopback-only sockets (`127.0.0.0/8`, `::1`, `::ffff:127.x`) are excluded.
    pub exclude_loopback: bool,
    /// Maximum number of apps retained in each emitted tick before applying the stable-session cutoff (`100`).
    pub max_apps: usize,
    /// Soft cap on session-retained apps (excess vanished apps with lowest totals are evicted).
    pub max_session_apps: usize,
}

impl Default for PerAppConfig {
    fn default() -> Self {
        Self {
            exclude_loopback: true,
            max_apps: DEFAULT_MAX_APPS,
            max_session_apps: DEFAULT_MAX_SESSION_APPS,
        }
    }
}

/// Abstraction over socket inode-to-PID and process/UID identity resolution.
///
/// Decouples [`PerAppEngine`] from filesystem I/O so unit tests can pass an in-memory
/// fake resolver.
pub trait SocketResolver {
    /// Maps live socket inodes to their owning [`PidKey`]s.
    fn resolve_inodes(&mut self, inodes: &HashSet<u32>) -> HashMap<u32, PidKey>;

    /// Resolves a live process [`PidKey`] to an [`AppIdentity`].
    fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity>;

    /// Evicts cached process identities not present in `live_pids`.
    fn retain_pids(&mut self, live_pids: &HashSet<PidKey>);

    /// Resolves an unattributable socket `uid` to a [`FallbackIdentity`].
    fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity;
}

/// Production [`SocketResolver`] combining [`ProcMap`] and [`AppIdentityResolver`].
#[derive(Debug, Default)]
pub struct ProcAppResolver {
    /// Socket inode -> `(pid, start_time)` scanner/cache.
    pub proc_map: ProcMap,
    /// Process identity and `/etc/passwd` UID fallback resolver.
    pub identity: AppIdentityResolver,
}

impl ProcAppResolver {
    /// Creates a [`ProcAppResolver`] backed by `/proc` and `/etc/passwd`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`ProcAppResolver`] sharing an existing [`DesktopIndexStore`].
    pub fn with_desktop_index(desktop_index: std::sync::Arc<DesktopIndexStore>) -> Self {
        Self {
            proc_map: ProcMap::new(),
            identity: AppIdentityResolver::with_desktop_index(desktop_index),
        }
    }
}

impl SocketResolver for ProcAppResolver {
    fn resolve_inodes(&mut self, inodes: &HashSet<u32>) -> HashMap<u32, PidKey> {
        self.proc_map.resolve(inodes)
    }

    fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
        self.identity.resolve_pid(key)
    }

    fn retain_pids(&mut self, live_pids: &HashSet<PidKey>) {
        self.identity.retain_pids(live_pids);
    }

    fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity {
        self.identity.resolve_uid(uid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SocketKey {
    Cookie(u64),
    Inode(u32),
}

impl SocketKey {
    fn from_stat(stat: &SocketStat) -> Option<Self> {
        // Identify sockets by kernel cookie first (ports are reused); fall back to inode
        // only when INET_DIAG_NOCOOKIE (u64::MAX) is returned.
        if stat.cookie != INET_DIAG_NOCOOKIE {
            Some(Self::Cookie(stat.cookie))
        } else if stat.inode != 0 {
            Some(Self::Inode(stat.inode))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SocketCounters {
    rx_bytes: u64,
    tx_bytes: u64,
    session_rx: u64,
    session_tx: u64,
    first_seen: Instant,
}

/// Live per-socket snapshot retained in memory for the on-demand Connection Inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackedConnection {
    /// Stable kernel socket cookie (or fallback inode key).
    pub cookie: String,
    /// Owning application identifier.
    pub app_id: String,
    /// Owning application display name.
    pub app_name: String,
    /// IP family (`"ipv4"` or `"ipv6"`).
    pub family: &'static str,
    /// TCP state label (e.g. `"ESTABLISHED"`).
    pub state: &'static str,
    /// Local IP address.
    pub local_addr: IpAddr,
    /// Local TCP port.
    pub local_port: u16,
    /// Remote peer IP address.
    pub remote_addr: IpAddr,
    /// Remote peer TCP port.
    pub remote_port: u16,
    /// Current receive rate in bytes per second.
    pub rx_bytes_per_sec: f64,
    /// Current transmit rate in bytes per second.
    pub tx_bytes_per_sec: f64,
    /// Cumulative received bytes since first seen by Fluxus.
    pub rx_bytes: u64,
    /// Cumulative transmitted bytes since first seen by Fluxus.
    pub tx_bytes: u64,
    /// Seconds elapsed since Fluxus first observed this socket.
    pub age_secs: u64,
}

#[derive(Debug, Clone)]
struct AppSessionState {
    name: String,
    exe_path: Option<String>,
    attributed: bool,
    total_rx: u64,
    total_tx: u64,
    by_interface: HashMap<String, (u64, u64)>,
}

#[derive(Debug, Clone)]
struct TickAppIfaceAccum {
    name: String,
    exe_path: Option<String>,
    attributed: bool,
    rx_delta: u64,
    tx_delta: u64,
    connection_count: u32,
    attributed_sockets: u32,
    pids: BTreeSet<u32>,
}

#[derive(Debug, Clone)]
struct LastTickProjection {
    timestamp_ms: u64,
    elapsed_secs: f64,
    is_baseline_tick: bool,
    rates: InterfaceRates,
    collection_ms: u64,
    by_app_iface: HashMap<(String, String), TickAppIfaceAccum>,
}

enum ResolvedGroup {
    Process(AppIdentity),
    Fallback(FallbackIdentity),
}

impl ResolvedGroup {
    fn into_parts(self) -> (String, String, Option<String>, bool) {
        match self {
            Self::Process(identity) => (
                identity.app_id,
                identity.name,
                identity
                    .exe_path
                    .map(|path| path.to_string_lossy().into_owned()),
                true,
            ),
            Self::Fallback(fallback) => (fallback.app_id, fallback.name, None, fallback.attributed),
        }
    }
}

/// Pure, zero-I/O per-application TCP bandwidth aggregator.
#[derive(Debug, Default)]
pub struct PerAppEngine {
    config: PerAppConfig,
    scope: Option<String>,
    previous_sockets: HashMap<SocketKey, SocketCounters>,
    apps: HashMap<String, AppSessionState>,
    last_tick: Option<Instant>,
    last_projection: Option<LastTickProjection>,
    last_connections: Vec<TrackedConnection>,
}

impl PerAppEngine {
    /// Creates a [`PerAppEngine`] with default configuration (`exclude_loopback: true`, `max_apps: 100`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`PerAppEngine`] with explicit [`PerAppConfig`].
    pub fn with_config(config: PerAppConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// Returns the active engine configuration.
    pub fn config(&self) -> PerAppConfig {
        self.config
    }

    /// Returns the active interface scope (`None` for all non-loopback interfaces).
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    /// Switches the active interface scope without resetting session totals.
    ///
    /// When a previous tick snapshot is cached, returns an immediately re-projected [`AppsTick`]
    /// for the new scope with `collection_ms` preserved.
    pub fn set_scope(&mut self, scope: Option<String>) -> Option<AppsTick> {
        self.scope = scope.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        self.last_projection.as_ref().map(|proj| {
            project_tick(
                &self.apps,
                self.scope.as_deref(),
                self.config.max_apps,
                proj,
            )
        })
    }

    /// Updates the `collection_ms` field on the cached projection after timing the latest tick.
    pub fn set_last_collection_ms(&mut self, collection_ms: u64) {
        if let Some(proj) = &mut self.last_projection {
            proj.collection_ms = collection_ms;
        }
    }

    /// Returns the most recent tracked connections sorted by total rate desc, then total bytes desc.
    pub fn last_connections(&self) -> &[TrackedConnection] {
        &self.last_connections
    }

    /// Updates whether loopback-only TCP sockets are excluded.
    pub fn set_exclude_loopback(&mut self, exclude: bool) {
        self.config.exclude_loopback = exclude;
    }

    /// Returns whether loopback-only TCP sockets are currently excluded.
    pub fn exclude_loopback(&self) -> bool {
        self.config.exclude_loopback
    }

    /// Returns the number of live socket baselines currently retained in memory.
    pub fn tracked_socket_count(&self) -> usize {
        self.previous_sockets.len()
    }

    /// Returns the number of session apps currently retained in memory.
    pub fn session_app_count(&self) -> usize {
        self.apps.len()
    }

    /// Computes a host-wide per-app [`AppsTick`] and deltas without an address-to-interface map.
    ///
    /// Note on short-lived sockets: any socket cookie/inode absent from `sockets` is removed
    /// from internal tracking immediately, so payload bytes transferred between its previous
    /// poll and socket closure cannot be observed or attributed.
    pub fn update(
        &mut self,
        sockets: Vec<SocketStat>,
        resolver: &mut impl SocketResolver,
        iface_total: AggregateSample,
        now: Instant,
    ) -> (AppsTick, Vec<AppDelta>) {
        self.update_with_max_gap(sockets, resolver, iface_total, now, None)
    }

    /// Computes a host-wide per-app [`AppsTick`] and deltas with suspend/resume `max_gap` handling.
    pub fn update_with_max_gap(
        &mut self,
        sockets: Vec<SocketStat>,
        resolver: &mut impl SocketResolver,
        iface_total: AggregateSample,
        now: Instant,
        max_gap: Option<Duration>,
    ) -> (AppsTick, Vec<AppDelta>) {
        let ifaddrs = IfAddrMap::default();
        let rates = InterfaceRates::from(iface_total);
        self.update_with_ifaddrs(sockets, resolver, &ifaddrs, &rates, now, max_gap)
    }

    /// Computes a per-`(app, interface)` update using `ifaddrs` for local-address attribution
    /// and projects the emitted [`AppsTick`] for the active scope.
    pub fn update_with_ifaddrs(
        &mut self,
        sockets: Vec<SocketStat>,
        resolver: &mut impl SocketResolver,
        ifaddrs: &IfAddrMap,
        iface_rates: &InterfaceRates,
        now: Instant,
        max_gap: Option<Duration>,
    ) -> (AppsTick, Vec<AppDelta>) {
        let (tick, deltas, _) = self.update_with_ifaddrs_and_listening(
            sockets,
            &[],
            resolver,
            ifaddrs,
            iface_rates,
            now,
            max_gap,
        );
        (tick, deltas)
    }

    /// Computes a per-`(app, interface)` update and resolves `listening` sockets in a single
    /// `resolver.resolve_inodes` pass so active and listening inodes never evict each other.
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_ifaddrs_and_listening(
        &mut self,
        sockets: Vec<SocketStat>,
        listening: &[ListeningSocket],
        resolver: &mut impl SocketResolver,
        ifaddrs: &IfAddrMap,
        iface_rates: &InterfaceRates,
        now: Instant,
        max_gap: Option<Duration>,
    ) -> (AppsTick, Vec<AppDelta>, Vec<ListeningPortInfo>) {
        let elapsed = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev));
        let gap_exceeded = matches!((elapsed, max_gap), (Some(e), Some(limit)) if e > limit);
        if gap_exceeded {
            tracing::info!(
                elapsed_ms = elapsed.map(|d| d.as_millis()).unwrap_or(0),
                "per-app sampling gap exceeded threshold; re-baselining sockets to prevent spike"
            );
        }

        let elapsed_secs = if gap_exceeded {
            0.0
        } else {
            elapsed.map(|d| d.as_secs_f64()).unwrap_or(0.0)
        };
        let is_baseline_tick = self.last_tick.is_none() || gap_exceeded;

        let filtered: Vec<SocketStat> = sockets
            .into_iter()
            .filter(|stat| !(self.config.exclude_loopback && is_loopback(stat)))
            .collect();

        let mut inodes: HashSet<u32> = filtered
            .iter()
            .filter_map(|stat| (stat.inode != 0).then_some(stat.inode))
            .collect();
        for s in listening {
            if s.inode != 0 {
                inodes.insert(s.inode);
            }
        }
        let inode_to_pid = resolver.resolve_inodes(&inodes);
        let live_pids: HashSet<PidKey> = inode_to_pid.values().copied().collect();
        let listening_ports = resolve_listening_from_map(listening, &inode_to_pid, resolver);

        let mut next_previous = HashMap::with_capacity(filtered.len());
        let mut by_app_iface: HashMap<(String, String), TickAppIfaceAccum> = HashMap::new();
        let mut active_app_ids: HashSet<String> = HashSet::new();
        let mut connections = Vec::with_capacity(filtered.len());

        for (anon_idx, stat) in filtered.into_iter().enumerate() {
            let key = SocketKey::from_stat(&stat);
            if let Some(socket_key) = key
                && next_previous.contains_key(&socket_key)
            {
                // Ignore duplicate socket entries within the same netlink dump.
                continue;
            }

            let (rx_delta, tx_delta, session_rx, session_tx, first_seen) = match key {
                Some(socket_key) => {
                    let (rx_d, tx_d, s_rx, s_tx, seen_at) = if is_baseline_tick {
                        if let Some(prev) = self.previous_sockets.get(&socket_key) {
                            (0, 0, prev.session_rx, prev.session_tx, prev.first_seen)
                        } else {
                            (0, 0, 0, 0, now)
                        }
                    } else if let Some(prev) = self.previous_sockets.get(&socket_key) {
                        let rx_d = stat.bytes_received.saturating_sub(prev.rx_bytes);
                        let tx_d = stat.bytes_sent_acked.saturating_sub(prev.tx_bytes);
                        (
                            rx_d,
                            tx_d,
                            prev.session_rx.saturating_add(rx_d),
                            prev.session_tx.saturating_add(tx_d),
                            prev.first_seen,
                        )
                    } else {
                        // Socket born after polling started: attribute its full initial counters.
                        (
                            stat.bytes_received,
                            stat.bytes_sent_acked,
                            stat.bytes_received,
                            stat.bytes_sent_acked,
                            now,
                        )
                    };
                    next_previous.insert(
                        socket_key,
                        SocketCounters {
                            rx_bytes: stat.bytes_received,
                            tx_bytes: stat.bytes_sent_acked,
                            session_rx: s_rx,
                            session_tx: s_tx,
                            first_seen: seen_at,
                        },
                    );
                    (rx_d, tx_d, s_rx, s_tx, seen_at)
                }
                None => (0, 0, 0, 0, now),
            };

            let interface = ifaddrs.resolve_local(stat.local).to_string();

            let (resolved, resolved_pid) = if stat.inode != 0
                && let Some(&pid_key) = inode_to_pid.get(&stat.inode)
                && let Some(identity) = resolver.resolve_pid(pid_key)
            {
                (ResolvedGroup::Process(identity), Some(pid_key.pid))
            } else {
                (
                    ResolvedGroup::Fallback(resolver.resolve_uid(stat.uid)),
                    None,
                )
            };

            let (app_id, name, exe_path, attributed) = resolved.into_parts();
            active_app_ids.insert(app_id.clone());

            let (rx_rate, tx_rate) = if is_baseline_tick || elapsed_secs <= 0.0 {
                (0.0, 0.0)
            } else {
                (
                    rx_delta as f64 / elapsed_secs,
                    tx_delta as f64 / elapsed_secs,
                )
            };
            let cookie_str = match key {
                Some(SocketKey::Cookie(c)) => format!("{c:016x}"),
                Some(SocketKey::Inode(i)) => format!("inode:{i}"),
                None => format!("anon:{anon_idx}"),
            };
            connections.push(TrackedConnection {
                cookie: cookie_str,
                app_id: app_id.clone(),
                app_name: name.clone(),
                family: match stat.family {
                    Family::V4 => "ipv4",
                    Family::V6 => "ipv6",
                },
                state: stat.state.as_label(),
                local_addr: stat.local.ip(),
                local_port: stat.local.port(),
                remote_addr: stat.remote.ip(),
                remote_port: stat.remote.port(),
                rx_bytes_per_sec: rx_rate,
                tx_bytes_per_sec: tx_rate,
                rx_bytes: session_rx,
                tx_bytes: session_tx,
                age_secs: now.saturating_duration_since(first_seen).as_secs(),
            });

            by_app_iface
                .entry((app_id, interface))
                .and_modify(|entry| {
                    entry.rx_delta = entry.rx_delta.saturating_add(rx_delta);
                    entry.tx_delta = entry.tx_delta.saturating_add(tx_delta);
                    entry.connection_count = entry.connection_count.saturating_add(1);
                    if let Some(pid) = resolved_pid {
                        entry.attributed_sockets = entry.attributed_sockets.saturating_add(1);
                        entry.pids.insert(pid);
                    }
                    if attributed && !entry.attributed {
                        entry.attributed = true;
                        entry.name = name.clone();
                        entry.exe_path = exe_path.clone();
                    }
                })
                .or_insert_with(|| {
                    let mut pids = BTreeSet::new();
                    let attributed_sockets = if let Some(pid) = resolved_pid {
                        pids.insert(pid);
                        1
                    } else {
                        0
                    };
                    TickAppIfaceAccum {
                        name,
                        exe_path,
                        attributed,
                        rx_delta,
                        tx_delta,
                        connection_count: 1,
                        attributed_sockets,
                        pids,
                    }
                });
        }

        connections.sort_by(|a, b| {
            let rate_cmp = (b.rx_bytes_per_sec + b.tx_bytes_per_sec)
                .total_cmp(&(a.rx_bytes_per_sec + a.tx_bytes_per_sec));
            if rate_cmp != std::cmp::Ordering::Equal {
                return rate_cmp;
            }
            let bytes_cmp = (b.rx_bytes + b.tx_bytes).cmp(&(a.rx_bytes + a.tx_bytes));
            if bytes_cmp != std::cmp::Ordering::Equal {
                return bytes_cmp;
            }
            a.cookie.cmp(&b.cookie)
        });
        self.last_connections = connections;

        resolver.retain_pids(&live_pids);

        // Emit per-(app, interface) deltas and update per-interface + host-wide session totals.
        let mut deltas = Vec::new();
        for ((app_id, interface), accum) in &by_app_iface {
            if accum.rx_delta > 0 || accum.tx_delta > 0 {
                deltas.push(AppDelta {
                    app_id: app_id.clone(),
                    interface: interface.clone(),
                    name: accum.name.clone(),
                    exe_path: accum.exe_path.clone(),
                    rx_delta: accum.rx_delta,
                    tx_delta: accum.tx_delta,
                });
            }

            let session = self
                .apps
                .entry(app_id.clone())
                .and_modify(|session| {
                    session.name = accum.name.clone();
                    if accum.exe_path.is_some() {
                        session.exe_path = accum.exe_path.clone();
                    }
                    if accum.attributed {
                        session.attributed = true;
                    }
                    session.total_rx = session.total_rx.saturating_add(accum.rx_delta);
                    session.total_tx = session.total_tx.saturating_add(accum.tx_delta);
                })
                .or_insert_with(|| AppSessionState {
                    name: accum.name.clone(),
                    exe_path: accum.exe_path.clone(),
                    attributed: accum.attributed,
                    total_rx: accum.rx_delta,
                    total_tx: accum.tx_delta,
                    by_interface: HashMap::new(),
                });

            if accum.rx_delta > 0
                || accum.tx_delta > 0
                || session.by_interface.contains_key(interface)
            {
                session
                    .by_interface
                    .entry(interface.clone())
                    .and_modify(|totals| {
                        totals.0 = totals.0.saturating_add(accum.rx_delta);
                        totals.1 = totals.1.saturating_add(accum.tx_delta);
                    })
                    .or_insert((accum.rx_delta, accum.tx_delta));
            }
        }

        // Evict vanished inactive apps with smallest session totals if `self.apps` exceeds cap.
        if self.config.max_session_apps > 0 && self.apps.len() > self.config.max_session_apps {
            let excess = self.apps.len() - self.config.max_session_apps;
            let mut evictable: Vec<(u64, String)> = self
                .apps
                .iter()
                .filter(|(id, _)| !active_app_ids.contains(*id))
                .map(|(id, s)| (s.total_rx.saturating_add(s.total_tx), id.clone()))
                .collect();
            evictable.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, id) in evictable.into_iter().take(excess) {
                self.apps.remove(&id);
            }
        }

        let projection = LastTickProjection {
            timestamp_ms: current_timestamp_ms(),
            elapsed_secs,
            is_baseline_tick,
            rates: iface_rates.clone(),
            collection_ms: 0,
            by_app_iface,
        };

        let tick = project_tick(
            &self.apps,
            self.scope.as_deref(),
            self.config.max_apps,
            &projection,
        );

        self.previous_sockets = next_previous;
        self.last_tick = Some(now);
        self.last_projection = Some(projection);

        (tick, deltas, listening_ports)
    }
}

fn project_tick(
    apps: &HashMap<String, AppSessionState>,
    scope: Option<&str>,
    max_apps: usize,
    proj: &LastTickProjection,
) -> AppsTick {
    let mut active_by_app: HashMap<&str, (u64, u64, u32, BTreeSet<u32>)> = HashMap::new();
    let mut sockets_seen: u32 = 0;
    let mut sockets_attributed: u32 = 0;

    for ((app_id, iface), accum) in &proj.by_app_iface {
        if let Some(target) = scope
            && iface != target
        {
            continue;
        }
        sockets_seen = sockets_seen.saturating_add(accum.connection_count);
        sockets_attributed = sockets_attributed.saturating_add(accum.attributed_sockets);

        active_by_app
            .entry(app_id.as_str())
            .and_modify(|entry| {
                entry.0 = entry.0.saturating_add(accum.rx_delta);
                entry.1 = entry.1.saturating_add(accum.tx_delta);
                entry.2 = entry.2.saturating_add(accum.connection_count);
                entry.3.extend(accum.pids.iter().copied());
            })
            .or_insert_with(|| {
                (
                    accum.rx_delta,
                    accum.tx_delta,
                    accum.connection_count,
                    accum.pids.clone(),
                )
            });
    }

    let mut all_samples = Vec::with_capacity(apps.len());
    let mut sum_app_rx_rate = 0.0;
    let mut sum_app_tx_rate = 0.0;

    for (app_id, session) in apps {
        let (session_rx, session_tx, has_scope_history) = match scope {
            None => (session.total_rx, session.total_tx, true),
            Some(target) => match session.by_interface.get(target) {
                Some(&(rx, tx)) => (rx, tx, true),
                None => (0, 0, false),
            },
        };

        let active = active_by_app.get(app_id.as_str());
        if scope.is_some() && !has_scope_history && active.is_none() {
            continue;
        }

        let (rx_rate, tx_rate, connection_count, pids) = match active {
            Some((rx_delta, tx_delta, count, pid_set))
                if proj.elapsed_secs > 0.0 && !proj.is_baseline_tick =>
            {
                let rx_r = (*rx_delta as f64) / proj.elapsed_secs;
                let tx_r = (*tx_delta as f64) / proj.elapsed_secs;
                sum_app_rx_rate += rx_r;
                sum_app_tx_rate += tx_r;
                (rx_r, tx_r, *count, pid_set.iter().copied().collect())
            }
            Some((_, _, count, pid_set)) => (0.0, 0.0, *count, pid_set.iter().copied().collect()),
            None => (0.0, 0.0, 0, Vec::new()),
        };

        all_samples.push(AppSample {
            app_id: app_id.clone(),
            name: session.name.clone(),
            exe_path: session.exe_path.clone(),
            attributed: session.attributed,
            rx_bytes_per_sec: rx_rate,
            tx_bytes_per_sec: tx_rate,
            session_rx,
            session_tx,
            connection_count,
            pids,
        });
    }

    let (scope_rx_rate, scope_tx_rate) = match scope {
        None => (
            proj.rates.aggregate.rx_bytes_per_sec,
            proj.rates.aggregate.tx_bytes_per_sec,
        ),
        Some(target) => proj
            .rates
            .by_interface
            .get(target)
            .copied()
            .unwrap_or((0.0, 0.0)),
    };

    let other = OtherTraffic {
        rx_bytes_per_sec: (scope_rx_rate - sum_app_rx_rate).max(0.0),
        tx_bytes_per_sec: (scope_tx_rate - sum_app_tx_rate).max(0.0),
    };

    sort_and_cap_apps(&mut all_samples, max_apps);

    AppsTick {
        timestamp_ms: proj.timestamp_ms,
        interface: scope.map(ToString::to_string),
        apps: all_samples,
        other,
        stats: CollectionStats {
            sockets_seen,
            sockets_attributed,
            collection_ms: proj.collection_ms,
        },
    }
}

fn sort_and_cap_apps(apps: &mut Vec<AppSample>, max_apps: usize) {
    apps.sort_by(|a, b| {
        let rate_a = a.rx_bytes_per_sec + a.tx_bytes_per_sec;
        let rate_b = b.rx_bytes_per_sec + b.tx_bytes_per_sec;
        let sess_a = a.session_rx.saturating_add(a.session_tx);
        let sess_b = b.session_rx.saturating_add(b.session_tx);

        rate_b
            .total_cmp(&rate_a)
            .then_with(|| sess_b.cmp(&sess_a))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.app_id.cmp(&b.app_id))
    });

    if max_apps > 0 && apps.len() > max_apps {
        let cutoff_session = apps[max_apps - 1]
            .session_rx
            .saturating_add(apps[max_apps - 1].session_tx);
        let original = std::mem::take(apps);
        *apps = original
            .into_iter()
            .enumerate()
            .filter(|(idx, app)| {
                *idx < max_apps || app.session_rx.saturating_add(app.session_tx) > cutoff_session
            })
            .map(|(_, app)| app)
            .collect();
    } else if max_apps == 0 {
        apps.clear();
    }
}

/// Resolves a slice of kernel [`ListeningSocket`]s into lightweight [`ListeningPortInfo`] items.
pub fn resolve_listening_sockets<R: SocketResolver>(
    listening: &[ListeningSocket],
    resolver: &mut R,
) -> Vec<ListeningPortInfo> {
    let inodes: HashSet<u32> = listening
        .iter()
        .filter_map(|s| (s.inode != 0).then_some(s.inode))
        .collect();
    let inode_to_pid = resolver.resolve_inodes(&inodes);
    resolve_listening_from_map(listening, &inode_to_pid, resolver)
}

fn resolve_listening_from_map<R: SocketResolver>(
    listening: &[ListeningSocket],
    inode_to_pid: &HashMap<u32, PidKey>,
    resolver: &mut R,
) -> Vec<ListeningPortInfo> {
    let mut out: Vec<ListeningPortInfo> = listening
        .iter()
        .map(|s| {
            let resolved = if s.inode != 0
                && let Some(&pid_key) = inode_to_pid.get(&s.inode)
                && let Some(identity) = resolver.resolve_pid(pid_key)
            {
                ResolvedGroup::Process(identity)
            } else {
                ResolvedGroup::Fallback(resolver.resolve_uid(s.uid))
            };
            let (app_id, app_name, _, _) = resolved.into_parts();
            let port = s.local.port();
            ListeningPortInfo {
                app_id,
                app_name,
                family: match s.family {
                    Family::V4 => "ipv4".to_string(),
                    Family::V6 => "ipv6".to_string(),
                },
                local_addr: s.local.ip().to_string(),
                local_port: port,
                service_name: services::lookup_tcp_service(port),
            }
        })
        .collect();

    out.sort_by(|a, b| {
        a.local_port
            .cmp(&b.local_port)
            .then_with(|| a.app_name.cmp(&b.app_name))
    });
    out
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
    use crate::ifaddrs::UNKNOWN_INTERFACE;
    use crate::sockdiag::{Family, TcpState};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::path::PathBuf;
    use std::time::Duration;

    #[derive(Default)]
    struct FakeResolver {
        inodes: HashMap<u32, PidKey>,
        pids: HashMap<PidKey, AppIdentity>,
        uids: HashMap<u32, FallbackIdentity>,
        last_retained: Option<HashSet<PidKey>>,
    }

    impl FakeResolver {
        fn bind_app(&mut self, inode: u32, pid: u32, app_id: &str, name: &str) {
            let key = PidKey {
                pid,
                start_time: u64::from(pid) * 100,
            };
            self.inodes.insert(inode, key);
            self.pids.insert(
                key,
                AppIdentity {
                    app_id: app_id.to_string(),
                    name: name.to_string(),
                    exe_path: Some(PathBuf::from(app_id)),
                },
            );
        }
    }

    impl SocketResolver for FakeResolver {
        fn resolve_inodes(&mut self, requested: &HashSet<u32>) -> HashMap<u32, PidKey> {
            requested
                .iter()
                .filter_map(|ino| self.inodes.get(ino).map(|&pid| (*ino, pid)))
                .collect()
        }

        fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
            self.pids.get(&key).cloned()
        }

        fn retain_pids(&mut self, live_pids: &HashSet<PidKey>) {
            self.last_retained = Some(live_pids.clone());
        }

        fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity {
            self.uids
                .get(&uid)
                .cloned()
                .unwrap_or_else(|| FallbackIdentity {
                    app_id: format!("uid:{uid}"),
                    name: if uid == 0 {
                        "root (system)".to_string()
                    } else if uid < 1000 {
                        "system services".to_string()
                    } else {
                        format!("user {uid}")
                    },
                    attributed: false,
                })
        }
    }

    fn make_socket(cookie: u64, inode: u32, uid: u32, rx: u64, tx: u64) -> SocketStat {
        SocketStat {
            cookie,
            inode,
            uid,
            family: Family::V4,
            state: TcpState::Established,
            local: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)), 50000),
            remote: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
            bytes_sent_acked: tx,
            bytes_received: rx,
        }
    }

    fn make_loopback_v4(cookie: u64, inode: u32, rx: u64, tx: u64) -> SocketStat {
        SocketStat {
            cookie,
            inode,
            uid: 1000,
            family: Family::V4,
            state: TcpState::Established,
            local: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 40000),
            remote: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), 8080),
            bytes_sent_acked: tx,
            bytes_received: rx,
        }
    }

    fn make_loopback_v6(cookie: u64, inode: u32, rx: u64, tx: u64) -> SocketStat {
        SocketStat {
            cookie,
            inode,
            uid: 1000,
            family: Family::V6,
            state: TcpState::Established,
            local: SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 40001),
            remote: SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 8081),
            bytes_sent_acked: tx,
            bytes_received: rx,
        }
    }

    fn zero_iface() -> AggregateSample {
        AggregateSample {
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
            rx_total: 0,
            tx_total: 0,
        }
    }

    #[test]
    fn baseline_yields_zero_deltas_and_next_tick_yields_exact_increment() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");

        let t0 = Instant::now();
        let (tick0, deltas0) = engine.update(
            vec![make_socket(1, 10, 1000, 5_000, 2_000)],
            &mut resolver,
            zero_iface(),
            t0,
        );
        assert!(deltas0.is_empty());
        assert_eq!(tick0.apps.len(), 1);
        assert_eq!(tick0.apps[0].rx_bytes_per_sec, 0.0);
        assert_eq!(tick0.apps[0].tx_bytes_per_sec, 0.0);
        assert_eq!(tick0.apps[0].session_rx, 0);
        assert_eq!(tick0.apps[0].session_tx, 0);
        assert_eq!(tick0.apps[0].connection_count, 1);

        let t1 = t0 + Duration::from_secs(1);
        let iface = AggregateSample {
            rx_bytes_per_sec: 1_500.0,
            tx_bytes_per_sec: 600.0,
            rx_total: 10_000,
            tx_total: 5_000,
        };
        let (tick1, deltas1) = engine.update(
            vec![make_socket(1, 10, 1000, 6_200, 2_500)],
            &mut resolver,
            iface,
            t1,
        );

        assert_eq!(
            deltas1,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                interface: UNKNOWN_INTERFACE.to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 1_200,
                tx_delta: 500,
            }]
        );
        assert_eq!(tick1.apps[0].rx_bytes_per_sec, 1_200.0);
        assert_eq!(tick1.apps[0].tx_bytes_per_sec, 500.0);
        assert_eq!(tick1.apps[0].session_rx, 1_200);
        assert_eq!(tick1.apps[0].session_tx, 500);
        assert_eq!(tick1.other.rx_bytes_per_sec, 300.0);
        assert_eq!(tick1.other.tx_bytes_per_sec, 100.0);
        assert_eq!(tick1.stats.sockets_seen, 1);
        assert_eq!(tick1.stats.sockets_attributed, 1);
    }

    #[test]
    fn new_socket_mid_run_counts_fully_and_closed_socket_keeps_session_total() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");
        resolver.bind_app(20, 101, "/usr/bin/git", "git");

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(1, 10, 1000, 1_000, 500)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        // Tick 1: cookie 1 closed, cookie 2 appears fresh after polling started
        let t1 = t0 + Duration::from_secs(1);
        let (tick1, deltas1) = engine.update(
            vec![make_socket(2, 20, 1000, 3_000, 700)],
            &mut resolver,
            zero_iface(),
            t1,
        );

        assert_eq!(
            deltas1,
            vec![AppDelta {
                app_id: "/usr/bin/git".to_string(),
                interface: UNKNOWN_INTERFACE.to_string(),
                name: "git".to_string(),
                exe_path: Some("/usr/bin/git".to_string()),
                rx_delta: 3_000,
                tx_delta: 700,
            }]
        );

        let git = tick1
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/bin/git")
            .expect("git present");
        assert_eq!(git.rx_bytes_per_sec, 3_000.0);
        assert_eq!(git.tx_bytes_per_sec, 700.0);
        assert_eq!(git.session_rx, 3_000);
        assert_eq!(git.session_tx, 700);
        assert_eq!(git.connection_count, 1);

        let curl = tick1
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/bin/curl")
            .expect("curl preserved after closing socket");
        assert_eq!(curl.rx_bytes_per_sec, 0.0);
        assert_eq!(curl.tx_bytes_per_sec, 0.0);
        assert_eq!(curl.session_rx, 0);
        assert_eq!(curl.session_tx, 0);
        assert_eq!(curl.connection_count, 0);
    }

    #[test]
    fn counter_decrease_yields_zero_and_rebaselines() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(1, 10, 1000, 5_000, 3_000)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        let t1 = t0 + Duration::from_secs(1);
        let (tick1, deltas1) = engine.update(
            vec![make_socket(1, 10, 1000, 200, 100)],
            &mut resolver,
            zero_iface(),
            t1,
        );
        assert!(deltas1.is_empty());
        assert_eq!(tick1.apps[0].rx_bytes_per_sec, 0.0);
        assert_eq!(tick1.apps[0].tx_bytes_per_sec, 0.0);
        assert_eq!(tick1.apps[0].session_rx, 0);

        let t2 = t1 + Duration::from_secs(1);
        let (tick2, deltas2) = engine.update(
            vec![make_socket(1, 10, 1000, 1_000, 500)],
            &mut resolver,
            zero_iface(),
            t2,
        );
        assert_eq!(
            deltas2,
            vec![AppDelta {
                app_id: "/usr/bin/curl".to_string(),
                interface: UNKNOWN_INTERFACE.to_string(),
                name: "curl".to_string(),
                exe_path: Some("/usr/bin/curl".to_string()),
                rx_delta: 800,
                tx_delta: 400,
            }]
        );
        assert_eq!(tick2.apps[0].rx_bytes_per_sec, 800.0);
        assert_eq!(tick2.apps[0].tx_bytes_per_sec, 400.0);
        assert_eq!(tick2.apps[0].session_rx, 800);
        assert_eq!(tick2.apps[0].session_tx, 400);
    }

    #[test]
    fn aggregates_multiple_sockets_per_app_separates_apps_and_falls_back_to_uid() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/lib/firefox/firefox", "firefox");
        resolver.bind_app(11, 101, "/usr/lib/firefox/firefox", "firefox");
        resolver.bind_app(20, 200, "/usr/bin/ssh", "ssh");

        let t0 = Instant::now();
        engine.update(
            vec![
                make_socket(1, 10, 1000, 1_000, 200),
                make_socket(2, 11, 1000, 2_000, 300),
                make_socket(3, 20, 1000, 500, 500),
                // Inode 999 has no PID mapping -> UID fallback
                make_socket(4, 999, 0, 100, 50),
            ],
            &mut resolver,
            zero_iface(),
            t0,
        );

        let t1 = t0 + Duration::from_secs(1);
        let (tick1, _) = engine.update(
            vec![
                make_socket(1, 10, 1000, 1_600, 400),
                make_socket(2, 11, 1000, 3_400, 800),
                make_socket(3, 20, 1000, 900, 700),
                make_socket(4, 999, 0, 500, 150),
            ],
            &mut resolver,
            zero_iface(),
            t1,
        );

        assert_eq!(tick1.stats.sockets_seen, 4);
        assert_eq!(tick1.stats.sockets_attributed, 3);
        assert_eq!(tick1.apps.len(), 3);

        let firefox = tick1
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/lib/firefox/firefox")
            .expect("firefox");
        assert!(firefox.attributed);
        assert_eq!(firefox.connection_count, 2);
        assert_eq!(firefox.rx_bytes_per_sec, 2_000.0);
        assert_eq!(firefox.tx_bytes_per_sec, 700.0);
        assert_eq!(firefox.session_rx, 2_000);
        assert_eq!(firefox.session_tx, 700);

        let root_group = tick1
            .apps
            .iter()
            .find(|a| a.app_id == "uid:0")
            .expect("uid fallback");
        assert!(!root_group.attributed);
        assert_eq!(root_group.name, "root (system)");
        assert_eq!(root_group.rx_bytes_per_sec, 400.0);
        assert_eq!(root_group.tx_bytes_per_sec, 100.0);
    }

    #[test]
    fn loopback_sockets_excluded_by_default_and_included_when_disabled() {
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/redis", "redis");
        resolver.bind_app(11, 101, "/usr/bin/local", "local");

        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);

        let mut excluded_engine = PerAppEngine::new();
        assert!(excluded_engine.exclude_loopback());
        excluded_engine.update(
            vec![
                make_loopback_v4(1, 10, 1_000, 1_000),
                make_loopback_v6(2, 11, 2_000, 2_000),
            ],
            &mut resolver,
            zero_iface(),
            t0,
        );
        let (tick_excl, _) = excluded_engine.update(
            vec![
                make_loopback_v4(1, 10, 5_000, 5_000),
                make_loopback_v6(2, 11, 6_000, 6_000),
            ],
            &mut resolver,
            zero_iface(),
            t1,
        );
        assert!(tick_excl.apps.is_empty());
        assert_eq!(tick_excl.stats.sockets_seen, 0);

        let mut included_engine = PerAppEngine::with_config(PerAppConfig {
            exclude_loopback: false,
            max_apps: 100,
            ..PerAppConfig::default()
        });
        assert!(!included_engine.exclude_loopback());
        included_engine.update(
            vec![
                make_loopback_v4(1, 10, 1_000, 1_000),
                make_loopback_v6(2, 11, 2_000, 2_000),
            ],
            &mut resolver,
            zero_iface(),
            t0,
        );
        let (tick_incl, _) = included_engine.update(
            vec![
                make_loopback_v4(1, 10, 5_000, 5_000),
                make_loopback_v6(2, 11, 6_000, 6_000),
            ],
            &mut resolver,
            zero_iface(),
            t1,
        );
        assert_eq!(tick_incl.apps.len(), 2);
        assert_eq!(tick_incl.stats.sockets_seen, 2);
        assert_eq!(tick_incl.apps[0].rx_bytes_per_sec, 4_000.0);
    }

    #[test]
    fn other_clamps_at_zero_when_apps_exceed_iface_total() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(1, 10, 1000, 1_000, 500)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        let t1 = t0 + Duration::from_secs(1);
        let iface = AggregateSample {
            rx_bytes_per_sec: 1_000.0,
            tx_bytes_per_sec: 100.0,
            rx_total: 10_000,
            tx_total: 1_000,
        };
        let (tick1, _) = engine.update(
            vec![make_socket(1, 10, 1000, 5_000, 2_500)],
            &mut resolver,
            iface,
            t1,
        );

        assert_eq!(tick1.other.rx_bytes_per_sec, 0.0);
        assert_eq!(tick1.other.tx_bytes_per_sec, 0.0);
    }

    #[test]
    fn rates_divide_by_real_elapsed_time_over_two_second_gap() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(1, 10, 1000, 1_000, 200)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        let t1 = t0 + Duration::from_secs(2);
        let (tick1, _) = engine.update(
            vec![make_socket(1, 10, 1000, 5_000, 1_200)],
            &mut resolver,
            zero_iface(),
            t1,
        );

        assert_eq!(tick1.apps[0].rx_bytes_per_sec, 2_000.0);
        assert_eq!(tick1.apps[0].tx_bytes_per_sec, 500.0);
        assert_eq!(tick1.apps[0].session_rx, 4_000);
        assert_eq!(tick1.apps[0].session_tx, 1_000);
    }

    #[test]
    fn sorts_by_rate_then_session_then_name_and_applies_stable_cap() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();

        // Populate 104 apps:
        // - Heavy vanished app ("heavy-idle") gets 1,000,000 session bytes on tick 1, then 0 rate on tick 2.
        // - 102 active apps get steady 10 bytes/sec on tick 2 (session_total = 10), pushing heavy-idle beyond index 100.
        // - Another vanished app ("tiny-idle") gets only 2 session bytes on tick 1, then 0 rate on tick 2 (<= 100th entry's session total 10), so it must be dropped.
        // - Two tied-rate apps ("zeta" vs "alpha") check session + name tie-breaking.
        let heavy_inode = 1_000;
        let tiny_inode = 1_001;
        resolver.bind_app(heavy_inode, 500, "/usr/bin/heavy-idle", "heavy-idle");
        resolver.bind_app(tiny_inode, 501, "/usr/bin/tiny-idle", "tiny-idle");

        let mut sockets_t0 = vec![
            make_socket(9_000, heavy_inode, 1000, 0, 0),
            make_socket(9_001, tiny_inode, 1000, 0, 0),
        ];

        for i in 0..102_u32 {
            let inode = 2_000 + i;
            let name = match i {
                0 => "zeta".to_string(),
                1 => "alpha".to_string(),
                n => format!("worker-{n:03}"),
            };
            resolver.bind_app(inode, 600 + i, &format!("/usr/bin/{name}"), &name);
            sockets_t0.push(make_socket(u64::from(i + 1), inode, 1000, 0, 0));
        }

        let t0 = Instant::now();
        engine.update(sockets_t0, &mut resolver, zero_iface(), t0);

        // Tick 1: accumulate session bytes for heavy-idle, tiny-idle, and worker-004
        // (so worker-004 wins the equal-rate session tie-breaker against worker-003 on tick 2)
        let mut sockets_t1 = vec![
            make_socket(9_000, heavy_inode, 1000, 1_000_000, 0),
            make_socket(9_001, tiny_inode, 1000, 2, 0),
        ];
        for i in 0..102_u32 {
            let inode = 2_000 + i;
            let pre_bytes = if i == 4 { 500 } else { 0 };
            sockets_t1.push(make_socket(u64::from(i + 1), inode, 1000, pre_bytes, 0));
        }
        let t1 = t0 + Duration::from_secs(1);
        engine.update(sockets_t1, &mut resolver, zero_iface(), t1);

        // Tick 2: heavy-idle and tiny-idle drop to 0 rate; workers earn 10 bytes/sec each
        // (except worker-002 earns 20 bytes/sec, alpha & zeta earn 15 bytes/sec each)
        let mut sockets_t2 = vec![
            make_socket(9_000, heavy_inode, 1000, 1_000_000, 0),
            make_socket(9_001, tiny_inode, 1000, 2, 0),
        ];
        for i in 0..102_u32 {
            let inode = 2_000 + i;
            let pre_bytes = if i == 4 { 500 } else { 0 };
            let delta = match i {
                2 => 20,
                0 | 1 => 15,
                _ => 10,
            };
            sockets_t2.push(make_socket(
                u64::from(i + 1),
                inode,
                1000,
                pre_bytes + delta,
                0,
            ));
        }
        let t2 = t1 + Duration::from_secs(1);
        let (tick2, _) = engine.update(sockets_t2, &mut resolver, zero_iface(), t2);

        // Sort verification:
        // - Rate desc: worker-002 (20 B/s), then alpha/zeta (15 B/s), then 10 B/s workers
        // - Name asc tie-break (same rate 15, same session 15): alpha before zeta
        // - Session desc tie-break (same rate 10): worker-004 (session 510) before worker-003 (session 10)
        assert_eq!(tick2.apps[0].name, "worker-002");
        assert_eq!(tick2.apps[1].name, "alpha");
        assert_eq!(tick2.apps[2].name, "zeta");
        assert_eq!(tick2.apps[3].name, "worker-004");
        assert_eq!(tick2.apps[4].name, "worker-003");

        // Stable cap verification:
        // - Top 100 are the top 100 active workers (indices 0..100, 100th entry has session_rx = 10)
        // - worker-100 & worker-101 (rate 10, session 10 <= 10) and tiny-idle (rate 0, session 2 <= 10) are dropped
        // - heavy-idle (rate 0, session_rx = 1_000_000 > 10) is retained past index 100 -> 101 entries
        assert_eq!(tick2.apps.len(), 101);
        assert!(tick2.apps.iter().any(|a| a.name == "heavy-idle"));
        assert!(!tick2.apps.iter().any(|a| a.name == "tiny-idle"));
    }

    #[test]
    fn long_gap_exceeding_max_gap_rebaselines_without_spike() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");

        let t0 = Instant::now();
        engine.update_with_max_gap(
            vec![make_socket(1, 10, 1000, 1_000, 500)],
            &mut resolver,
            zero_iface(),
            t0,
            Some(Duration::from_secs(5)),
        );

        // Simulate 60s system suspend (> 5s limit) with large counter jump
        let t_resume = t0 + Duration::from_secs(60);
        let (tick_resume, deltas_resume) = engine.update_with_max_gap(
            vec![make_socket(1, 10, 1000, 500_000, 200_000)],
            &mut resolver,
            zero_iface(),
            t_resume,
            Some(Duration::from_secs(5)),
        );
        assert!(deltas_resume.is_empty());
        assert_eq!(tick_resume.apps[0].rx_bytes_per_sec, 0.0);
        assert_eq!(tick_resume.apps[0].tx_bytes_per_sec, 0.0);
        assert_eq!(tick_resume.apps[0].session_rx, 0);

        // Next 1s tick uses re-baselined counter cleanly
        let t_next = t_resume + Duration::from_secs(1);
        let (tick_next, deltas_next) = engine.update_with_max_gap(
            vec![make_socket(1, 10, 1000, 502_000, 200_500)],
            &mut resolver,
            zero_iface(),
            t_next,
            Some(Duration::from_secs(5)),
        );
        assert_eq!(deltas_next.len(), 1);
        assert_eq!(deltas_next[0].rx_delta, 2_000);
        assert_eq!(deltas_next[0].tx_delta, 500);
        assert_eq!(tick_next.apps[0].rx_bytes_per_sec, 2_000.0);
        assert_eq!(tick_next.apps[0].session_rx, 2_000);
    }

    #[test]
    fn cookie_change_on_reused_port_tracks_new_socket_cleanly() {
        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "curl");
        resolver.bind_app(11, 101, "/usr/bin/git", "git");

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(100, 10, 1000, 5_000, 1_000)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        // Socket cookie 100 closes; cookie 200 opens on the exact same port (50000 -> 443)
        let t1 = t0 + Duration::from_secs(1);
        let (tick1, _) = engine.update(
            vec![make_socket(200, 11, 1000, 1_200, 300)],
            &mut resolver,
            zero_iface(),
            t1,
        );

        let git = tick1
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/bin/git")
            .expect("new cookie on reused port should count full initial bytes");
        assert_eq!(git.rx_bytes_per_sec, 1_200.0);
        assert_eq!(git.tx_bytes_per_sec, 300.0);
        assert_eq!(git.session_rx, 1_200);
    }

    #[test]
    fn caps_vanished_session_apps_to_bound_memory() {
        let mut engine = PerAppEngine::with_config(PerAppConfig {
            exclude_loopback: true,
            max_apps: 100,
            max_session_apps: 3,
        });
        let mut resolver = FakeResolver::default();
        for i in 0..5_u32 {
            resolver.bind_app(
                100 + i,
                200 + i,
                &format!("/usr/bin/app{i}"),
                &format!("app{i}"),
            );
        }

        let t0 = Instant::now();
        engine.update(
            vec![make_socket(1, 100, 1000, 0, 0)],
            &mut resolver,
            zero_iface(),
            t0,
        );

        // Introduce 4 more short-lived apps with varying byte totals
        let t1 = t0 + Duration::from_secs(1);
        engine.update(
            vec![
                make_socket(2, 101, 1000, 100, 0),
                make_socket(3, 102, 1000, 500, 0),
                make_socket(4, 103, 1000, 50, 0),
                make_socket(5, 104, 1000, 200, 0),
            ],
            &mut resolver,
            zero_iface(),
            t1,
        );

        assert!(engine.session_app_count() <= 4);

        // On next tick only app4 is active; vanished entries are pruned to respect max_session_apps = 3
        let t2 = t1 + Duration::from_secs(1);
        engine.update(
            vec![make_socket(5, 104, 1000, 300, 0)],
            &mut resolver,
            zero_iface(),
            t2,
        );
        assert_eq!(engine.session_app_count(), 3);
    }

    fn make_socket_with_local(
        cookie: u64,
        inode: u32,
        local_ip: IpAddr,
        rx: u64,
        tx: u64,
    ) -> SocketStat {
        SocketStat {
            cookie,
            inode,
            uid: 1000,
            family: match local_ip {
                IpAddr::V4(_) => Family::V4,
                IpAddr::V6(_) => Family::V6,
            },
            state: TcpState::Established,
            local: SocketAddr::new(local_ip, 50000),
            remote: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
            bytes_sent_acked: tx,
            bytes_received: rx,
        }
    }

    #[test]
    fn splits_app_deltas_across_interfaces_maps_unknown_and_preserves_sessions_on_scope_switch() {
        use crate::ifaddrs::InterfaceAddress;

        let eth_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10));
        let wlan_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 20));
        let unmatched_ip = IpAddr::V4(Ipv4Addr::new(172, 16, 5, 5));

        let ifaddrs = IfAddrMap::from_entries([
            InterfaceAddress {
                interface: "eth0".to_string(),
                ip: eth_ip,
                scope_id: 0,
            },
            InterfaceAddress {
                interface: "wlan0".to_string(),
                ip: wlan_ip,
                scope_id: 0,
            },
        ]);

        let mut engine = PerAppEngine::new();
        let mut resolver = FakeResolver::default();
        resolver.bind_app(10, 100, "/usr/bin/curl", "Curl");
        resolver.bind_app(20, 200, "/usr/bin/git", "Git");

        let mut by_interface = HashMap::new();
        by_interface.insert("eth0".to_string(), (3_000.0, 1_000.0));
        by_interface.insert("wlan0".to_string(), (1_500.0, 200.0)); // smaller than git+curl tx/rx to test clamp
        let rates = InterfaceRates {
            aggregate: AggregateSample {
                rx_bytes_per_sec: 4_500.0,
                tx_bytes_per_sec: 1_200.0,
                rx_total: 100_000,
                tx_total: 20_000,
            },
            by_interface,
        };

        let t0 = Instant::now();
        engine.update_with_ifaddrs(
            vec![
                make_socket_with_local(1, 10, eth_ip, 1_000, 100),
                make_socket_with_local(2, 10, wlan_ip, 2_000, 200),
                make_socket_with_local(3, 20, unmatched_ip, 500, 50),
            ],
            &mut resolver,
            &ifaddrs,
            &rates,
            t0,
            None,
        );

        let t1 = t0 + Duration::from_secs(1);
        let (tick_all, mut deltas) = engine.update_with_ifaddrs(
            vec![
                make_socket_with_local(1, 10, eth_ip, 3_000, 600), // +2000/+500 on eth0
                make_socket_with_local(2, 10, wlan_ip, 4_000, 500), // +2000/+300 on wlan0
                make_socket_with_local(3, 20, unmatched_ip, 900, 150), // +400/+100 on unknown
            ],
            &mut resolver,
            &ifaddrs,
            &rates,
            t1,
            None,
        );

        deltas.sort_by(|a, b| {
            a.app_id
                .cmp(&b.app_id)
                .then_with(|| a.interface.cmp(&b.interface))
        });
        assert_eq!(deltas.len(), 3);
        assert_eq!(deltas[0].app_id, "/usr/bin/curl");
        assert_eq!(deltas[0].interface, "eth0");
        assert_eq!((deltas[0].rx_delta, deltas[0].tx_delta), (2_000, 500));

        assert_eq!(deltas[1].app_id, "/usr/bin/curl");
        assert_eq!(deltas[1].interface, "wlan0");
        assert_eq!((deltas[1].rx_delta, deltas[1].tx_delta), (2_000, 300));

        assert_eq!(deltas[2].app_id, "/usr/bin/git");
        assert_eq!(deltas[2].interface, UNKNOWN_INTERFACE);
        assert_eq!((deltas[2].rx_delta, deltas[2].tx_delta), (400, 100));

        // Host-wide view
        assert_eq!(tick_all.interface, None);
        let curl_all = tick_all
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/bin/curl")
            .expect("curl all");
        assert_eq!(curl_all.rx_bytes_per_sec, 4_000.0);
        assert_eq!(curl_all.tx_bytes_per_sec, 800.0);
        assert_eq!(curl_all.session_rx, 4_000);
        assert_eq!(curl_all.session_tx, 800);
        assert_eq!(tick_all.other.rx_bytes_per_sec, 100.0); // 4500 - (4000 + 400)
        assert_eq!(tick_all.other.tx_bytes_per_sec, 300.0); // 1200 - (800 + 100)

        // Switch scope to eth0 immediately without losing session totals
        let tick_eth = engine
            .set_scope(Some("eth0".to_string()))
            .expect("reproject eth0");
        assert_eq!(tick_eth.interface.as_deref(), Some("eth0"));
        assert_eq!(tick_eth.apps.len(), 1);
        assert_eq!(tick_eth.apps[0].rx_bytes_per_sec, 2_000.0);
        assert_eq!(tick_eth.apps[0].session_rx, 2_000);
        assert_eq!(tick_eth.other.rx_bytes_per_sec, 1_000.0); // 3000 - 2000
        assert_eq!(tick_eth.other.tx_bytes_per_sec, 500.0); // 1000 - 500

        // Switch scope to wlan0 -> other clamps at 0 when app rate (2000 rx, 300 tx) exceeds wlan0 iface rate (1500 rx, 200 tx)
        let tick_wlan = engine
            .set_scope(Some("wlan0".to_string()))
            .expect("reproject wlan0");
        assert_eq!(tick_wlan.interface.as_deref(), Some("wlan0"));
        assert_eq!(tick_wlan.apps.len(), 1);
        assert_eq!(tick_wlan.apps[0].rx_bytes_per_sec, 2_000.0);
        assert_eq!(tick_wlan.apps[0].session_rx, 2_000);
        assert_eq!(tick_wlan.other.rx_bytes_per_sec, 0.0);
        assert_eq!(tick_wlan.other.tx_bytes_per_sec, 0.0);

        // Switch back to All interfaces -> full session totals preserved!
        let tick_back_all = engine.set_scope(None).expect("reproject all");
        let curl_back = tick_back_all
            .apps
            .iter()
            .find(|a| a.app_id == "/usr/bin/curl")
            .expect("curl preserved");
        assert_eq!(curl_back.session_rx, 4_000);
        assert_eq!(curl_back.session_tx, 800);
    }

    #[test]
    fn listening_sockets_do_not_evict_active_inodes_from_rate_limited_procmap() {
        use std::net::SocketAddr;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct RateLimitedFakeResolver {
            map: HashMap<u32, PidKey>,
            cached: HashMap<u32, PidKey>,
            last_scan: Option<Instant>,
            now: Instant,
            calls: AtomicUsize,
        }

        impl SocketResolver for RateLimitedFakeResolver {
            fn resolve_inodes(&mut self, inodes: &HashSet<u32>) -> HashMap<u32, PidKey> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                self.cached.retain(|ino, _| inodes.contains(ino));
                let has_unknown = inodes.iter().any(|ino| !self.cached.contains_key(ino));
                let scan_allowed = self.last_scan.is_none_or(|t| {
                    self.now.saturating_duration_since(t) >= Duration::from_secs(2)
                });
                if has_unknown && scan_allowed {
                    for &ino in inodes {
                        if let Some(&pk) = self.map.get(&ino) {
                            self.cached.insert(ino, pk);
                        }
                    }
                    self.last_scan = Some(self.now);
                }
                inodes
                    .iter()
                    .filter_map(|ino| self.cached.get(ino).map(|&pk| (*ino, pk)))
                    .collect()
            }

            fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
                Some(AppIdentity {
                    app_id: format!("/usr/bin/app-{}", key.pid),
                    name: format!("App{}", key.pid),
                    exe_path: Some(std::path::PathBuf::from(format!(
                        "/usr/bin/app-{}",
                        key.pid
                    ))),
                })
            }

            fn retain_pids(&mut self, _live_pids: &HashSet<PidKey>) {}

            fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity {
                FallbackIdentity {
                    app_id: format!("uid:{uid}"),
                    name: format!("user-{uid}"),
                    attributed: false,
                }
            }
        }

        let t0 = Instant::now();
        let mut resolver = RateLimitedFakeResolver {
            map: HashMap::from([
                (
                    1001,
                    PidKey {
                        pid: 10,
                        start_time: 1,
                    },
                ),
                (
                    2002,
                    PidKey {
                        pid: 20,
                        start_time: 2,
                    },
                ),
            ]),
            cached: HashMap::new(),
            last_scan: None,
            now: t0,
            calls: AtomicUsize::new(0),
        };
        let mut engine = PerAppEngine::new();
        let ifaddrs = IfAddrMap::default();
        let rates = InterfaceRates::default();
        let listening = vec![ListeningSocket {
            inode: 2002,
            uid: 1000,
            family: Family::V4,
            local: SocketAddr::from(([0, 0, 0, 0], 8080)),
        }];
        let active = vec![SocketStat {
            cookie: 11,
            inode: 1001,
            uid: 1000,
            family: Family::V4,
            state: crate::sockdiag::TcpState::Established,
            local: SocketAddr::from(([192, 168, 1, 10], 50000)),
            remote: SocketAddr::from(([93, 184, 216, 34], 443)),
            bytes_sent_acked: 1_000,
            bytes_received: 2_000,
        }];

        let (tick1, _, ports1) = engine.update_with_ifaddrs_and_listening(
            active.clone(),
            &listening,
            &mut resolver,
            &ifaddrs,
            &rates,
            t0,
            None,
        );
        assert_eq!(resolver.calls.load(Ordering::Relaxed), 1);
        assert_eq!(ports1.len(), 1);
        assert_eq!(ports1[0].app_id, "/usr/bin/app-20");
        assert_eq!(tick1.apps.len(), 1);
        assert!(tick1.apps[0].attributed);
        assert_eq!(tick1.apps[0].app_id, "/usr/bin/app-10");

        // Next tick 1s later (< 2s cooldown) keeps active socket attributed!
        resolver.now = t0 + Duration::from_secs(1);
        let (tick2, _, _) = engine.update_with_ifaddrs_and_listening(
            active,
            &listening,
            &mut resolver,
            &ifaddrs,
            &rates,
            t0 + Duration::from_secs(1),
            None,
        );
        assert_eq!(tick2.apps.len(), 1);
        assert!(tick2.apps[0].attributed);
        assert_eq!(tick2.apps[0].app_id, "/usr/bin/app-10");
    }
}
