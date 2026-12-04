use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;

use crate::models::{AggregateSample, InterfaceSample, NetworkTick};

const PROC_NET_DEV_PATH: &str = "/proc/net/dev";
const SYS_CLASS_NET_DIR: &str = "/sys/class/net";
const MIN_PROC_NET_DEV_COLUMNS: usize = 16;
const TX_BYTES_COLUMN_INDEX: usize = 8;

/// Byte counters parsed from a single line of `/proc/net/dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcNetDevEntry {
    /// Interface name (e.g., `"eth0"`).
    pub name: String,
    /// Cumulative received bytes.
    pub rx_bytes: u64,
    /// Cumulative transmitted bytes.
    pub tx_bytes: u64,
}

/// Complete raw interface snapshot read from `/proc/net/dev` and `/sys/class/net`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawReading {
    /// Interface name (e.g., `"eth0"`).
    pub name: String,
    /// Cumulative received bytes.
    pub rx_bytes: u64,
    /// Cumulative transmitted bytes.
    pub tx_bytes: u64,
    /// Operational up state derived from sysfs.
    pub is_up: bool,
}

/// Per-interface byte deltas computed over a single sampling interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceDelta {
    /// Interface name (excludes `"lo"` when produced for storage).
    pub name: String,
    /// Received byte delta during this interval (0 on baseline or counter reset).
    pub rx_bytes: u64,
    /// Transmitted byte delta during this interval (0 on baseline or counter reset).
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct CounterSnapshot {
    rx_bytes: u64,
    tx_bytes: u64,
}

/// Stateful bandwidth rate calculator that derives bytes/sec from real elapsed time.
#[derive(Debug, Default)]
pub struct RateCalculator {
    previous: HashMap<String, CounterSnapshot>,
    last_tick: Option<Instant>,
}

impl RateCalculator {
    /// Creates a new `RateCalculator` with no baseline samples.
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes per-interface rates and non-loopback aggregate totals for `readings` at `now`.
    pub fn update(&mut self, readings: Vec<RawReading>, now: Instant) -> NetworkTick {
        self.update_with_deltas(readings, now).0
    }

    /// Computes a `NetworkTick` along with per-interface byte deltas for non-loopback interfaces.
    pub fn update_with_deltas(
        &mut self,
        readings: Vec<RawReading>,
        now: Instant,
    ) -> (NetworkTick, Vec<InterfaceDelta>) {
        self.update_with_max_gap(readings, now, None)
    }

    /// Computes a `NetworkTick` and deltas while re-baselining counters if the elapsed time
    /// since the previous tick exceeds `max_gap` (preventing spikes after system suspend/resume).
    pub fn update_with_max_gap(
        &mut self,
        readings: Vec<RawReading>,
        now: Instant,
        max_gap: Option<Duration>,
    ) -> (NetworkTick, Vec<InterfaceDelta>) {
        let elapsed = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev));
        let gap_exceeded = matches!((elapsed, max_gap), (Some(e), Some(limit)) if e > limit);

        if gap_exceeded {
            tracing::info!(
                elapsed_ms = elapsed.map(|d| d.as_millis()).unwrap_or(0),
                "sampling gap exceeded threshold; re-baselining counters to prevent spike"
            );
        }

        let elapsed_secs = if gap_exceeded {
            0.0
        } else {
            elapsed.map(|d| d.as_secs_f64()).unwrap_or(0.0)
        };

        let mut next_previous = HashMap::with_capacity(readings.len());
        let mut interfaces = Vec::with_capacity(readings.len());
        let mut deltas = Vec::with_capacity(readings.len());

        let mut total_rx_rate = 0.0;
        let mut total_tx_rate = 0.0;
        let mut total_rx_bytes: u64 = 0;
        let mut total_tx_bytes: u64 = 0;

        for reading in readings {
            let (rx_delta, tx_delta) = if gap_exceeded {
                (0, 0)
            } else {
                match self.previous.get(&reading.name) {
                    Some(prev) => (
                        compute_delta(reading.rx_bytes, prev.rx_bytes, &reading.name, "rx"),
                        compute_delta(reading.tx_bytes, prev.tx_bytes, &reading.name, "tx"),
                    ),
                    None => (0, 0),
                }
            };

            let (rx_rate, tx_rate) = if elapsed_secs > 0.0 {
                (
                    (rx_delta as f64) / elapsed_secs,
                    (tx_delta as f64) / elapsed_secs,
                )
            } else {
                (0.0, 0.0)
            };

            if reading.name != "lo" {
                total_rx_rate += rx_rate;
                total_tx_rate += tx_rate;
                total_rx_bytes = total_rx_bytes.saturating_add(reading.rx_bytes);
                total_tx_bytes = total_tx_bytes.saturating_add(reading.tx_bytes);
                if rx_delta > 0 || tx_delta > 0 {
                    deltas.push(InterfaceDelta {
                        name: reading.name.clone(),
                        rx_bytes: rx_delta,
                        tx_bytes: tx_delta,
                    });
                }
            }

            next_previous.insert(
                reading.name.clone(),
                CounterSnapshot {
                    rx_bytes: reading.rx_bytes,
                    tx_bytes: reading.tx_bytes,
                },
            );

            interfaces.push(InterfaceSample {
                name: reading.name,
                rx_bytes_per_sec: rx_rate,
                tx_bytes_per_sec: tx_rate,
                rx_total: reading.rx_bytes,
                tx_total: reading.tx_bytes,
                is_up: reading.is_up,
            });
        }

        interfaces.sort_by(|a, b| a.name.cmp(&b.name));
        self.previous = next_previous;
        self.last_tick = Some(now);

        let tick = NetworkTick {
            timestamp_ms: current_timestamp_ms(),
            interfaces,
            total: AggregateSample {
                rx_bytes_per_sec: total_rx_rate,
                tx_bytes_per_sec: total_tx_rate,
                rx_total: total_rx_bytes,
                tx_total: total_tx_bytes,
            },
        };

        (tick, deltas)
    }
}

