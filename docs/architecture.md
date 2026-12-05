# Fluxus Architecture

This document describes Fluxus's system context, Rust backend module layout, single-tick data flow, SQLite v4 schema, threading model, and unprivileged security boundary.

---

## 1. System Context

```mermaid
flowchart LR
  subgraph Kernel["Linux Kernel & /proc (Unprivileged Read)"]
    NetDev["/proc/net/dev & /sys/class/net"]
    SockDiag["NETLINK_SOCK_DIAG (IPv4/IPv6 tcp_info)"]
    ProcFS["/proc/<pid>/{fd,stat,exe,cmdline}"]
    IfAddrs["getifaddrs()"]
  end

  subgraph Backend["Rust Backend (src-tauri)"]
    Sampler["Sampler & Per-App Engine"]
    Storage["SQLite WAL Writer (fluxus.db)"]
    Settings["Atomic Settings (settings.json)"]
    Tray["Tray Icon & Desktop Notifications"]
  end

  subgraph Frontend["React + TypeScript WebView"]
    Stores["Zustand Stores (Ring Buffers & State)"]
    Charts["uPlot Live & History Charts"]
    Tables["TanStack Tables (Apps & Connections)"]
  end

  NetDev --> Sampler
  SockDiag --> Sampler
  ProcFS --> Sampler
  IfAddrs --> Sampler
  Sampler -->|"10s batched deltas"| Storage
  Settings <--> Sampler
  Sampler -->|"visibility-gated events"| Stores
  Sampler -->|"~1s throttled updates"| Tray
  Stores --> Charts
  Stores --> Tables
```

---

## 2. Backend Module Map

```mermaid
flowchart TD
  lib["lib.rs (Tauri setup, lifecycle, exit flush)"]
  sampler["sampler.rs (run_loop, run_apps_loop)"]
  interfaces["interfaces.rs (/proc/net/dev + sysfs + RateCalculator)"]
  ifaddrs["ifaddrs.rs (getifaddrs local IP -> interface)"]
  sockdiag["sockdiag.rs (NETLINK_SOCK_DIAG collector)"]
  procmap["procmap.rs (socket inode -> PidKey cache)"]
  identity["app_identity.rs (.desktop index, exe/script/UID, icon cache)"]
  perapp["per_app.rs (PerAppEngine: cookie deltas, rates, connections)"]
  caps["caps.rs (DataCap periods, thresholds, RateAlertTracker)"]
  tray["tray.rs (StatusNotifier menu, visibility gating)"]
  services["services.rs (well-known + /etc/services TCP lookup)"]
  rdns["rdns.rs (opt-in TTL + rate-limited reverse DNS)"]
  storage["storage.rs (SQLite v4 WAL + StorageWriter)"]
  settings["settings.rs (atomic settings.json + RwLock)"]
  commands["commands.rs (Tauri IPC commands)"]
  models["models.rs (camelCase serde + ts-rs types)"]

  lib --> sampler
  lib --> storage
  lib --> settings
  lib --> tray
  lib --> commands

  sampler --> interfaces
  sampler --> ifaddrs
  sampler --> sockdiag
  sampler --> perapp
  sampler --> caps
  sampler --> tray
  sampler --> storage

  perapp --> procmap
  perapp --> identity
  commands --> storage
  commands --> settings
  commands --> caps
  commands --> perapp
  commands --> services
  commands --> rdns
  models -.-> commands
```

---

## 3. Single-Tick Data Flow

Every sampling tick (`500 ms` / `1000 ms` / `2000 ms`) aggregates raw kernel stats inside Rust and emits a single summary event when the main window is visible:

