# Fluxus User Guide

This guide explains every tab, setting, alert rule, and connection-inspector feature in Fluxus.

---

## 1. Navigation Tabs

### Live
- **Interface selector:** Switch between **All interfaces** (excluding `lo` when **Exclude loopback** is enabled) and any individual NIC (`eth0`, `wlan0`, `tun0`, etc.).
- **Speed & Session cards:** Current download/upload rates (`B/s`, `KB/s`, `MB/s`) and cumulative session bytes since Fluxus started.
- **Rolling 2-minute chart (`uPlot`):** Real-time download and upload throughput. Pause/resume the feed with the header **Pause** button; sampling continues in the background.
- **Data Caps card:** Shows enabled data caps, current period usage, percentage bar, and linear end-of-period projection (shown after `>= 10%` of the period has elapsed).

### Apps
- **Interface scope selector:** Filter per-app rates and session totals to **All interfaces** or a specific NIC (initialized from the Live tab, independent thereafter).
- **Top-5 stacked area chart (`uPlot`):** Visualizes the top 5 applications over the last 2 minutes plus **Everything else**.
- **Applications table:** Sortable table showing app icon, friendly name, active connection count, smoothed 3-second download/upload rates, inline sparklines, and session totals.
  - Hovering over a row, expanding a row, or pausing the feed **freezes row order** so rows do not jump under your cursor.
  - Expanding an app row shows PIDs, executable path, all-time database usage, and a **View connections** shortcut that switches to **Connections** pre-filtered to that app.
  - The pinned **Other / unattributed** footer accounts for traffic outside per-app TCP counters (UDP/QUIC, L2/IP/TCP headers, retransmissions, and sub-poll sockets).

### Connections
- **Live-only banner:** *"Connection details are live only and are never saved."* Fluxus never writes remote IP addresses or hostnames to `fluxus.db`, `settings.json`, or exports.
- **Polling:** Queries `get_connections` every **2 seconds** only while the **Connections** tab is active and the window is focused; freezes row order while hovering.
- **Filters & Actions:** Filter by application, TCP state multiselect, or text search (`ip:port`, service name, hostname). Row actions copy the remote IP or `ip:port` to the clipboard (Fluxus is strictly read-only — no kill/block actions).
- **Listening Ports:** Toggle **Include listening** to view a separate lightweight list of open listening ports and their owning applications (no byte counters).
- **Interpreting TCP States** (also available in the in-app collapsible explainer):
  - `ESTABLISHED` — Active two-way connection transferring data.
  - `SYN_SENT` — Client waiting for server `SYN-ACK` (outbound handshake).
  - `SYN_RECV` — Server received `SYN` and sent `SYN-ACK` (inbound handshake).
  - `FIN_WAIT1` / `FIN_WAIT2` — Local side closed; waiting for remote `ACK`/`FIN`.
  - `TIME_WAIT` — Closed connection waiting `2×MSL` to absorb delayed packets.
  - `CLOSE_WAIT` — Remote peer closed; waiting for local app to close its socket.
  - `LAST_ACK` — Waiting for final `ACK` after local close.
  - `CLOSING` — Simultaneous close by both peers.

### History
- **Interfaces | Apps switch:** Inspect historical interface totals or per-application totals across **Today**, **This month**, **7d**, **30d**, or **12m**.
- **Interface filter (Apps sub-view):** Filter app history to a specific interface; legacy Phase 2 rows stored with `interface = '*'` are excluded when filtering to a single NIC (indicated by an in-UI notice).
- **App drill-down:** Click any app row to open its daily usage bar chart and totals modal.
- **Export:** Export interface or per-app hourly usage as **CSV** or **JSON** via the native save dialog.

### Settings
Organized into five sections:

1. **General:**
   - **Sample interval:** `500 ms`, `1000 ms` (default), or `2000 ms`.
   - **Theme:** `System`, `Light`, or `Dark`.
   - **Exclude loopback (`lo`):** Excludes loopback traffic from totals, per-app stats, and SQLite persistence.
   - **Desktop & Background:** **Close to tray**, **Start minimized**, and **Launch at login** (`autostart`). When no StatusNotifier host is available (e.g., GNOME without AppIndicator), tray toggles are disabled with an explanation and link to [docs/tray-and-gnome.md](tray-and-gnome.md).
2. **Alerts (Data Caps & Rate Rules):**
   - Create, edit, enable/disable, or delete **Data Caps** and **Rate Alert Rules**, plus configure **Week start** (`Mon` / `Sun`), **Billing cycle day** (`1`–`31`, clamped to month length), **Timezone**, and **Desktop notifications**.
   - **Example Data Cap:** Name `Monthly Wi-Fi`, Scope `Interface (wlan0)`, Direction `Total`, Period `Monthly`, Limit `100 GiB`, Thresholds `80%, 100%`. When `wlan0` crosses `80 GiB` in the current local month, Fluxus fires one notification (or an in-app toast if no notification daemon is running) and records the crossing in `cap_events` so restarts do not re-fire.
   - **Example Rate Rule:** Name `Sustained Upload`, Scope `Total`, Direction `Upload`, Threshold `5 MB/s`, Duration `10 s`, Cooldown `60 s`. Fires if upload stays `>= 5 MB/s` for 10 consecutive seconds, then waits 60 seconds before firing again.
3. **Data:**
   - View database path, file size, schema version (`4`), earliest/latest bucket timestamps, and **Run retention cleanup**, **Compact database (`VACUUM`)**, **Backup**, **Restore** (staged safely on next launch), and **Reset usage data** (requires typing `RESET`).
   - **Retention (`retentionDays`):** Number of days of hourly history kept during startup and daily pruning.
4. **Privacy:**
   - Live table row counts and a plain-language summary of what is stored vs never stored.
   - **Reverse DNS (`reverseDnsEnabled`, off by default):** Enabling this makes Fluxus send reverse-DNS (`PTR`) queries to your system resolver (rate-limited to `5/s`, `1,000`-entry `10 min` cache) to display hostnames in **Connections** only. Hostnames are never persisted, exported, or logged.
5. **About:**
   - App version, OS/desktop diagnostics (with `$HOME` redacted to `~`), and a **Copy diagnostics** button for bug reports.
