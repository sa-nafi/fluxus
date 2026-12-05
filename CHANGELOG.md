# Changelog

All notable changes to Fluxus are documented in this file.

## [Unreleased]

## [1.0.0] - 2026-12-05

First complete release spanning Phases 1–3: unprivileged Linux interface & per-app TCP bandwidth monitoring, local SQLite v4 history, data caps and rate alerts, system tray integration, live Connection Inspector, and Linux packaging (`.deb`, `.rpm`, `.AppImage`).

### Upgrade Notes

- **Automatic migrations:** Upgrading from `0.1.0` or `0.2.0` automatically migrates `settings.json` from `app_data_dir` (`~/.local/share/com.fluxus.app/`) to `app_config_dir` (`~/.config/com.fluxus.app/`) once, and upgrades `fluxus.db` non-destructively to SQLite schema v4 (preserving legacy Phase 2 per-app rows under `interface = '*'`).
- **Backup first:** Before upgrading from an earlier build, create a backup via **Settings → Data → Backup database** (or copy `~/.local/share/com.fluxus.app/fluxus.db`).

### Added

- **Versioned Settings System (`settings.rs`, `models.rs`)**: Replaced `AppSettings` with versioned `Settings` stored atomically (`temp + fsync + rename`) in `app_config_dir/settings.json`, featuring per-field validation/defaults, corrupt file quarantine (`settings.json.bad` + `"fluxus://warning"`), one-time migration from Phase 1/2 `app_data_dir/settings.json`, `RwLock`-backed `SettingsStore`, `"settings://changed"` events, live application of `sampleIntervalMs` / `excludeLoopback` / `retentionDays`, `reset_settings`, and deprecated one-off wrappers.
- **Data Management & Diagnostics (`storage.rs`, `commands.rs`)**: Added `get_db_info`, manual + startup + daily retention pruning (`prune_now`), busy-flagged non-blocking `vacuum_db`, SQLite online `backup_database` (via `rusqlite` `backup` feature), validated pre-launch staged `restore_database` (creating timestamped safety backups and returning `"restart required"`), `"RESET"` token enforcement on `reset_usage_data`, and privacy-sanitized `get_diagnostics` (`$HOME` redacted to `~`, no hostnames/usernames/IPs).
- **Settings Page & Store (`settingsStore.ts`, `SettingsView.tsx`)**: Replaced `<SettingsDialog />` with a fourth top-level **Settings** tab (General, Data, Privacy with live table row counts, About with copyable diagnostics), optimistic updates with rollback on error, and confirmation dialogs for Restore and Reset (`RESET`).
- **Interface-Aware Per-App Stats (`ifaddrs.rs`, `sockdiag.rs`, `per_app.rs`, `sampler.rs`)**: Added local-address-to-interface resolution via `libc::getifaddrs` (IPv4, IPv6 link-local with `idiag_if` `scope_id`, IPv4-mapped IPv6, duplicate-IP -> `"unknown"`, refreshed every `5s` and on interface-set changes), per-`(app, interface)` delta tracking, `AppsTick.interface`, per-scope `"Other"` rates, and `set_apps_scope` switching without resetting session totals.
- **SQLite Schema v3 & Scoped History UI (`storage.rs`, `AppsView.tsx`, `TopAppsList.tsx`)**: Migrated `app_usage_hourly` -> `app_usage_iface_hourly` non-destructively (preserving legacy rows under `interface = '*'`), added optional `interface` filtering to `get_top_apps` / `get_apps_range_total` / `get_app_usage_by_day` / `get_app_total_usage` / `export_usage`, added independent interface selectors to **Apps** (initialized from Live) and **History → Apps** (with legacy `'*'` exclusion notice), and documented approximation limits in `docs/per-app-design.md`.
- **Data Caps & Rate Alert Rules (`caps.rs`, `storage.rs`, `AlertsSection.tsx`, `DataCapsCard.tsx`, `AlertsPopover.tsx`)**: Added configurable `DataCap`s (Daily/Weekly/Monthly/BillingCycle with DST & `chrono-tz` local-time boundaries and `>=10%` linear projections) and in-memory `AlertRule`s (duration + cooldown), SQLite v4 `cap_events` (once-per-period threshold deduplication) and `alerts` (200-row history), `tauri-plugin-notification` with non-fatal `"fluxus://alert"` toast fallback, Live progress card, header Alerts popover, and Settings → Alerts CRUD UI.
- **System Tray, Background Mode, Single Instance & Autostart (`tray.rs`, `lib.rs`, `sampler.rs`, `docs/tray-and-gnome.md`)**: Added monochrome tray icon (`tray-mono.png`) with throttled live speed/worst-cap menu items, close-to-tray with graceful fallback when StatusNotifier/AppIndicator is absent (`trayAvailable: false`, forcing `closeToTray = false`), visibility-gated frontend emissions with immediate snapshot on restore, `tauri-plugin-single-instance`, `tauri-plugin-autostart` (`--minimized`) synced to live autostart state, Settings → General Desktop & Background toggles, and GNOME/DE documentation.
- **Connection Inspector (`services.rs`, `rdns.rs`, `commands.rs`, `ConnectionsView.tsx`)**: Added on-demand, bounded `get_connections` (up to 500 items, server-side filtered & sorted, optional lightweight listening ports without extra netlink calls), embedded + `/etc/services` TCP service names, opt-in off-by-default `reverseDnsEnabled` (`libc::getnameinfo` with 1,000-entry 10m TTL cache and 5/s rate limiter), **Connections** tab polling every 2s only while visible & focused with hover-freeze and read-only copy actions, **Apps** `"View connections"` deep-link, collapsible TCP state explainer, and privacy enforcement tests.