```mermaid
sequenceDiagram
  participant Kernel as Linux Kernel (NETLINK_SOCK_DIAG & /proc)
  participant Sampler as sampler::run_apps_loop
  participant ProcMap as procmap::ProcMap
  participant Engine as per_app::PerAppEngine
  participant Writer as storage::StorageWriter
  participant UI as React Store + uPlot/Table

  Sampler->>Kernel: Dump IPv4/IPv6 non-LISTEN TCP sockets
  Kernel-->>Sampler: SocketStat[] (cookie, inode, uid, bytes_acked, bytes_received)
  Sampler->>Engine: update_with_ifaddrs_and_listening(stats, listening, ifaddrs)
  Engine->>ProcMap: resolve_inodes(active_and_listening_inodes)
  ProcMap->>Kernel: Rate-limited /proc/<pid>/fd + /proc/<pid>/stat
  Kernel-->>ProcMap: inode -> PidKey(pid, start_time)
  Engine->>Engine: Compute cookie deltas, interface splits, rates, and live connections
  Engine-->>Sampler: AppsTick + non-zero (app, interface) deltas
  Sampler->>Writer: Queue deltas in memory (flushed every 10s & on exit)
  alt Main window visible
    Sampler-->>UI: Emit "network://apps" (AppsTick)
    UI->>UI: Update appsStore, uPlot chart, and AppsTable
  else Window hidden to tray / minimized
    Sampler->>Sampler: Skip WebView IPC emission
  end
```

---

## 4. Storage Schema (SQLite v4)

All persisted data in `fluxus.db` (WAL mode) stores **hour-aligned UTC deltas** and alert state — never raw kernel counters, remote IPs, or hostnames.

```mermaid
erDiagram
  meta {
    TEXT key PK
    TEXT value
  }
  usage_hourly {
    INTEGER bucket_start PK
    TEXT interface PK
    INTEGER rx_bytes
    INTEGER tx_bytes
  }
  apps {
    TEXT app_id PK
    TEXT display_name
    TEXT exe_path
    INTEGER first_seen
    INTEGER last_seen
  }
  app_usage_iface_hourly {
    INTEGER bucket_start PK
    TEXT app_id PK
    TEXT interface PK
    INTEGER rx_bytes
    INTEGER tx_bytes
  }
  cap_events {
    TEXT cap_id PK
    INTEGER period_start PK
    INTEGER threshold PK
    INTEGER fired_at
  }
  alerts {
    TEXT id PK
    TEXT kind
    TEXT title
    TEXT message
    INTEGER fired_at
  }

  apps ||--o{ app_usage_iface_hourly : "app_id"
```

- `app_usage_iface_hourly.interface = '*'` holds legacy rows migrated from Phase 2 (`schema_version = 2 -> 3`). Host-wide queries sum across all interfaces including `'*'`; per-interface queries filter to the selected interface and exclude `'*'`.

---

## 5. Threading Model

```mermaid
flowchart TD
  Main["Main Thread (Tauri / GTK3 Event Loop)"]
  Tokio1["Tokio Task: run_loop (/proc/net/dev + caps + tray)"]
  Tokio2["Tokio Task: run_apps_loop (sock_diag + ProcMap + rate alerts)"]
  Writer["OS Thread: StorageWriter (SQLite WAL flush every 10s / exit)"]
  Desktop["Background Thread: DesktopIndexStore (.desktop refresh every 300s)"]
  RDNS["Background Thread: ReverseDnsResolver (5 lookups/s, 1000-entry 10m cache)"]

  Main <-->|"IPC commands & gated events"| Tokio1
  Main <-->|"IPC commands & gated events"| Tokio2
  Tokio1 -->|"mpsc channel (deltas)"| Writer
  Tokio2 -->|"mpsc channel (deltas)"| Writer
  Tokio2 -.->|"non-blocking read"| Desktop
  Main -->|"on-demand get_connections"| RDNS
```

---

## 6. Privilege Model

Fluxus runs as a **standard unprivileged desktop user** (no `root`, `CAP_NET_RAW`, or `CAP_NET_ADMIN`).

```mermaid
flowchart TD
  User["Unprivileged Fluxus Process (UID = user)"]
  Allowed["Readable by User:<br/>/proc/net/dev, /sys/class/net<br/>NETLINK_SOCK_DIAG socket dump<br/>Own /proc/<pid>/{fd,stat,exe,cmdline}"]
  Denied["EACCES on Other Users' PIDs:<br/>root / systemd / daemon /proc/<pid>/fd"]
  Fallback["Grouped by Socket UID:<br/>'root (system)', 'system services', or username"]
  XDG["Writes confined to XDG dirs:<br/>~/.local/share/com.fluxus.app/fluxus.db<br/>~/.config/com.fluxus.app/settings.json"]

  User --> Allowed
  User --> Denied
  Denied --> Fallback
  User --> XDG
```
