# Security Policy

## Supported Versions

Security fixes are applied to the latest `1.x` release and `main` branch.

## Privilege & Privacy Model

- Fluxus runs as an **unprivileged user process** (`root`, `CAP_NET_RAW`, and `CAP_NET_ADMIN` are not required).
- Fluxus performs **no telemetry** and **no automatic update checks**.
- The **Connections** view is live-only; remote IP addresses and opt-in reverse-DNS hostnames (`reverseDnsEnabled`, off by default) are never written to SQLite, `settings.json`, exports, or info-level logs.
- Local app icon resolution (`get_app_icon`) enforces canonical containment within freedesktop icon-theme and pixmap directories, rejects path traversal, and caps icon reads at `512 KiB` (`.png` / `.svg` only).

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities. Instead, report issues privately via GitHub Security Advisories on the repository (**Security → Advisories → Report a vulnerability**) with:

1. Affected Fluxus version and Linux distribution.
2. Steps to reproduce or proof of concept.
3. Expected vs observed behavior.
