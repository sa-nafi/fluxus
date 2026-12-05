use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fluxus_lib::app_identity::{AppIdentity, FallbackIdentity};
use fluxus_lib::models::{AggregateSample, TotalUsage};
use fluxus_lib::per_app::{PerAppConfig, PerAppEngine, ProcAppResolver, SocketResolver};
use fluxus_lib::procmap::PidKey;
use fluxus_lib::sockdiag::{Family, SockDiag, SocketStat, TcpState};
use fluxus_lib::storage::{StorageWriter, UsageStorage};

#[derive(Default)]
struct ScriptedResolver {
    inodes: HashMap<u32, PidKey>,
    apps: HashMap<PidKey, AppIdentity>,
}

impl ScriptedResolver {
    fn register(&mut self, inode: u32, pid: u32, app_id: &str, name: &str) {
        let key = PidKey {
            pid,
            start_time: 10_000 + u64::from(pid),
        };
        self.inodes.insert(inode, key);
        self.apps.insert(
            key,
            AppIdentity {
                app_id: app_id.to_string(),
                name: name.to_string(),
                exe_path: Some(PathBuf::from(app_id)),
            },
        );
    }
}

impl SocketResolver for ScriptedResolver {
    fn resolve_inodes(&mut self, inodes: &HashSet<u32>) -> HashMap<u32, PidKey> {
        inodes
            .iter()
            .filter_map(|ino| self.inodes.get(ino).map(|&k| (*ino, k)))
            .collect()
    }

    fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
        self.apps.get(&key).cloned()
    }

    fn retain_pids(&mut self, _live_pids: &HashSet<PidKey>) {}

    fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity {
        FallbackIdentity {
            app_id: format!("uid:{uid}"),
            name: if uid == 0 {
                "root (system)".to_string()
            } else {
                format!("user {uid}")
            },
            attributed: false,
        }
    }
}

fn synthetic_socket(cookie: u64, inode: u32, uid: u32, rx: u64, tx: u64) -> SocketStat {
    SocketStat {
        cookie,
        inode,
        uid,
        family: Family::V4,
        state: TcpState::Established,
        local: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 41000),
        remote: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
        bytes_sent_acked: tx,
        bytes_received: rx,
    }
}

#[test]
fn per_app_engine_multi_tick_and_persistence() {
    let db = Arc::new(UsageStorage::open_in_memory().expect("open in-memory db"));
    let writer = StorageWriter::spawn(Arc::clone(&db)).expect("spawn storage writer");
    let mut engine = PerAppEngine::new();
    let mut resolver = ScriptedResolver::default();
    resolver.register(10, 1001, "/usr/bin/curl", "Curl");
    resolver.register(20, 1002, "/usr/lib/firefox/firefox", "Firefox");

    let mut now = Instant::now();
    let ts_base = 1_768_500_000_i64;

    // Tick 0: baseline (0 deltas)
    let (tick0, d0) = engine.update(
        vec![
            synthetic_socket(1, 10, 1000, 1_000, 200),
            synthetic_socket(2, 20, 1000, 5_000, 1_000),
        ],
        &mut resolver,
        AggregateSample {
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
            rx_total: 100_000,
            tx_total: 20_000,
        },
        now,
    );
    assert!(d0.is_empty());
    assert_eq!(tick0.apps.len(), 2);

    // Ticks 1..=4: steady increments + curl exits after tick 2
    for step in 1..=4_u64 {
        now += Duration::from_secs(1);
        let mut sockets = vec![synthetic_socket(
            2,
            20,
            1000,
            5_000 + 2_000 * step,
            1_000 + 500 * step,
        )];
        if step <= 2 {
            sockets.push(synthetic_socket(
                1,
                10,
                1000,
                1_000 + 4_000 * step,
                200 + 300 * step,
            ));
        }

        let (tick, deltas) = engine.update(
            sockets,
            &mut resolver,
            AggregateSample {
                rx_bytes_per_sec: if step <= 2 { 7_000.0 } else { 3_000.0 },
                tx_bytes_per_sec: if step <= 2 { 1_000.0 } else { 600.0 },
                rx_total: 100_000 + 7_000 * step,
                tx_total: 20_000 + 1_000 * step,
            },
            now,
        );
        writer.record_apps(ts_base + (step as i64), deltas);

        if step == 3 {
            let curl = tick
                .apps
                .iter()
                .find(|a| a.name == "Curl")
                .expect("vanished Curl keeps session totals");
            assert_eq!(curl.rx_bytes_per_sec, 0.0);
            assert_eq!(curl.connection_count, 0);
            assert_eq!(curl.session_rx, 8_000);
        }
    }

    writer.shutdown();

    let total = db
        .apps_range_total(0, (ts_base + 3_600) * 1_000, None)
        .expect("apps range total");
    assert_eq!(
        total,
        TotalUsage {
            rx_bytes: 16_000,
            tx_bytes: 2_600,
        }
    );

    let top = db
        .top_apps(0, (ts_base + 3_600) * 1_000, 10, None)
        .expect("top apps");
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].name, "Firefox");
    assert_eq!(top[0].rx_bytes, 8_000);
    assert_eq!(top[1].name, "Curl");
    assert_eq!(top[1].rx_bytes, 8_000);
}

