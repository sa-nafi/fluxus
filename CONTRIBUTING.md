# Contributing to Fluxus

Thank you for your interest in contributing to Fluxus.

## Prerequisites

- **Rust** (stable toolchain with `rustfmt` and `clippy`)
- **Node.js** 20+ and `npm`
- **Linux system packages** for Tauri v2:
  ```bash
  sudo apt-get update && sudo apt-get install -y \
    libwebkit2gtk-4.1-dev build-essential curl wget file \
    libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  ```

## Local Setup & Commands

```bash
npm install
npm run tauri dev
```

Before opening a pull request, run the full check suite:

```bash
npm run version:check
npm run docs:check
npm run lint
npm run typecheck
npm test
npm run build
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

If you modify Rust IPC structs in `src-tauri/src/models.rs`, regenerate TypeScript bindings:

```bash
npm run gen:types
```

## Architecture & Privacy Rules

- Aggregate raw kernel counters in Rust; never stream raw packet payloads or per-line `/proc` data to the frontend.
- Persist deltas, never raw kernel counters.
- Never persist, export, or log remote IP addresses or reverse-DNS hostnames.
- Keep commits focused and descriptive (e.g., `fix(per-app): unify active and listening inode scans`).