## [0.2.0] - 2026-12-05

### Added

- **Kernel TCP Socket Collector (`sockdiag.rs`)**: Zero-dependency `NETLINK_SOCK_DIAG` collector reusing a single netlink socket and 64 KiB buffer across ticks, parsing IPv4/IPv6 `tcp_info` byte counters (`tcpi_bytes_acked`, `tcpi_bytes_received`), retrying on `ENOBUFS`, and skipping `LISTEN` sockets cleanly.
- **Process Attribution & Identity (`procmap.rs`, `app_identity.rs`)**: Unprivileged `/proc/<pid>/{fd,stat,exe,cmdline}` mapper keyed by `(pid, start_time)` with rate-limited rescans (`2s` unknown-inode cooldown, `30s` safety-net full scan), interpreter script separation, background `.desktop` indexing for friendly app names, and security-hardened `get_app_icon` data-URI resolution (canonicalized icon-theme/pixmap paths, 512 KiB size cap, PNG/SVG allowlist).
- **Per-App Engine & Events (`per_app.rs`, `sampler.rs`, `commands.rs`)**: Pure zero-I/O aggregation engine tracking sockets by kernel 64-bit cookie (`INET_DIAG_NOCOOKIE` fallback to inode), `> 5×` suspend/resume gap re-baselining, bounded session retention, `"network://apps"` live events, and `"SOCK_DIAG_UNAVAILABLE"` non-fatal graceful degradation.
- **SQLite Persistence v2 (`storage.rs`)**: Non-destructive `schema_version = 2` migration adding `apps` and `app_usage_hourly`, single-transaction batched flushing alongside interface deltas, `top_apps`, `apps_range_total`, `app_usage_by_day`, `app_total_usage`, retention cleanup of orphaned `apps` rows, reset integration, and scoped `export_usage` / `write_export_file` (`"interfaces" | "apps"`).
- **Live Apps & Per-App History UI**:
  - Top-level **Apps** tab with stacked 2-minute `uPlot` chart (`<TopAppsChart />`), `@tanstack/react-table` v9 `<AppsTable />` (hover/expand/pause row-order freeze, 3-second smoothing, inline SVG sparklines, expandable PID/path/all-time details, pinned `"Other / unattributed"` footer), dismissible limitations banner persisted in `settings.json`, and deduplicated `<AppIcon />`.
  - Extended **History** view with **Interfaces | Apps** sub-switch, range selectors (`Today`, `This month`, `7d`, `30d`, `12m`), `<TopAppsList />` with attributed-vs-interface summary, `<AppDetail />` modal sharing reusable `<UsageBarChart />`, stale-response-safe `historyStore`, and `"Per-app usage (CSV/JSON)"` exports.
