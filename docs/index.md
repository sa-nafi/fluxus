# Fluxus Documentation Index

## Start Here
- [README.md](../README.md) — Overview, install, quick tour, privacy, limitations, troubleshooting
- [CHANGELOG.md](../CHANGELOG.md) — Version history and upgrade notes
- [User Guide](user-guide.md) — All tabs, settings, data caps, rate alerts, and Connections view

## Architecture & Networking
- [Architecture](architecture.md) — Mermaid diagrams (system context, modules, tick flow, SQLite v4 ER, threads, privileges)
- [Methodology](methodology.md) — `/proc/net/dev`, `NETLINK_SOCK_DIAG`, `/proc/<pid>/fd`, delta rules, reconciliation, alternatives
- [Per-App Design & Benchmarks](per-app-design.md) — Implementation details, interface approximation limits, and scaling/soak numbers

## Validation, Demo & Lab Deliverables
- [Validation Guide](validation.md) — Accuracy, QUIC `"Other"`, `nethogs` comparison, and soak/scaling checks
- [5-Minute Demo Script](demo-script.md) — Live demo commands, screen cues, and demo-day troubleshooting
- [Lab Report Outline](lab-report-outline.md) — Course-topic mapping, figures/tables, and repo evidence

## Desktop Integration, Packaging & Operations
- [Tray & GNOME Guide](tray-and-gnome.md) — StatusNotifier / AppIndicator setup, fallback behavior, background gating
- [Packaging & Releases](packaging.md) — `.deb`, `.rpm`, `.AppImage`, runtime deps, XDG dirs, Flatpak/Snap rationale
- [Release Checklist](release-checklist.md) — Pre-tag verification steps

## Project Policies
- [Contributing](../CONTRIBUTING.md)
- [Security Policy](../SECURITY.md)
- [License](../LICENSE)