/// Parses the contents of `/proc/net/dev` into per-interface byte counters.
///
/// Header lines and blank lines are ignored silently. Malformed data lines are
/// logged with `tracing::warn!` and skipped.
pub fn parse_proc_net_dev(content: &str) -> Vec<ProcNetDevEntry> {
    let mut entries = Vec::new();
    for (line_idx, raw_line) in content.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || is_proc_net_dev_header(trimmed) {
            continue;
        }
        if let Some(entry) = parse_proc_net_dev_line(trimmed, line_idx + 1) {
            entries.push(entry);
        }
    }
    entries
}

/// Determines whether `iface` is operationally up by inspecting `/sys/class/net/<iface>`.
pub fn read_interface_is_up(iface: &str) -> bool {
    read_interface_is_up_in(Path::new(SYS_CLASS_NET_DIR), iface)
}

/// Reads current interface counters from `/proc/net/dev` and operational states from `/sys/class/net`.
pub fn read_interfaces() -> anyhow::Result<Vec<RawReading>> {
    read_interfaces_from(Path::new(PROC_NET_DEV_PATH), Path::new(SYS_CLASS_NET_DIR))
}

fn read_interfaces_from(
    proc_net_dev_path: &Path,
    sys_net_dir: &Path,
) -> anyhow::Result<Vec<RawReading>> {
    let content = fs::read_to_string(proc_net_dev_path)
        .with_context(|| format!("failed to read {}", proc_net_dev_path.display()))?;
    let parsed = parse_proc_net_dev(&content);

    Ok(parsed
        .into_iter()
        .map(|entry| {
            let is_up = read_interface_is_up_in(sys_net_dir, &entry.name);
            RawReading {
                name: entry.name,
                rx_bytes: entry.rx_bytes,
                tx_bytes: entry.tx_bytes,
                is_up,
            }
        })
        .collect())
}

fn read_interface_is_up_in(sys_net_dir: &Path, iface: &str) -> bool {
    if iface.is_empty() || iface.contains('/') || iface == "." || iface == ".." {
        return false;
    }

    let iface_dir = sys_net_dir.join(iface);
    let Ok(operstate) = fs::read_to_string(iface_dir.join("operstate")) else {
        return false;
    };

    match operstate.trim() {
        "up" => true,
        "unknown" => has_carrier(&iface_dir),
        _ => false,
    }
}

