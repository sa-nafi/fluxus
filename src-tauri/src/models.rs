use serde::Serialize;

/// Per-interface bandwidth rates and cumulative kernel byte counters.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceSample {
    /// Network interface name (for example, `"eth0"`, `"wlan0"`, or `"lo"`).
    pub name: String,
    /// Receive throughput in bytes per second over the last sampling interval.
    pub rx_bytes_per_sec: f64,
    /// Transmit throughput in bytes per second over the last sampling interval.
    pub tx_bytes_per_sec: f64,
    /// Cumulative received bytes since the kernel counter started.
    pub rx_total: u64,
    /// Cumulative transmitted bytes since the kernel counter started.
    pub tx_total: u64,
    /// Whether the interface is operationally up.
    pub is_up: bool,
}

/// Aggregated bandwidth rates and cumulative totals across non-loopback interfaces.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AggregateSample {
    /// Combined receive throughput in bytes per second.
    pub rx_bytes_per_sec: f64,
    /// Combined transmit throughput in bytes per second.
    pub tx_bytes_per_sec: f64,
    /// Combined cumulative received bytes.
    pub rx_total: u64,
    /// Combined cumulative transmitted bytes.
    pub tx_total: u64,
}

/// Single summary tick emitted to the frontend.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkTick {
    /// Unix epoch timestamp in milliseconds when this tick was computed.
    pub timestamp_ms: u64,
    /// Per-interface samples sorted alphabetically by interface name.
    pub interfaces: Vec<InterfaceSample>,
    /// Aggregate across all non-loopback interfaces.
    pub total: AggregateSample,
}