#[test]
fn soak_1800_ticks_1000_churning_sockets_stays_bounded() {
    let mut engine = PerAppEngine::new();
    let mut resolver = ScriptedResolver::default();
    for app_idx in 0..2_500_u32 {
        resolver.register(
            10_000 + app_idx,
            50_000 + app_idx,
            &format!("/usr/bin/churn-app-{app_idx}"),
            &format!("churn-{app_idx}"),
        );
    }

    let mut now = Instant::now();
    for tick_idx in 0..1_800_u64 {
        now += Duration::from_secs(1);
        let base_cookie = tick_idx * 500;
        let mut sockets = Vec::with_capacity(1_000);
        for offset in 0..1_000_u64 {
            let cookie = base_cookie + offset + 1;
            let app_idx = ((cookie % 2_500) as u32) + 10_000;
            sockets.push(synthetic_socket(cookie, app_idx, 1000, 1_024, 256));
        }
        let (tick, _) = engine.update(
            sockets,
            &mut resolver,
            AggregateSample {
                rx_bytes_per_sec: 512_000.0,
                tx_bytes_per_sec: 128_000.0,
                rx_total: tick_idx * 512_000,
                tx_total: tick_idx * 128_000,
            },
            now,
        );
        assert!(tick.apps.len() <= 2_000);
        assert!(tick.other.rx_bytes_per_sec.is_finite());
        assert!(tick.other.tx_bytes_per_sec.is_finite());
    }

    assert!(engine.tracked_socket_count() <= 1_000);
    assert!(engine.session_app_count() <= 2_000);
}

fn raise_nofile_limit(target_fds: u64) {
    // SAFETY: Standard POSIX getrlimit/setrlimit call with initialized stack struct.
    unsafe {
        let mut rlim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) == 0 && rlim.rlim_cur < target_fds {
            rlim.rlim_cur = target_fds.min(rlim.rlim_max);
            let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &rlim);
        }
    }
}

fn read_self_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[test]
#[ignore = "benchmarks real kernel sock_diag + /proc resolution across 100, 1000, and 5000 sockets"]
fn bench_per_app_scaling() {
    raise_nofile_limit(16_384);

    let mut diag = SockDiag::new().expect("open NETLINK_SOCK_DIAG socket");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("listener addr");

    let mut clients = Vec::new();
    let mut servers = Vec::new();

    for target_pairs in [50_usize, 500_usize, 2_500_usize] {
        // Each client+server pair yields ~2 established TCP sockets on loopback (100, 1000, 5000).
        while clients.len() < target_pairs {
            let c = TcpStream::connect(addr).expect("connect synthetic loopback client");
            let (s, _) = listener.accept().expect("accept synthetic loopback server");
            clients.push(c);
            servers.push(s);
        }

        let t_dump_start = Instant::now();
        let sockets = diag.dump_tcp().expect("dump_tcp");
        let dump_elapsed = t_dump_start.elapsed();

        let inodes: HashSet<u32> = sockets
            .iter()
            .filter_map(|s| (s.inode != 0).then_some(s.inode))
            .collect();

        // Cold ProcMap scan
        let mut resolver = ProcAppResolver::new();
        let t_cold = Instant::now();
        let _ = resolver.proc_map.resolve(&inodes);
        let cold_resolve_elapsed = t_cold.elapsed();

        // Hot ProcMap cache lookup + full engine tick
        let mut engine = PerAppEngine::with_config(PerAppConfig {
            exclude_loopback: false,
            ..PerAppConfig::default()
        });
        let iface = AggregateSample {
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
            rx_total: 0,
            tx_total: 0,
        };
        // Prime baseline tick
        let t0 = Instant::now();
        engine.update(sockets.clone(), &mut resolver, iface.clone(), t0);

        let t_hot_start = Instant::now();
        let sockets_hot = diag.dump_tcp().expect("hot dump_tcp");
        let t_after_dump = Instant::now();
        let _ = engine.update(sockets_hot, &mut resolver, iface, t_after_dump);
        let total_hot_elapsed = t_hot_start.elapsed();
        let hot_resolve_and_engine = t_after_dump.elapsed();

        println!(
            "scale~={} sockets (dumped={}): dump={:?}, cold_proc_resolve={:?}, hot_resolve_plus_engine={:?}, total_hot_tick={:?}",
            target_pairs * 2,
            sockets.len(),
            dump_elapsed,
            cold_resolve_elapsed,
            hot_resolve_and_engine,
            total_hot_elapsed
        );
    }

    if let Some(rss_kib) = read_self_rss_kib() {
        println!("post_5000_sockets VmRSS={} KiB", rss_kib);
    }
}