fn has_carrier(iface_dir: &Path) -> bool {
    fs::read_to_string(iface_dir.join("carrier"))
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

fn is_proc_net_dev_header(trimmed_line: &str) -> bool {
    trimmed_line.starts_with("Inter-|")
        || (trimmed_line.starts_with("face") && trimmed_line.contains('|'))
}

fn parse_proc_net_dev_line(line: &str, line_num: usize) -> Option<ProcNetDevEntry> {
    let Some((raw_name, rest)) = line.split_once(':') else {
        tracing::warn!(line_num, line, "skipping /proc/net/dev line missing ':'");
        return None;
    };

    let name = raw_name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        tracing::warn!(
            line_num,
            line,
            "skipping /proc/net/dev line with invalid interface name"
        );
        return None;
    }

    let columns: Vec<&str> = rest.split_whitespace().collect();
    if columns.len() < MIN_PROC_NET_DEV_COLUMNS {
        tracing::warn!(
            line_num,
            iface = name,
            column_count = columns.len(),
            "skipping /proc/net/dev line with too few columns"
        );
        return None;
    }

    let Ok(rx_bytes) = columns[0].parse::<u64>() else {
        tracing::warn!(
            line_num,
            iface = name,
            value = columns[0],
            "skipping /proc/net/dev line with invalid rx_bytes"
        );
        return None;
    };

    let Ok(tx_bytes) = columns[TX_BYTES_COLUMN_INDEX].parse::<u64>() else {
        tracing::warn!(
            line_num,
            iface = name,
            value = columns[TX_BYTES_COLUMN_INDEX],
            "skipping /proc/net/dev line with invalid tx_bytes"
        );
        return None;
    };

    Some(ProcNetDevEntry {
        name: name.to_string(),
        rx_bytes,
        tx_bytes,
    })
}

