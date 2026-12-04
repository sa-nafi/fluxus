# Fluxus

A lightweight desktop network activity monitor for Linux, built with Tauri, Rust, and React. Fluxus shows live bandwidth, total data usage, and which applications are using your network, in the spirit of GNOME System Monitor's Networks tab with per-app visibility added.

> Developed as a university Computer Networks lab project.

---

## Features

- **Live bandwidth graph:** real-time download and upload rates, updated every second (or configurable 0.5s / 1s / 2s)
- **Total in/out:** current speed, session totals, and all-time totals
- **Data usage history:** daily and monthly usage stored locally and kept across reboots
- **Per-app bandwidth (planned Phase 2):** see which applications are using the most bandwidth right now
- **Top apps table (planned Phase 2):** sortable by download, upload, or total, with processes grouped by executable
- **Per-interface view:** switch between interfaces (`eth0`, `wlan0`, and so on) or view them combined
- **Export:** save usage history as CSV or JSON
- **Light, dark, and system themes**

## Screenshots

> _Screenshot placeholder — add screenshots of the Live dashboard and History view here once captured._
>
> `![Fluxus Live Dashboard](docs/screenshot-live.png)`

## Tech Stack

### Frontend

| Purpose | Technology |
| --- | --- |
| UI framework | [React](https://react.dev) + [TypeScript](https://www.typescriptlang.org) |
| Build tool | [Vite](https://vitejs.dev) |
| Styling | [Tailwind CSS](https://tailwindcss.com) |
| Components | [shadcn/ui](https://ui.shadcn.com) (Radix UI primitives) |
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
| Per-app traffic (Phase 2) | `/proc/<pid>/fd` + Netlink `sock_diag` |
| Persistence | SQLite via [`rusqlite`](https://crates.io/crates/rusqlite) (`bundled`) |
| Serialization & typegen | [`serde`](https://serde.rs) / `serde_json` / [`ts-rs`](https://crates.io/crates/ts-rs) |
| Logging | `tracing` + `tracing-subscriber` |
| Error handling | `anyhow` / `thiserror` |

## Architecture

```
┌──────────────────────────────┐        ┌──────────────────────────────────┐
│        React Frontend        │        │          Rust Backend            │
│                              │        │                                  │
│  Zustand stores              │◄───────│  Sampler (1 Hz tick)             │
│  uPlot live & history charts │ events │   ├─ /proc/net/dev parser        │
│  shadcn/ui components        │        │   ├─ Rate & delta calculator     │
│                              │───────►│   └─ Dedicated SQLite writer     │
│                              │commands│                                  │
└──────────────────────────────┘        │  fluxus.db (WAL) + settings.json │
                                        └──────────────────────────────────┘
```

**Design principles**

- **Aggregate in Rust, never stream raw packets.** The backend computes rates and totals each second and emits one summary event (`network://tick`) to the UI.
- **Persist deltas, not raw counters.** Kernel counters reset on reboot, so Fluxus stores per-interval deltas in UTC hourly buckets and treats backward counters or >5× suspend/resume gaps as clean re-baselines.
- **Keep the UI unprivileged.** Phase 1 runs completely unprivileged without root or elevated capabilities.

## Data Storage & Settings

Persistent files are stored in Tauri's Linux `app_data_dir` (default `~/.local/share/com.fluxus.app/`, or `$XDG_DATA_HOME/com.fluxus.app/`):

- `fluxus.db` — SQLite database (WAL mode) containing `usage_hourly(bucket_start, interface, rx_bytes, tx_bytes)` and `meta(key, value)`.
- `settings.json` — User preferences (`sampleIntervalMs`, `theme`).

If the database fails to open (for example, corrupt file or read-only disk), Fluxus falls back to live-only mode and surfaces a non-fatal warning toast instead of failing to start.

## Project Structure

```
fluxus/
├── src/                      # React frontend
│   ├── components/           # Live dashboard, history/, settings, warnings, ui/
│   ├── store/                # Zustand stores (networkStore, historyStore)
│   ├── hooks/                # Tauri feed & listener hooks
│   ├── lib/                  # Formatters, history range helpers, Tauri IPC wrappers
│   ├── types/generated/      # TypeScript types generated from Rust via ts-rs
│   └── App.tsx
├── src-tauri/                # Rust backend
│   ├── src/
│   │   ├── main.rs
│   │   ├── lib.rs            # Tauri builder, setup, lifecycle exit flush
│   │   ├── models.rs         # Shared camelCase wire-contract structs
│   │   ├── interfaces.rs     # /proc/net/dev + sysfs reader & RateCalculator
│   │   ├── sampler.rs        # Tokio sampler loop & warning emitter
│   │   ├── storage.rs        # SQLite WAL persistence & dedicated writer thread
│   │   ├── settings.rs       # settings.json persistence
│   │   └── commands.rs       # Tauri IPC commands
│   ├── tests/                # Rust integration tests
│   ├── Cargo.toml
│   └── tauri.conf.json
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
| `cargo test print_real_host_tick -- --ignored --nocapture` | Print one live host `NetworkTick` JSON for sanity-checking |
| `cargo clippy --all-targets -- -D warnings` | Lint all Rust targets with warnings denied |
| `cargo fmt --check` | Check Rust formatting |
| `cargo build` | Build the Rust backend |

## Roadmap

- [x] **Phase 1:** project scaffold, interface totals, live graph, SQLite usage history, CSV/JSON export, settings & hardening
- [ ] **Phase 2:** per-app bandwidth (`sock_diag`), top apps table
- [ ] **Phase 3:** advanced filtering, tray integration, polish
- [ ] **Stretch:** packet-capture mode with UDP support, per-connection view, eBPF collector

## Contributing

This is a coursework project, but suggestions and issues are welcome. Open an issue before submitting large changes.

## License

MIT. See [LICENSE](LICENSE) for details.

## Acknowledgments

Inspired by GNOME System Monitor and [nethogs](https://github.com/raboof/nethogs).
