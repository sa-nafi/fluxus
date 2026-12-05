# Fluxus

Fluxus is a lightweight Linux desktop network activity monitor built with Tauri v2, Rust, and React. It shows live interface throughput, per-application TCP usage, live TCP connections, data caps and rate alerts, and persistent local usage history without requiring `root` privileges.

> Developed as a Computer Networks lab project. See the [Documentation Index](docs/index.md) for architecture, networking methodology, demo script, and report outline.

---

## Features

- **Live dashboard:** Real-time download and upload rates (`500 ms` / `1000 ms` / `2000 ms`) across all interfaces or a single NIC, rolling 2-minute `uPlot` area chart, and active data cap progress cards.
- **Per-app TCP activity:** Unprivileged `NETLINK_SOCK_DIAG` (`tcp_info`) + `/proc/<pid>/fd` attribution, stacked Top-5 chart, smoothed 3-second rates, inline sparklines, hover-freeze row stability, `.desktop` friendly names/icons, and per-interface filtering.
- **Live Connection Inspector:** On-demand, bounded (`<= 500` rows) table of live TCP sockets with state badges, service names, optional listening ports, read-only copy actions, collapsible TCP state explainer, and opt-in (off by default) reverse DNS.
- **Usage history & export:** Persistent SQLite WAL hourly buckets (`Interfaces` and `Apps` views across Today, This month, 7d, 30d, 12m), per-app daily drill-down, and CSV/JSON export.
- **Data caps & rate alerts:** Daily, Weekly, Monthly, and Billing-Cycle caps in local time (`chrono` / `chrono-tz`), linear projections (after `>= 10%` elapsed), sustained rate rules with cooldown, desktop notifications, and in-app toast fallback.
- **System tray & autostart:** Monochrome tray icon with throttled live speed/worst-cap menu items, close-to-tray with graceful GNOME fallback, visibility-gated UI updates, single-instance guard, and `--minimized` autostart.

## Screenshots

> **Screenshots TODO (author capture checklist):** Capture and save the following PNGs under `docs/img/` before tagging `v1.0.0`:
> - `docs/img/live.png` — **Live** tab during an active download with Data Caps card visible
> - `docs/img/apps.png` — **Apps** tab showing Top-5 stacked chart and expanded app row
> - `docs/img/connections.png` — **Connections** tab with TCP state badges and explainer open
> - `docs/img/history.png` — **History → Apps** view with bar chart and top-apps breakdown
> - `docs/img/settings.png` — **Settings → General / Alerts** view

<!-- Placeholder references (uncomment or replace once captured):
![Fluxus Live Dashboard](docs/img/live.png)
![Fluxus Live Apps](docs/img/apps.png)
![Fluxus Connections](docs/img/connections.png)
![Fluxus History](docs/img/history.png)
![Fluxus Settings](docs/img/settings.png)
-->

---

## Install (Linux)