fn compute_delta(current: u64, previous: u64, iface: &str, direction: &str) -> u64 {
    if current < previous {
        tracing::warn!(
            iface,
            direction,
            previous,
            current,
            "interface byte counter went backwards; resetting interval delta to 0"
        );
        return 0;
    }
    current - previous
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
    use std::path::PathBuf;
    use std::time::Duration;

    fn reading(name: &str, rx_bytes: u64, tx_bytes: u64, is_up: bool) -> RawReading {
        RawReading {
            name: name.to_string(),
            rx_bytes,
            tx_bytes,
            is_up,
        }
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time before epoch")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "fluxus_test_{}_{}_{}",
                label,
                std::process::id(),
                unique
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_realistic_proc_net_dev_fixture() {
        let fixture = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo:  123456    1000    0    0    0     0          0         0   654321    1000    0    0    0     0       0          0
wlp2s0: 9876543210  850000   1    2    0     0          0      1234 1234567890  420000    0    0    0     0       0          0
  eth0:42          1    0    0    0     0          0         0       84       2    0    0    0     0       0          0
";
        let entries = parse_proc_net_dev(fixture);
        assert_eq!(
            entries,
            vec![
                ProcNetDevEntry {
                    name: "lo".to_string(),
                    rx_bytes: 123_456,
                    tx_bytes: 654_321,
                },
                ProcNetDevEntry {
                    name: "wlp2s0".to_string(),
                    rx_bytes: 9_876_543_210,
                    tx_bytes: 1_234_567_890,
                },
                ProcNetDevEntry {
                    name: "eth0".to_string(),
                    rx_bytes: 42,
                    tx_bytes: 84,
                },
            ]
        );
    }

    #[test]
    fn skips_malformed_lines_without_failing() {
        let fixture = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
this line is total garbage without a colon
bad_cols: 100 200 300
bad_rx: not_a_num 1 0 0 0 0 0 0 200 1 0 0 0 0 0 0
bad_tx: 100 1 0 0 0 0 0 0 not_a_num 1 0 0 0 0 0 0
: 100 1 0 0 0 0 0 0 200 1 0 0 0 0 0 0
  eth0:     1000       1    0    0    0     0          0         0     2000       1    0    0    0     0       0          0
";
        let entries = parse_proc_net_dev(fixture);
        assert_eq!(
            entries,
            vec![ProcNetDevEntry {
                name: "eth0".to_string(),
                rx_bytes: 1000,
                tx_bytes: 2000,
            }]
        );
    }

    #[test]
    fn computes_rates_for_known_delta_and_elapsed_time() {
        let mut calc = RateCalculator::new();
        let t0 = Instant::now();

        let first = calc.update(vec![reading("eth0", 1_000, 2_000, true)], t0);
        assert_eq!(first.interfaces[0].rx_bytes_per_sec, 0.0);
        assert_eq!(first.interfaces[0].tx_bytes_per_sec, 0.0);
        assert_eq!(first.total.rx_bytes_per_sec, 0.0);
        assert_eq!(first.total.tx_bytes_per_sec, 0.0);

        let t1 = t0 + Duration::from_secs(2);
        let second = calc.update(vec![reading("eth0", 1_001_000, 502_000, true)], t1);
        assert_eq!(second.interfaces[0].rx_bytes_per_sec, 500_000.0);
        assert_eq!(second.interfaces[0].tx_bytes_per_sec, 250_000.0);
        assert_eq!(second.interfaces[0].rx_total, 1_001_000);
        assert_eq!(second.interfaces[0].tx_total, 502_000);
        assert_eq!(second.total.rx_bytes_per_sec, 500_000.0);
        assert_eq!(second.total.tx_bytes_per_sec, 250_000.0);
    }

    #[test]
    fn backwards_counter_yields_zero_and_recovers_next_tick() {
        let mut calc = RateCalculator::new();
        let t0 = Instant::now();

        calc.update(vec![reading("eth0", 10_000, 20_000, true)], t0);

        // Counter resets to lower value (e.g., interface reset or reboot)
        let t1 = t0 + Duration::from_secs(1);
        let reset_tick = calc.update(vec![reading("eth0", 500, 1_000, true)], t1);
        assert_eq!(reset_tick.interfaces[0].rx_bytes_per_sec, 0.0);
        assert_eq!(reset_tick.interfaces[0].tx_bytes_per_sec, 0.0);
        assert_eq!(reset_tick.interfaces[0].rx_total, 500);
        assert_eq!(reset_tick.interfaces[0].tx_total, 1_000);

        // Next tick computes delta against re-baselined values
        let t2 = t1 + Duration::from_secs(2);
        let recovered = calc.update(vec![reading("eth0", 2_500, 5_000, true)], t2);
        assert_eq!(recovered.interfaces[0].rx_bytes_per_sec, 1_000.0);
        assert_eq!(recovered.interfaces[0].tx_bytes_per_sec, 2_000.0);
    }

    #[test]
    fn excludes_lo_from_aggregate_but_keeps_in_interfaces() {
        let mut calc = RateCalculator::new();
        let t0 = Instant::now();

        calc.update(
            vec![
                reading("lo", 100, 100, true),
                reading("eth0", 1_000, 2_000, true),
                reading("wlan0", 3_000, 4_000, true),
            ],
            t0,
        );

        let t1 = t0 + Duration::from_secs(1);
        let tick = calc.update(
            vec![
                reading("lo", 50_100, 50_100, true),
                reading("eth0", 2_000, 5_000, true),
                reading("wlan0", 7_000, 6_000, true),
            ],
            t1,
        );

        assert_eq!(tick.interfaces.len(), 3);
        let lo = tick
            .interfaces
            .iter()
            .find(|iface| iface.name == "lo")
            .expect("lo should be present in interfaces");
        assert_eq!(lo.rx_bytes_per_sec, 50_000.0);
        assert_eq!(lo.tx_bytes_per_sec, 50_000.0);

        // Aggregate sums eth0 + wlan0 only (excluding lo)
        assert_eq!(tick.total.rx_bytes_per_sec, 5_000.0);
        assert_eq!(tick.total.tx_bytes_per_sec, 5_000.0);
        assert_eq!(tick.total.rx_total, 9_000);
        assert_eq!(tick.total.tx_total, 11_000);
    }

    #[test]
    fn handles_new_and_vanished_interfaces_and_sorts_by_name() {
        let mut calc = RateCalculator::new();
        let t0 = Instant::now();

        calc.update(
            vec![
                reading("wlan0", 1_000, 1_000, true),
                reading("eth0", 500, 500, true),
            ],
            t0,
        );

        // eth0 vanishes, tun0 appears mid-run
        let t1 = t0 + Duration::from_secs(1);
        let tick1 = calc.update(
            vec![
                reading("wlan0", 2_500, 2_000, true),
                reading("tun0", 9_000, 4_000, true),
            ],
            t1,
        );

        let names: Vec<&str> = tick1.interfaces.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["tun0", "wlan0"]);
        assert_eq!(tick1.interfaces[0].rx_bytes_per_sec, 0.0);
        assert_eq!(tick1.interfaces[0].tx_bytes_per_sec, 0.0);
        assert_eq!(tick1.interfaces[1].rx_bytes_per_sec, 1_500.0);
        assert_eq!(tick1.interfaces[1].tx_bytes_per_sec, 1_000.0);

        // tun0 now has a baseline on the following tick
        let t2 = t1 + Duration::from_secs(2);
        let tick2 = calc.update(
            vec![
                reading("wlan0", 2_500, 2_000, true),
                reading("tun0", 11_000, 6_000, true),
            ],
            t2,
        );
        assert_eq!(tick2.interfaces[0].rx_bytes_per_sec, 1_000.0);
        assert_eq!(tick2.interfaces[0].tx_bytes_per_sec, 1_000.0);
    }

    #[test]
    fn determines_is_up_from_operstate_and_carrier() {
        let temp = TempDirGuard::new("operstate");
        let sys_net = temp.path();

        for (iface, operstate, carrier) in [
            ("eth0", Some("up\n"), Some("1\n")),
            ("eth1", Some("down\n"), Some("0\n")),
            ("lo", Some("unknown\n"), Some("1\n")),
            ("tun0", Some("unknown\n"), Some("0\n")),
            ("tun1", Some("unknown\n"), None),
        ] {
            let dir = sys_net.join(iface);
            fs::create_dir_all(&dir).expect("create iface dir");
            if let Some(state) = operstate {
                fs::write(dir.join("operstate"), state).expect("write operstate");
            }
            if let Some(c) = carrier {
                fs::write(dir.join("carrier"), c).expect("write carrier");
            }
        }

        assert!(read_interface_is_up_in(sys_net, "eth0"));
        assert!(!read_interface_is_up_in(sys_net, "eth1"));
        assert!(read_interface_is_up_in(sys_net, "lo"));
        assert!(!read_interface_is_up_in(sys_net, "tun0"));
        assert!(!read_interface_is_up_in(sys_net, "tun1"));
        assert!(!read_interface_is_up_in(sys_net, "missing0"));
    }

    #[test]
    fn serializes_network_tick_as_camel_case_json() {
        let tick = NetworkTick {
            timestamp_ms: 1_700_000_000_000,
            interfaces: vec![InterfaceSample {
                name: "eth0".to_string(),
                rx_bytes_per_sec: 125.5,
                tx_bytes_per_sec: 64.0,
                rx_total: 1000,
                tx_total: 500,
                is_up: true,
            }],
            total: AggregateSample {
                rx_bytes_per_sec: 125.5,
                tx_bytes_per_sec: 64.0,
                rx_total: 1000,
                tx_total: 500,
            },
        };

        let json: serde_json::Value = serde_json::to_value(&tick).expect("serialize NetworkTick");
        assert_eq!(json["timestampMs"], 1_700_000_000_000u64);
        assert_eq!(json["interfaces"][0]["name"], "eth0");
        assert_eq!(json["interfaces"][0]["rxBytesPerSec"], 125.5);
        assert_eq!(json["interfaces"][0]["txBytesPerSec"], 64.0);
        assert_eq!(json["interfaces"][0]["rxTotal"], 1000);
        assert_eq!(json["interfaces"][0]["txTotal"], 500);
        assert_eq!(json["interfaces"][0]["isUp"], true);
        assert_eq!(json["total"]["rxBytesPerSec"], 125.5);
        assert_eq!(json["total"]["txBytesPerSec"], 64.0);
        assert_eq!(json["total"]["rxTotal"], 1000);
        assert_eq!(json["total"]["txTotal"], 500);
    }

    #[test]
    #[ignore = "prints real host network tick for manual sanity check"]
    fn print_real_host_tick() {
        let mut calc = RateCalculator::new();
        let initial = read_interfaces().expect("read initial /proc/net/dev");
        calc.update(initial, Instant::now());

        std::thread::sleep(Duration::from_secs(1));

        let next = read_interfaces().expect("read next /proc/net/dev");
        let tick = calc.update(next, Instant::now());
        let json = serde_json::to_string_pretty(&tick).expect("serialize host tick");
        println!("{json}");
    }

    #[test]
    fn long_gap_exceeding_max_gap_rebaselines_without_spike() {
        let mut calc = RateCalculator::new();
        let t0 = Instant::now();
        let max_gap = Some(Duration::from_secs(5));

        calc.update_with_max_gap(vec![reading("eth0", 1_000, 1_000, true)], t0, max_gap);

        // Simulate 60-second system suspend with accumulated bytes
        let t1 = t0 + Duration::from_secs(60);
        let (post_resume, deltas) =
            calc.update_with_max_gap(vec![reading("eth0", 1_001_000, 501_000, true)], t1, max_gap);
        assert_eq!(post_resume.interfaces[0].rx_bytes_per_sec, 0.0);
        assert_eq!(post_resume.interfaces[0].tx_bytes_per_sec, 0.0);
        assert!(deltas.is_empty());

        // Subsequent normal tick computes delta against post-resume baseline
        let t2 = t1 + Duration::from_secs(1);
        let (normal_tick, normal_deltas) =
            calc.update_with_max_gap(vec![reading("eth0", 1_003_000, 502_000, true)], t2, max_gap);
        assert_eq!(normal_tick.interfaces[0].rx_bytes_per_sec, 2_000.0);
        assert_eq!(normal_tick.interfaces[0].tx_bytes_per_sec, 1_000.0);
        assert_eq!(normal_deltas[0].rx_bytes, 2_000);
        assert_eq!(normal_deltas[0].tx_bytes, 1_000);
    }
}
