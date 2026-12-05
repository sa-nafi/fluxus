# Per-App Bandwidth Design & Benchmark Results

## Overview

Phase 2 adds unprivileged, application-level TCP bandwidth monitoring on Linux without capturing packet payloads (`libpcap`/raw sockets) or requiring root privileges.

## Architecture

1. **Socket Stats Collector ([sockdiag.rs](../src-tauri/src/sockdiag.rs))**:
   - Reuses a single `NETLINK_SOCK_DIAG` `OwnedFd` and a pre-allocated `64 KiB` receive buffer across ticks.
   - Queries IPv4 and IPv6 non-`LISTEN` TCP sockets with `INET_DIAG_EXT_INFO` (`tcp_info`), extracting `tcpi_bytes_acked` (offset `120`) and `tcpi_bytes_received` (offset `128`).
   - Retries once on `ENOBUFS` and distinguishes transient errors (`Transient`/`MalformedData`) from permanent kernel unavailability (`UnsupportedKernel`/`PermissionOrSocket`).
   - Provides `is_loopback(&SocketStat)` covering `127.0.0.0/8`, `::1`, and IPv4-mapped `::ffff:127.0.0.0/8`.

2. **Process Attribution ([procmap.rs](../src-tauri/src/procmap.rs))**:
   - Scans `/proc/<pid>/fd/*` symlinks for `socket:[inode]`, reading `/proc/<pid>/stat` (field 22 `starttime`) **only** for PIDs owning a requested socket inode.
   - Keys processes by `PidKey { pid, start_time }` so PID reuse never merges distinct processes.
   - Caches resolved inodes (`2s` minimum rate limit on unknown-inode scans, `30s` safety-net full rescan) and evicts vanished inodes/PIDs each tick.
   - Silently counts `EACCES`/`ENOENT`/`ESRCH` directories/fds for processes owned by other users; breaks shared/forked socket ties deterministically by earliest `start_time`.

3. **App Identity & Icons ([app_identity.rs](../src-tauri/src/app_identity.rs))**:
   - Resolves `/proc/<pid>/exe` (stripping `" (deleted)"`), separates interpreter scripts (`python*`, `node`, `java`, `ruby`, `perl`, `bash`, `sh`) via `/proc/<pid>/cmdline`, and falls back to `/proc/<pid>/comm` or UID groups (`"uid:<n>"` via `/etc/passwd`).
   - Scans `.desktop` entries (`$XDG_DATA_HOME/applications`, `$XDG_DATA_DIRS/applications`, Flatpak/Snap exports) on a background thread (`DesktopIndexStore`), refreshing at most every `300s` or via `refresh_desktop_index`.
   - Security boundary for `get_app_icon`: canonicalizes allowed icon/pixmap directories and target files, rejects `..`/escapes and out-of-root symlinks, allows only `.png`/`.svg` up to `512 KiB`, and caches up to `512` hits/misses in memory.

4. **Pure Aggregation Engine & Sampler ([per_app.rs](../src-tauri/src/per_app.rs), [ifaddrs.rs](../src-tauri/src/ifaddrs.rs), [sampler.rs](../src-tauri/src/sampler.rs))**:
   - Keys socket counters by kernel 64-bit `cookie` (`INET_DIAG_NOCOOKIE = u64::MAX` falls back to `inode`), surviving ephemeral port reuse cleanly.
   - Tracks per-socket deltas grouped by `(app_id, interface)` using local-address matching via `ifaddrs.rs` (`libc::getifaddrs`, zero extra crate dependencies), refreshed every `5s` and whenever `/proc/net/dev`'s interface set changes.
   - `sockdiag.rs` populates `SocketAddrV6::scope_id` from `idiag_if` (`payload[40..44]`) so IPv6 link-local addresses (`fe80::/10`) match the exact scoped interface, while IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) unwrap to IPv4 lookup and unmatched/ambiguous addresses resolve to `"unknown"`.
   - `PerAppEngine::set_scope(Option<String>)` re-projects `AppsTick` (`interface: Option<String>`) across all interfaces or a single selected interface without resetting session totals, computing per-scope `"Other"` as `max(0, scope_iface_total_rate - sum(scope_app_rates))`.
   - Baselines on first poll, counts full initial counters for sockets born mid-session, zeroes and re-baselines on counter decrease or `> 5×` sampling interval gaps (suspend/resume), and forgets closed sockets cleanly.
   - Caps emitted rows at 100 entries with stable session retention and caps vanished session entries at `2,000` in memory.

