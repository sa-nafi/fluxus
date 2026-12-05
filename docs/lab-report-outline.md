# Computer Networks Lab Report Outline

This outline maps Fluxus's design, implementation, and measured evidence to standard Computer Networks lab report sections. It is a structural guide — do not treat it as the finished prose report.

---

## Suggested Report Structure

### 1. Introduction & Problem Statement
- **Course topics:** Host-based network monitoring, user-space vs kernel-space visibility, unprivileged desktop observability.
- **Reference:** [README.md](../README.md) (overview & goals).

### 2. System Architecture & Privilege Separation
- **Course topics:** Privilege separation, IPC boundaries, unprivileged `/proc` + Netlink access vs `CAP_NET_RAW`.
- **Figures to include:**
  - System Context diagram ([docs/architecture.md](architecture.md#1-system-context))
  - Privilege Model diagram ([docs/architecture.md](architecture.md#6-privilege-model))
  - Single-Tick Data Flow sequence diagram ([docs/architecture.md](architecture.md#3-single-tick-data-flow))

### 3. Kernel Interface Statistics (`/proc/net/dev` & `sysfs`)
- **Course topics:** NIC byte counters, 64-bit counter width, link state (`operstate`/`carrier`), rate estimation with monotonic clocks (`Instant`), suspend/resume gap handling.
- **Reference:** [docs/methodology.md](methodology.md#1-interface-counters-procnetdev).

### 4. Per-Socket Telemetry (`NETLINK_SOCK_DIAG`) & TCP State Machine
- **Course topics:** Netlink request/response protocol, `inet_diag_msg`, `tcp_info` (`tcpi_bytes_acked`, `tcpi_bytes_received`), TCP state machine (`ESTABLISHED`, `SYN_SENT`, `TIME_WAIT`, `CLOSE_WAIT`, etc.), 64-bit socket cookies vs ephemeral port reuse.
- **Figures/Tables to include:**
  - TCP state definitions from [docs/user-guide.md](user-guide.md#connections)
  - Socket delta state-transition table ([docs/methodology.md](methodology.md#4-per-socket-delta-rules-per_apprs))

### 5. Process Attribution (`/proc/<pid>/fd`) & PID Reuse
- **Course topics:** Virtual filesystem (`/proc`), socket inodes (`socket:[inode]`), `(pid, starttime)` key against PID wraparound, `EACCES` isolation across UIDs, `.desktop` identity resolution.
- **Reference:** [docs/methodology.md](methodology.md#3-socket-to-process-attribution) and [docs/per-app-design.md](per-app-design.md).

### 6. Limits of Unprivileged Host-Based Measurement
- **Course topics:** L2/IP/TCP framing overhead vs TCP payload counters, UDP/QUIC (HTTP/3) blind spots in `sock_diag`, sub-poll short-lived flows, local-IP vs policy-routing/VPN interface attribution (`ifaddrs`), half-hour timezone bucket edge tolerance.
- **Reference:** [docs/methodology.md](methodology.md#5-reconciliation-app-totals-vs-interface-totals) and [docs/per-app-design.md](per-app-design.md#interface-attribution-approximation--known-limits).
- **Table to include:** Comparison of Fluxus vs `nethogs`, eBPF, cgroup v2, and NetworkManager ([docs/methodology.md](methodology.md#6-comparison-with-alternatives)).

### 7. Evaluation, Benchmarks & Packaging
- **Test & benchmark evidence in this repo:**
  - **Scaling benchmark** (`cargo test --test per_app_integration bench_per_app_scaling -- --ignored --nocapture`, recorded in [docs/per-app-design.md](per-app-design.md#measured-scaling--soak-results)):
    - `120` sockets: `4.76 ms` dump, `27.14 ms` cold `/proc`, `0.61 ms` hot resolve/engine, **`5.44 ms`** total hot tick.
    - `1,020` sockets: `6.64 ms` dump, `26.17 ms` cold `/proc`, `5.00 ms` hot resolve/engine, **`11.66 ms`** total hot tick (`< 30 ms` budget).
    - `5,020` sockets: `15.90 ms` dump, `45.59 ms` cold `/proc`, `24.22 ms` hot resolve/engine, **`40.16 ms`** total hot tick; post-test `VmRSS = 5,880 KiB`.
  - **30-minute simulated soak** (`soak_1800_ticks_1000_churning_sockets_stays_bounded`): `1,000` sockets/tick across `2,500` ephemeral apps stayed bounded (`tracked_socket_count <= 1,000`, `session_app_count <= 2,000`).
  - **Automated test suites:** Rust (`88` unit tests + `per_app_integration` + `sampler_integration`) and Frontend (`16` Vitest files, `52` tests).
  - **Release bundle sizes** ([docs/packaging.md](packaging.md)): `.deb` (`5.78 MiB`), `.rpm` (`5.78 MiB`), `.AppImage` (`82.40 MiB`).
- **Missing live measurements to capture before submission (`TODO: measure`):**
  - `TODO: measure` — Exact `curl --http1.1` vs `/proc/net/dev` `"Other"` percentage on your test machine (see [docs/validation.md](validation.md#1-known-size-curl-download-accuracy)).
  - `TODO: measure` — Side-by-side `sudo nethogs -d 1` vs Fluxus throughput table on mixed traffic ([docs/validation.md](validation.md#3-mixed-traffic-comparison-with-nethogs)).
  - `TODO: measure` — Live hidden-to-tray vs visible-window CPU usage (`top`/`pidstat`) and live desktop screenshots (`docs/img/*.png`).