Download `.deb`, `.rpm`, or `.AppImage` and `SHA256SUMS` from [GitHub Releases](https://github.com/sa-nafi/fluxus/releases):

```bash
# Verify download checksum
sha256sum -c --ignore-missing SHA256SUMS

# Ubuntu / Debian (.deb)
sudo apt-get update && sudo apt-get install -y ./Fluxus_*.deb

# Fedora / RHEL (.rpm)
sudo dnf install -y ./Fluxus-*.rpm

# Portable AppImage
chmod +x Fluxus_*.AppImage && ./Fluxus_*.AppImage
```

Uninstall without deleting your usage history or settings:

```bash
sudo apt-get remove -y fluxus   # Debian/Ubuntu
sudo dnf remove -y fluxus       # Fedora/RHEL
```

To also delete all local Fluxus data (`fluxus.db`, `settings.json`, cache):

```bash
rm -rf ~/.local/share/com.fluxus.app ~/.config/com.fluxus.app ~/.cache/com.fluxus.app
```

> Flatpak and Snap are unsupported because their sandboxes block host `/proc/<pid>/fd` and `NETLINK_SOCK_DIAG`. See [docs/packaging.md](docs/packaging.md) for runtime dependencies and upgrade details.

---

## Build from Source

Prerequisites: [Rust](https://rustup.rs) (stable), [Node.js](https://nodejs.org) 20+, and Tauri v2 Linux packages (`libwebkit2gtk-4.1-dev`, `build-essential`, `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`).

```bash
git clone https://github.com/sa-nafi/fluxus.git
cd fluxus

npm install
npm run tauri dev    # development mode
npm run tauri build  # builds .deb, .rpm, and .AppImage
```

---

## Usage Tour

1. **Live:** Select **All interfaces** or a specific NIC (`wlan0`, `eth0`) to monitor real-time download/upload rates and data cap progress.
2. **Apps:** View per-application TCP throughput, hover any row to freeze sorting, expand a row for PID/executable details, or click **View connections**.
3. **Connections:** Inspect active TCP sockets (and optional listening ports) with state badges and service names. Polling pauses automatically when the tab or window is hidden.
4. **History:** Switch between **Interfaces** and **Apps** across Today, This month, 7d, 30d, or 12m, drill into individual apps, or export CSV/JSON.
5. **Settings:** Configure sampling interval, theme, loopback exclusion, tray/autostart behavior, data caps, rate alert rules, database backup/restore/retention, and opt-in reverse DNS.

See [docs/user-guide.md](docs/user-guide.md) for full details.

---

## Privacy

Fluxus is strictly local, includes **no telemetry**, and performs **no automatic update checks**:

- **Stored in `fluxus.db` (`~/.local/share/com.fluxus.app/`):** hour-aligned UTC interface and per-app byte deltas (`usage_hourly`, `app_usage_iface_hourly`), app metadata (`apps`), cap threshold markers (`cap_events`), and up to 200 alert records (`alerts`).
- **Stored in `settings.json` (`~/.config/com.fluxus.app/`):** user preferences, data cap definitions, and rate alert rules.
- **Never stored, exported, or logged:** packet payloads, URLs, remote IP addresses, remote ports, or hostnames. The **Connections** tab is live-only, and opt-in reverse DNS (`reverseDnsEnabled`) is **off by default**.

---

## Known Limitations

- **TCP-only per-app attribution:** `NETLINK_SOCK_DIAG` lacks per-socket UDP byte counters on standard kernels. UDP/QUIC (HTTP/3, DNS, gaming, VoIP), L2/IP/TCP headers, and TCP retransmissions appear in interface totals and roll into **Other / unattributed**.
- **Unprivileged `/proc` visibility:** Without root, Fluxus cannot read `/proc/<pid>/fd` for processes owned by other users; those sockets are grouped by UID (`root (system)`, `system services`, or username).
- **Short-lived sockets:** Connections that open and close completely between 1-second polls disappear before the next netlink dump.
- **Approximate per-interface app attribution:** Local-IP matching (`getifaddrs`) attributes VPN/tunnel sockets to the tunnel NIC (not the physical NIC) and maps unmatched/duplicate local IPs to `"unknown"` (see [docs/per-app-design.md](docs/per-app-design.md)).
- **Half/quarter-hour timezone cap tolerance:** Hourly buckets are UTC-aligned while cap periods use local midnight; `:30` / `:45` offsets have an edge tolerance of at most 1 hour.
- **Sandboxed icon paths:** Icon lookup enforces containment inside freedesktop icon-theme and pixmap roots; `.desktop` icons outside those paths fall back to the generic UI icon.

---

## Troubleshooting

- **No per-app data (`SOCK_DIAG_UNAVAILABLE`):** Your kernel or container may restrict `NETLINK_SOCK_DIAG` (`tcp_diag` module). Interface-level **Live** and **History** monitoring still works via `/proc/net/dev`.
- **Tray icon missing on GNOME:** GNOME Shell removed built-in StatusNotifier support; install/enable `gnome-shell-extension-appindicator` (see [docs/tray-and-gnome.md](docs/tray-and-gnome.md)). Without it, Fluxus disables **Close to tray** so closing the window quits cleanly.
- **No desktop notification popups:** If no D-Bus notification daemon is running (or desktop notifications are disabled in **Settings → Alerts**), Fluxus falls back to in-app `"fluxus://alert"` toasts and records alerts in the header **Alerts** popover.

---

## Contributing, Security & License

- [Documentation Index](docs/index.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [MIT License](LICENSE)
