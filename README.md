# Fluxus

A lightweight desktop network activity monitor for Linux, built with Tauri, Rust, and React. Fluxus shows live bandwidth, total data usage, and which applications are using your network, in the spirit of GNOME System Monitor's Networks tab with per-app visibility added.

> Developed as a university Computer Networks lab project.

---

## Features

- **Live bandwidth graph:** real-time download and upload rates, updated every second
- **Total in/out:** current speed, session totals, and all-time totals
- **Data usage history:** daily, weekly, and monthly usage stored locally and kept across reboots
- **Per-app bandwidth:** see which applications are using the most bandwidth right now
- **Top apps table:** sortable by download, upload, or total, with processes grouped by executable (for example, all Firefox processes appear as one entry)
- **Per-interface view:** switch between interfaces (`eth0`, `wlan0`, and so on) or view them combined
- **Export:** save usage history as CSV or JSON
- **Light and dark themes**

## Tech Stack

### Frontend

| Purpose | Technology |
| --- | --- |
| UI framework | [React](https://react.dev) + [TypeScript](https://www.typescriptlang.org) |
| Build tool | [Vite](https://vitejs.dev) |
| Styling | [Tailwind CSS](https://tailwindcss.com) |
| Components | [shadcn/ui](https://ui.shadcn.com) (Radix UI primitives) |
| State management | [Zustand](https://zustand-demo.pmnd.rs) |
| Live charts | [uPlot](https://github.com/leeoniya/uPlot) (or Recharts) |
| Tables | [TanStack Table](https://tanstack.com/table) |
| Icons | [lucide-react](https://lucide.dev) |
| Linting and formatting | ESLint + Prettier |

### Backend

| Purpose | Technology |
| --- | --- |
| Desktop framework | [Tauri](https://tauri.app) |
| Language | [Rust](https://www.rust-lang.org) |
| Async runtime | [Tokio](https://tokio.rs) |
| System and interface stats | [`sysinfo`](https://crates.io/crates/sysinfo) / `/proc/net/dev` |
| Socket-to-process mapping | [`procfs`](https://crates.io/crates/procfs) |
| Per-app traffic (TCP) | Netlink `sock_diag` (via [`netlink-packet-sock-diag`](https://crates.io/crates/netlink-packet-sock-diag)) |
| Packet capture (optional) | [`pcap`](https://crates.io/crates/pcap) + [`etherparse`](https://crates.io/crates/etherparse) |
| Persistence | SQLite via [`rusqlite`](https://crates.io/crates/rusqlite) |
| Serialization | [`serde`](https://serde.rs) / `serde_json` |
| Logging | `tracing` + `tracing-subscriber` |
| Error handling | `anyhow` / `thiserror` |

## Architecture

```
┌──────────────────────────────┐        ┌──────────────────────────────────┐
│        React Frontend        │        │          Rust Backend            │
│                              │        │                                  │
│  Zustand store               │◄───────│  Sampler (1 Hz tick)             │
│  uPlot graph / app table     │ events │   ├─ Interface stats             │
│  shadcn/ui components        │        │   ├─ Per-app collector           │
│                              │───────►│   └─ Aggregator                  │
│                              │commands│                                  │
└──────────────────────────────┘        │  SQLite (usage history)          │
                                        └──────────────────────────────────┘
```

**Design principles**

- **Aggregate in Rust, never stream raw packets.** The backend computes rates and totals each second and emits one summary event to the UI.
- **Persist deltas, not raw counters.** Kernel counters reset on reboot, so Fluxus stores per-interval deltas and handles counters that go backwards.
- **Keep the UI unprivileged.** Anything needing elevated access (packet capture) lives in a separate helper rather than the GUI process.

## How Per-App Bandwidth Works

Linux does not expose per-process network counters, so Fluxus has to work them out. Planned approaches:

1. **`sock_diag` polling (default).** Query the kernel for TCP socket stats (`bytes_acked`, `bytes_received`), map each socket to a PID through `/proc/<pid>/fd`, and diff between samples. It needs no packet capture and is lightweight.
2. **Packet capture (optional, needs `CAP_NET_RAW`).** Capture with libpcap, match each packet's 5-tuple to a socket inode through `/proc/net/{tcp,udp}`, then map the inode to a PID. This also covers UDP.

**Known limitations**

- `sock_diag` covers TCP only, and very short-lived connections between samples can be missed.
- Per-app attribution for processes owned by other users may require elevated privileges.
- Traffic that cannot be attributed to a process is shown as "Unknown".

## Project Structure

```
fluxus/
├── src/                      # React frontend
│   ├── components/           # UI components (shadcn/ui in components/ui)
│   ├── store/                # Zustand stores
│   ├── hooks/                # Tauri event and command hooks
│   ├── lib/                  # Utilities, formatters
│   └── App.tsx
├── src-tauri/                # Rust backend
│   ├── src/
│   │   ├── main.rs
│   │   ├── sampler.rs        # 1 Hz sampling loop
│   │   ├── interfaces.rs     # Interface counters
│   │   ├── per_app.rs        # Socket-to-process attribution
│   │   ├── storage.rs        # SQLite persistence
│   │   └── commands.rs       # Tauri commands exposed to the UI
│   ├── Cargo.toml
│   └── tauri.conf.json
├── package.json
└── README.md
```

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) 18+ and npm
- Tauri system dependencies for Linux (WebKitGTK and build tools). See the [Tauri prerequisites guide](https://tauri.app/start/prerequisites/).
- `libpcap-dev`, only if you enable the packet-capture feature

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

### Privileges (packet-capture mode only)

Interface totals and `sock_diag`-based per-app stats run without root. For packet capture, grant the capability to the helper binary instead of running the whole app as root:

```bash
sudo setcap cap_net_raw,cap_net_admin+ep /path/to/fluxus-capture
```

## Roadmap

- [ ] **Phase 1:** project scaffold, interface totals, live graph, SQLite usage history
- [ ] **Phase 2:** per-app bandwidth (`sock_diag`), top apps table
- [ ] **Phase 3:** per-interface selection, CSV/JSON export, themes
- [ ] **Stretch:** packet-capture mode with UDP support, per-connection view, eBPF collector

## Contributing

This is a coursework project, but suggestions and issues are welcome. Open an issue before submitting large changes.

## License

MIT. See [LICENSE](LICENSE) for details.

## Acknowledgments

Inspired by GNOME System Monitor and [nethogs](https://github.com/raboof/nethogs).