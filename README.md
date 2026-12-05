# Fluxus

A lightweight desktop network activity monitor for Linux, built with Tauri, Rust, and React. Fluxus shows live bandwidth, per-application TCP usage, and persistent daily/monthly history, in the spirit of GNOME System Monitor's Networks tab with per-app visibility added.

> Developed as a university Computer Networks lab project.

---

## Features

- **Live bandwidth dashboard:** real-time download and upload rates across interfaces, updated every second (or configurable 0.5s / 1s / 2s)
- **Live per-app activity:** see which applications are using TCP bandwidth right now via kernel `NETLINK_SOCK_DIAG`, with stacked top-5 area chart, mini sparklines, row-order freeze on hover/pause, 3-second smoothing, and expandable process details
- **Friendly app names & icons:** background `.desktop` entry indexing and canonicalized local PNG/SVG icon resolution with Lucide fallback
- **Data usage history:** daily and monthly interface and per-application usage stored locally across reboots, with per-app daily drill-down and attributed-vs-interface comparison
- **Per-interface view:** switch between interfaces (`eth0`, `wlan0`, and so on) or view them combined on Live
- **Export:** save interface or per-app hourly usage history as CSV or JSON
- **Light, dark, and system themes**

## Screenshots

> _Screenshot placeholder — add screenshots of the Live dashboard, Apps view, and History views once captured._
>
> - `![Fluxus Live Dashboard](docs/screenshot-live.png)`
> - `![Fluxus Live Apps](docs/screenshot-apps.png)`
> - `![Fluxus History](docs/screenshot-history.png)`

## Tech Stack

### Frontend