- **Hardening, Benchmarks & Docs**: Added `per_app_integration` (multi-tick persistence + 1,800-tick churn soak + 100/1,000/5,000 socket benchmark), `scripts/socket_load.py`, `docs/per-app-design.md`, and `docs/validation.md`. Measured `1,020` live sockets at `11.66 ms` hot per-tick cost (`6.64 ms` dump + `5.00 ms` hot resolve/engine).

### Remaining Limitations & Phase 3 Recommendations

- **Host-wide per-app attribution**: Per-app stats currently aggregate across all non-loopback interfaces; for Phase 3, map socket local IP addresses to network interfaces via netlink `RTM_GETADDR` (`netif`/sysfs) to support per-interface app filtering.
- **TCP-only coverage (UDP/QUIC in _Other_)**: `NETLINK_SOCK_DIAG` lacks per-socket UDP byte counters on standard kernels; for Phase 3/Stretch, consider an optional unprivileged/helper `AF_PACKET` or eBPF socket-filter collector for UDP/QUIC flows.
- **Other users' processes grouped by UID**: Unprivileged `/proc/<pid>/fd` reads fail with `EACCES` on root/system-owned sockets; an optional minimal helper service with `CAP_DAC_READ_SEARCH` / `CAP_NET_ADMIN` can resolve those PIDs in Phase 3 without elevating the GUI process.
- **Live interactive desktop checks**: While Rust/Vitest suites, host socket benchmarks (`100`–`5,000` sockets), and a 1,800-tick churn soak passed locally, an interactive `curl` + `nethogs` + YouTube QUIC browser session and `.deb`/`.AppImage` packaging remain for desktop verification.

---

## [0.1.0] - 2026-12-05

### Added

- **Live Interface Monitor**: `/proc/net/dev` and `/sys/class/net` collector with real-elapsed-time `RateCalculator`, `"lo"` exclusion from aggregates, backward-counter re-baselining, and suspend/resume gap (`> 5x` interval) spike protection.
- **1 Hz Event Pipeline & Typed IPC**: Tokio background sampler emitting `"network://tick"` events, `ts-rs` generated TypeScript types, and typed wrappers in `src/lib/tauri.ts`.
- **Live Dashboard**: Zustand ring-buffer store (`120` samples), strict-mode-safe `useNetworkFeed`, download/upload speed cards with kernel-diffed session totals, and low-rerender `uPlot` rolling 2-minute chart.
- **Persistent Usage History**: SQLite (`rusqlite` bundled, WAL mode, versioned migrations) receiving non-loopback per-tick deltas via a dedicated writer thread (10s periodic + exit flush), local-offset day/month queries, retention pruning hook, History tab with summary cards, grouped `uPlot` bar chart, per-interface breakdown, and native save-dialog CSV/JSON export.
- **Hardening, Settings & CI**: Non-fatal DB fallback with `"fluxus://warning"` toast notifications, persisted Settings dialog (0.5s / 1s / 2s interval, System / Light / Dark theme, confirmed usage reset), Rust integration tests, Vitest + React Testing Library suite, and GitHub Actions CI.

### Known Limitations (Carrying into Phase 2)

- **Aggregate & per-interface only**: Per-application bandwidth attribution (`sock_diag` / `/proc/<pid>/fd` mapping) is not yet implemented.
- **Fixed timezone offset grouping**: Day/month history queries use a fixed `tzOffsetMinutes` passed from the frontend rather than historical IANA DST rules.
- **No distribution packaging**: `.deb` / `.AppImage` bundling and system tray minimization are deferred beyond Phase 1.
- **Manual soak & remote CI**: Only short local runs have been verified here; full 30-minute soak observation and remote GitHub Actions execution happen on your machine/repository.
