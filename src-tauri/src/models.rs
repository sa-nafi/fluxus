use serde::Serialize;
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
#[derive(Debug, Clone, Serialize, PartialEq, TS)]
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
        NetworkTick::export_all(&cfg).expect("export TypeScript bindings");
    }
}
