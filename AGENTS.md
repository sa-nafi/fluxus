You are working on Fluxus, a Linux desktop network activity monitor
(a lighter GNOME System Monitor "Networks" tab with per-app stats planned later).

Stack:
- Shell: Tauri v2
- Backend: Rust (stable), Tokio, serde, rusqlite, tracing, anyhow/thiserror
- Frontend: React + TypeScript (strict), Vite, Tailwind CSS, shadcn/ui,
  Zustand, uPlot for live charts, lucide-react
- Package manager: npm (project already exists; never re-scaffold it)
- Target OS: Linux only for now

Repo layout:
fluxus/
  src/                 # React frontend (components/, store/, hooks/, lib/, types/)
  src-tauri/src/       # Rust backend (main.rs, sampler.rs, interfaces.rs,
                       #   storage.rs, commands.rs, models.rs)

Architecture rules (never violate):
1. Aggregate in Rust. The frontend only receives one summary event per tick,
   never raw per-packet or per-line data.
2. Persist DELTAS, never raw kernel counters (counters reset on reboot).
3. Rates are computed from real elapsed time (Instant), not an assumed 1.0s.
4. The UI process is unprivileged. Phase 1 needs no root.
5. Event name: "network://tick". Wire format is camelCase JSON.

Shared data contract (Rust is the source of truth, TS types are generated):
  InterfaceSample { name, rxBytesPerSec, txBytesPerSec, rxTotal, txTotal, isUp }
  AggregateSample { rxBytesPerSec, txBytesPerSec, rxTotal, txTotal }
  NetworkTick     { timestampMs, interfaces: InterfaceSample[], total: AggregateSample }
  (rxTotal / txTotal = cumulative bytes since the kernel counter started.)

General rules:
- Keep changes scoped to the current sub-phase. Do not refactor unrelated code.
- No new dependencies unless listed or clearly justified in your summary.
- Prefer small, well-named functions with doc comments on public items.
- When done, summarize: files changed, decisions made, how to verify, open questions.
- Verify current library APIs against their official docs; do not guess from memory.