| Purpose | Technology |
| --- | --- |
| UI framework | [React](https://react.dev) + [TypeScript](https://www.typescriptlang.org) |
| Build tool | [Vite](https://vitejs.dev) |
| Styling | [Tailwind CSS](https://tailwindcss.com) |
| Components | [shadcn/ui](https://ui.shadcn.com) (Radix UI primitives) |
| Data table | [TanStack Table](https://tanstack.com/table) v9 |
| State management | [Zustand](https://zustand-demo.pmnd.rs) |
| Live & history charts | [uPlot](https://github.com/leeoniya/uPlot) |
| Icons | [lucide-react](https://lucide.dev) |
| Linting, formatting & tests | ESLint + Prettier + Vitest + React Testing Library |

### Backend

| Purpose | Technology |
| --- | --- |
| Desktop framework | [Tauri](https://tauri.app) v2 |
| Language | [Rust](https://www.rust-lang.org) |
| Async runtime | [Tokio](https://tokio.rs) |
| Interface stats | `/proc/net/dev` + `/sys/class/net/<iface>/{operstate,carrier}` |
| Per-app TCP stats | `NETLINK_SOCK_DIAG` (`tcp_info`) + `/proc/<pid>/{fd,stat,exe,cmdline}` + XDG `.desktop` entries |
| Persistence | SQLite via [`rusqlite`](https://crates.io/crates/rusqlite) (`bundled`) |
| Serialization & typegen | [`serde`](https://serde.rs) / `serde_json` / [`ts-rs`](https://crates.io/crates/ts-rs) |
| Logging | `tracing` + `tracing-subscriber` |
| Error handling | `anyhow` / `thiserror` |

## Architecture

```
┌──────────────────────────────┐        ┌──────────────────────────────────┐
│        React Frontend        │        │          Rust Backend            │
│                              │        │                                  │
│  Zustand stores              │◄───────│  Sampler & Per-App Collector     │
│  uPlot live & history charts │ events │   ├─ /proc/net/dev + sysfs       │
│  TanStack Table (Apps)       │        │   ├─ NETLINK_SOCK_DIAG + ProcMap │
│  shadcn/ui components        │───────►│   ├─ Desktop index & Icon cache  │
│                              │commands│   └─ Batched SQLite WAL writer   │
└──────────────────────────────┘        │  fluxus.db (WAL) + settings.json │
                                        └──────────────────────────────────┘
```

**Design principles**

- **Aggregate in Rust, never stream raw packets.** The backend computes rates and totals each tick and emits summary events (`network://tick`, `network://apps`) to the UI.
- **Track sockets by kernel cookie.** `NETLINK_SOCK_DIAG` 64-bit cookies prevent reused ephemeral ports from misattributing counters across connections.
- **Persist deltas, not raw counters.** Kernel counters reset on reboot, so Fluxus stores per-interval deltas in UTC hourly buckets and treats backward counters or `> 5×` suspend/resume gaps as clean re-baselines.
- **Keep the UI unprivileged.** Phase 1 and Phase 2 run completely unprivileged without `root`, `CAP_NET_RAW`, or `CAP_NET_ADMIN`.

## What Fluxus Stores (Privacy)

Fluxus is strictly local and never performs network requests or telemetry. All stats are aggregated before storage or emission:

- **Persisted in SQLite (`fluxus.db`):**
  - `usage_hourly(bucket_start, interface, rx_bytes, tx_bytes)` — UTC hour-aligned interface byte totals
  - `apps(app_id, display_name, exe_path, first_seen, last_seen)` — resolved executable/script identifier and display name
  - `app_usage_iface_hourly(bucket_start, app_id, interface, rx_bytes, tx_bytes)` — UTC hour-aligned per-app, per-interface byte totals (`'*'` denotes legacy pre-v3.2 rows)
  - `cap_events(cap_id, period_start, threshold, fired_at)` — deduplicated threshold crossings per cap period
  - `alerts(id, kind, title, message, fired_at)` — up to 200 recent cap and rate alert records
  - `meta(key, value)` — schema version (`4`)
- **Persisted in `settings.json`:** `version`, `sampleIntervalMs`, `theme`, `excludeLoopback`, `retentionDays`, `timezone`, `closeToTray`, `startMinimized`, `autostart`, `notificationsEnabled`, `dismissedBanners`, `billingCycleDay`, `weekStart`, `dataCaps`, and `alertRules`.
- **Never stored or emitted:** packet payloads, URLs, DNS names, hostnames, remote IP addresses, remote port tuples, or socket/connection history (the on-demand **Connections** tab is live-only, never persisted or exported, and opt-in `reverseDnsEnabled` is off by default).

## Data Storage & Settings

- **Usage database (`fluxus.db`):** lives in Tauri's Linux `app_data_dir` (default `~/.local/share/com.fluxus.app/`, or `$XDG_DATA_HOME/com.fluxus.app/`) — SQLite WAL mode with schema v4 (`usage_hourly`, `apps`, `app_usage_iface_hourly`, `cap_events`, `alerts`, `meta`), online backup, validated staged restore, retention pruning, and `VACUUM` tools in the **Settings → Data** section.
- **Preferences (`settings.json`):** lives in Tauri's Linux `app_config_dir` (default `~/.config/com.fluxus.app/`, or `$XDG_CONFIG_HOME/com.fluxus.app/`), written atomically with per-field validation/defaults and automatic one-time migration from earlier `app_data_dir/settings.json` installs. Corrupt files are quarantined to `settings.json.bad` and replaced with defaults via a non-fatal warning.

If the database fails to open (for example, corrupt file or read-only disk), Fluxus falls back to live-only mode and surfaces a non-fatal warning toast instead of failing to start. If `NETLINK_SOCK_DIAG` is unsupported by the kernel, Fluxus surfaces one warning and keeps interface-level Live & History monitoring working.

## Known Limits

- **TCP only for per-app stats:** `NETLINK_SOCK_DIAG` reports acknowledged TCP payload bytes (`tcpi_bytes_acked` / `tcpi_bytes_received`). UDP/QUIC traffic (HTTP/3, DNS, gaming, VoIP), L2/L3/L4 protocol headers, and TCP retransmissions are included in interface totals and roll into **Other / unattributed**.
- **Unprivileged `/proc` visibility:** Without root privileges, Fluxus cannot read `/proc/<pid>/fd` for processes owned by other users (such as system daemons); those sockets are grouped by UID (`root (system)`, `system services`, or username).
- **Short-lived sockets:** Connections that open and close completely between 1-second polls disappear before the next dump and cannot be attributed to an app.
- **Approximate per-interface app attribution:** Per-app interface filtering matches each socket's local IP address (`getifaddrs`) to an interface. VPN/tunnel sockets match the tunnel interface (not the physical NIC), and policy-routed or ambiguous/unmatched local addresses (recorded as `"unknown"`) may diverge from physical egress routing; see [docs/per-app-design.md](docs/per-app-design.md) for details.
- **Data cap boundary tolerance in half/quarter-hour timezones:** Hourly usage buckets are UTC hour-aligned (`bucket_start`) while cap periods use local midnight (`chrono` / `chrono-tz`). In timezones with `:30` or `:45` offsets, a period boundary falls mid-hour, giving an edge tolerance of at most 1 hour of usage.
- **Sandboxed/Snap icon paths:** Icon lookup enforces canonical containment inside freedesktop icon-theme and pixmap directories; `.desktop` files pointing to icons outside those roots (e.g., `/snap/.../*.png`) safely fall back to the generic UI icon.

## Project Structure

```
fluxus/
├── src/                      # React frontend
│   ├── components/           # Live dashboard, apps/, history/, AppIcon, settings, ui/
│   ├── store/                # Zustand stores (networkStore, appsStore, historyStore, settingsStore, appIconStore)
│   ├── hooks/                # Tauri feed & listener hooks (useNetworkFeed, useAppsFeed)
│   ├── lib/                  # Formatters, history helpers, Tauri IPC wrappers
│   ├── types/generated/      # TypeScript types generated from Rust via ts-rs
│   └── App.tsx
├── src-tauri/                # Rust backend
│   ├── src/
│   │   ├── main.rs
│   │   ├── lib.rs            # Tauri builder, setup, lifecycle exit flush
│   │   ├── models.rs         # Shared camelCase wire-contract structs
│   │   ├── interfaces.rs     # /proc/net/dev + sysfs reader & RateCalculator
│   │   ├── ifaddrs.rs        # Local IP-to-interface mapping (getifaddrs)
│   │   ├── sockdiag.rs       # NETLINK_SOCK_DIAG IPv4/IPv6 TCP collector
│   │   ├── procmap.rs        # Socket inode -> (pid, start_time) attribution cache
│   │   ├── app_identity.rs   # .desktop index, friendly names & secure icon lookup
│   │   ├── per_app.rs        # Pure zero-I/O socket-cookie delta & rate engine
│   │   ├── sampler.rs        # Dual Tokio sampler loops & warning emitter
│   │   ├── caps.rs           # Data cap period math, threshold & rate alerts
│   │   ├── tray.rs           # System tray icon, throttled menu, visibility gating
│   │   ├── services.rs       # Well-known & /etc/services TCP port lookup
│   │   ├── rdns.rs           # Opt-in bounded TTL & rate-limited reverse DNS
│   │   ├── storage.rs        # SQLite v4 WAL persistence & batched writer thread
│   │   ├── settings.rs       # settings.json persistence
│   │   └── commands.rs       # Tauri IPC commands
│   ├── tests/                # Sampler & per-app integration + scaling benchmarks
│   ├── Cargo.toml
│   └── tauri.conf.json
├── docs/                     # Design & accuracy validation guides
├── scripts/                  # Synthetic loopback load generator (socket_load.py)
├── .github/workflows/ci.yml  # GitHub Actions CI
├── CHANGELOG.md
├── package.json
└── README.md
```

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) 20+ and npm
- Tauri v2 system dependencies for Linux (`libwebkit2gtk-4.1-dev`, `build-essential`, `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`). See the [Tauri prerequisites guide](https://tauri.app/start/prerequisites/).

### Install and Run

```bash
git clone https://github.com/<your-username>/fluxus.git
cd fluxus

npm install
npm run tauri dev
```

### Build

```bash
npm run tauri build
```

## Development

### Frontend Scripts (`npm run <script>`)

| Script | Description |
| --- | --- |
| `dev` | Start Vite dev server |
| `build` | Run `tsc` and build production frontend bundle |
| `preview` | Preview built frontend bundle |
| `tauri` | Run Tauri CLI (`npm run tauri dev` / `npm run tauri build`) |
| `lint` | Run ESLint across the repository |
| `format` | Format files with Prettier |
| `typecheck` | Run strict TypeScript check (`tsc --noEmit`) |
| `test` | Run Vitest unit & component tests (`vitest run`) |
| `gen:types` | Regenerate TypeScript bindings in `src/types/generated/` via `ts-rs` |

### Backend Commands (inside `src-tauri/`)

| Command | Description |
| --- | --- |
| `cargo test` | Run Rust unit and integration tests (also exports TS bindings) |
| `cargo test --test per_app_integration bench_per_app_scaling -- --ignored --nocapture` | Benchmark 100 / 1,000 / 5,000 sockets (`sock_diag` + `/proc` + engine) |
| `cargo clippy --all-targets -- -D warnings` | Lint all Rust targets with warnings denied |
| `cargo fmt --check` | Check Rust formatting |
| `cargo build` | Build the Rust backend |

## Roadmap

- [x] **Phase 1:** project scaffold, interface totals, live graph, SQLite usage history, CSV/JSON export, settings & hardening
- [x] **Phase 2:** per-app bandwidth (`sock_diag` + `/proc`), live Apps view, `.desktop` names & icons, SQLite v2 app history, hardening & docs
- [x] **Phase 3 (3.1–3.5):** versioned settings & data management, interface-aware per-app stats, data caps & rate alerts, system tray & autostart, and on-demand Connection Inspector
- [ ] **Stretch:** optional UDP capture helper, optional privileged helper for other users' processes, eBPF collector

## Contributing

This is a coursework project, but suggestions and issues are welcome. Open an issue before submitting large changes.

## License

MIT. See [LICENSE](LICENSE) for details.

## Acknowledgments

Inspired by GNOME System Monitor and [nethogs](https://github.com/raboof/nethogs).