5. **SQLite Persistence v3 ([storage.rs](../src-tauri/src/storage.rs))**:
   - Migrates Phase 2 DBs (`schema_version = 2 -> 3`) non-destructively into `app_usage_iface_hourly(bucket_start, app_id, interface, rx_bytes, tx_bytes)` (copying legacy `app_usage_hourly` rows with `interface = '*'` and keeping host-wide queries identical by summing across all interfaces including `'*'`).
   - Excludes `'*'` legacy rows when queries (`top_apps`, `apps_range_total`, `app_usage_by_day`, `app_total_usage`, `export_usage`) filter to a specific interface.
   - Batches interface and non-zero `(app, interface)` deltas in `StorageWriter` and flushes them together in a single SQLite transaction every `10s` and on shutdown.

## Interface Attribution Approximation & Known Limits

`NETLINK_SOCK_DIAG` reports byte counters per kernel socket (`tcp_info`) without identifying which network interface carried the packets. Rather than adding packet capture or eBPF privileges, Fluxus approximates per-interface app attribution by matching each socket's local IP address (`idiag_src`) against the active address-to-interface table (`IfAddrMap` via `getifaddrs`).

Because packet forwarding decisions happen at routing time rather than socket bind time, this local-address heuristic has explicit limits:

- **VPNs and tunnels (`tun0`, `wg0`, `tailscale0`, etc.):** Sockets bound to a tunnel's virtual IP are attributed to the tunnel interface, not the underlying physical NIC (`eth0` / `wlan0`) that transmits the encrypted outer packets.
- **Policy routing and multi-homed hosts:** On hosts with multiple default gateways, asymmetric routing, VRFs, or custom `ip rule` tables where traffic sourced from one interface's IP leaves via another NIC, bytes are attributed to the interface owning the socket's local IP rather than the egress NIC.
- **Unmatched or duplicate local addresses:** If a socket's local IP is wildcarded (`0.0.0.0` / `::`), vanished between `getifaddrs` refreshes, or shared identically across multiple interfaces, Fluxus assigns its delta to `"unknown"` instead of guessing. These `"unknown"` deltas still count toward host-wide (`"All interfaces"`) app totals and history.

## Measured Scaling & Soak Results

Measured on Linux (`bench_per_app_scaling` in `src-tauri/tests/per_app_integration.rs`, unprivileged user against full host `/proc` plus synthetic established loopback socket pairs):

| Socket Scale                    | `sock_diag` Dump | Cold `/proc` Scan | Hot Resolve + Engine | Total Hot Tick | Budget (`< 30 ms` @ 1k) |
| ------------------------------- | ---------------- | ----------------- | -------------------- | -------------- | ----------------------- |
| ~100 sockets (`120` dumped)     | `4.76 ms`        | `27.14 ms`        | `0.61 ms`            | **`5.44 ms`**  | Pass                    |
| ~1,000 sockets (`1,020` dumped) | `6.64 ms`        | `26.17 ms`        | `5.00 ms`            | **`11.66 ms`** | Pass                    |
| ~5,000 sockets (`5,020` dumped) | `15.90 ms`       | `45.59 ms`        | `24.22 ms`           | **`40.16 ms`** | —                       |

- Post-5,000-socket process RSS (`VmRSS`): **`5,880 KiB` (~5.7 MiB)**.
- Simulated 1,800-tick (30 minutes at 1 Hz) churning soak (`soak_1800_ticks_1000_churning_sockets_stays_bounded`): `1,000` sockets per tick rotating across `2,500` ephemeral app IDs remained strictly bounded (`tracked_socket_count <= 1,000`, `session_app_count <= 2,000`).
