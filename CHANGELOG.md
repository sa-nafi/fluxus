# Changelog

All notable changes to Fluxus are documented in this file.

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
