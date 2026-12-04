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

4. **Pure Aggregation Engine & Sampler ([per_app.rs](../src-tauri/src/per_app.rs), [sampler.rs](../src-tauri/src/sampler.rs))**:
   - Keys socket counters by kernel 64-bit `cookie` (`INET_DIAG_NOCOOKIE = u64::MAX` falls back to `inode`), surviving ephemeral port reuse cleanly.
   - Baselines on first poll, counts full initial counters for sockets born mid-session, zeroes and re-baselines on counter decrease or `> 5×` sampling interval gaps (suspend/resume), and forgets closed sockets cleanly.
   - Computes residual `"Other"` as `max(0, iface_total_rate - sum(app_rates))` against Phase 1's `/proc/net/dev` aggregate.
   - Caps emitted rows at 100 entries with stable session retention and caps vanished session entries at `2,000` in memory.

5. **SQLite Persistence v2 ([storage.rs](../src-tauri/src/storage.rs))**:
   - Migrates Phase 1 DBs (`schema_version = 1 -> 2`) non-destructively, adding `apps(app_id, display_name, exe_path, first_seen, last_seen)` and `app_usage_hourly(bucket_start, app_id, rx_bytes, tx_bytes)` plus `idx_app_usage_hourly_app_bucket`.
   - Batches interface and non-zero per-app deltas in `StorageWriter` and flushes them together in a single SQLite transaction every `10s` and on shutdown.

## Measured Scaling & Soak Results

Measured on Linux (`bench_per_app_scaling` in `src-tauri/tests/per_app_integration.rs`, unprivileged user against full host `/proc` plus synthetic established loopback socket pairs):

| Socket Scale                    | `sock_diag` Dump | Cold `/proc` Scan | Hot Resolve + Engine | Total Hot Tick | Budget (`< 30 ms` @ 1k) |
| ------------------------------- | ---------------- | ----------------- | -------------------- | -------------- | ----------------------- |
| ~100 sockets (`120` dumped)     | `4.76 ms`        | `27.14 ms`        | `0.61 ms`            | **`5.44 ms`**  | Pass                    |
| ~1,000 sockets (`1,020` dumped) | `6.64 ms`        | `26.17 ms`        | `5.00 ms`            | **`11.66 ms`** | Pass                    |
| ~5,000 sockets (`5,020` dumped) | `15.90 ms`       | `45.59 ms`        | `24.22 ms`           | **`40.16 ms`** | —                       |

- Post-5,000-socket process RSS (`VmRSS`): **`5,880 KiB` (~5.7 MiB)**.
- Simulated 1,800-tick (30 minutes at 1 Hz) churning soak (`soak_1800_ticks_1000_churning_sockets_stays_bounded`): `1,000` sockets per tick rotating across `2,500` ephemeral app IDs remained strictly bounded (`tracked_socket_count <= 1,000`, `session_app_count <= 2,000`).
