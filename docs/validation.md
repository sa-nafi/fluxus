# Phase 2 Accuracy & Performance Validation Guide

This document describes how a reviewer can reproduce Fluxus Phase 2 accuracy, soak, and scaling checks on a Linux desktop.

---

## 1. Known-Size `curl` Download Accuracy

Verify that Fluxus's per-app TCP counter delta tracking matches an actual external file download within expected payload/framing bounds (~10% instant rate, ~2% session total):

1. Launch Fluxus with debug tick logging enabled:
   ```bash
   RUST_LOG=fluxus_lib=debug npm run tauri dev
   ```
2. Switch to the **Apps** tab.
3. Download a known-size file via HTTP/1.1 or HTTP/2 (not loopback, since loopback sockets are excluded by default):
   ```bash
   curl --http1.1 -o /dev/null https://speed.hetzner.de/100MB.bin
   ```
4. Observe:
   - `"Curl"` rises to the top of `<AppsTable/>` and `<TopAppsChart/>` within 1–2 seconds, matching the Live tab's interface download rate within ~10%.
   - After `curl` finishes and disappears (`connectionCount: 0`), its **Session down** value equals the downloaded payload size (~100 MiB) within ~2%.
   - Keep Fluxus running for >10 seconds (or quit cleanly), then verify SQLite persistence:
     ```bash
     sqlite3 ~/.local/share/com.fluxus.app/fluxus.db \
       "SELECT app_id, SUM(rx_bytes), SUM(tx_bytes) FROM app_usage_hourly GROUP BY app_id ORDER BY 2+3 DESC;"
     ```
   - Open **History -> Apps** and confirm the UI totals match the query output above.

---

## 2. HTTP/1.1 vs. UDP/QUIC _"Other"_ Comparison

Measure how `"Other / unattributed"` behaves during TCP vs. UDP/QUIC traffic:

1. **(a) Large HTTP/1.1 download (`curl --http1.1`)**:
   - Because payload bytes come directly from TCP `tcpi_bytes_received`, `"Other"` stays small (typically ~3–8% of interface traffic, representing L2/IP/TCP headers and occasional retransmissions).
2. **(b) Browser YouTube playback over QUIC (HTTP/3)**:
   - Play a high-bitrate YouTube video in Chrome/Firefox (where HTTP/3 / QUIC over UDP port 443 is enabled).
   - Because `NETLINK_SOCK_DIAG` only inspects TCP `tcp_info`, QUIC video streams appear under **Other / unattributed** in the Apps table and **Everything else** in the stacked chart while the interface Live tab shows full traffic.

---

## 3. Mixed Traffic Comparison with `nethogs`

Compare Fluxus side-by-side against `nethogs` (which uses root raw packet capture):

```bash
sudo nethogs -d 1
```

Generate mixed traffic (a `curl` download, git clone/pull, and browser streaming) for 2–3 minutes and note expected differences:

- **Long-lived TCP flows** (`curl`, `git`, large HTTPS transfers): Fluxus and `nethogs` show matching top apps and similar throughput.
- **Discrepancies**:
  - `nethogs` captures raw Ethernet/IP frames (slightly higher per-packet byte count) and requires `CAP_NET_RAW`/`sudo`.
  - Fluxus runs unprivileged, excludes UDP/QUIC from per-app TCP rows (rolling it into _Other_), groups other users' PIDs by UID, and cannot capture bytes from ultra-short-lived TCP sockets that finish entirely between 1-second polls.

---

## 4. Synthetic Load Scaling & Soak Benchmark

### Unit/Kernel Scaling Benchmark (100 / 1,000 / 5,000 sockets)

```bash
cd src-tauri
cargo test --test per_app_integration bench_per_app_scaling -- --ignored --nocapture
```

### Live App CPU & 30-Minute Soak Check

1. Start Fluxus (`npm run tauri dev`) and open the **Apps** tab.
2. Start the synthetic churning loopback load generator in another terminal:
   ```bash
   python3 scripts/socket_load.py --count 1000 --churn --duration 1800
   ```
3. Monitor Fluxus CPU and memory (`VmRSS`):
   ```bash
   top -b -d 5 -p "$(pgrep -d, -f fluxus)"
   ```
   Confirm idle/steady CPU remains under ~3% and `VmRSS` stabilizes without unbounded growth over 30 minutes.
