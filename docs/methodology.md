# Networking & Measurement Methodology

This document explains how Fluxus measures interface and per-application network activity on Linux, how deltas are reconciled, and how the design compares to alternative Linux monitoring approaches.

---

## 1. Interface Counters (`/proc/net/dev`)

Fluxus reads `/proc/net/dev` once per sampling tick (`interfaces.rs`), combined with `/sys/class/net/<iface>/operstate` and `carrier` to determine link status (`isUp`).

### Fields and Counter Width

Each interface line in `/proc/net/dev` contains **16 numeric columns** after `<iface>:`:

- Columns `0..7` (Receive): `bytes` (index `0`), `packets`, `errs`, `drop`, `fifo`, `frame`, `compressed`, `multicast`
- Columns `8..15` (Transmit): `bytes` (index `8`), `packets`, `errs`, `drop`, `fifo`, `colls`, `carrier`, `compressed`

On 64-bit Linux kernels, `rx_bytes` and `tx_bytes` are **64-bit unsigned integers (`u64`)**. At 10 Gbps (1.25 GB/s), a `u64` counter takes over **467 years** to wrap around, so 64-bit wraparound does not occur in normal desktop sessions. Counter resets happen on **reboot**, **interface driver reload**, or **virtual interface recreation** (e.g., VPN or container veth teardown).

### Rate Formula and Real Elapsed Time

Instead of assuming a fixed `1.0 s` tick, `RateCalculator` records a monotonic `std::time::Instant` with every sample and computes:

$$\text{rate} = \frac{\text{curr} - \text{prev}}{\Delta t_{\text{secs}}}$$

where $\Delta t_{\text{secs}} = (t_{\text{curr}} - t_{\text{prev}}).\text{as\_secs\_f64}()$. Using `Instant` prevents systematic rate drift when the Tokio timer wakes slightly late under CPU load.

- **Backward counters:** if `curr < prev` (interface reset or driver reload), Fluxus emits a `0` delta and `0.0 B/s` rate for that tick and re-baselines `prev = curr`.
- **Suspend / resume gaps:** if $\Delta t$ exceeds `5 × sample_interval`, Fluxus treats the tick as a suspend/resume gap, emits `0.0 B/s` (avoiding an artificial burst spike), and re-baselines cleanly.
- **Loopback (`"lo"`):** kept in `interfaces` for inspection, excluded from `total` aggregate rates and SQLite persistence by default (`excludeLoopback: true`).

---

## 2. Per-Socket Counters (`NETLINK_SOCK_DIAG`)

Fluxus queries the Linux kernel via `NETLINK_SOCK_DIAG` (`sockdiag.rs`) for `AF_INET` and `AF_INET6` `IPPROTO_TCP` sockets excluding `TCP_LISTEN`, requesting `INET_DIAG_EXT_INFO` (`tcp_info`).

From each socket's `INET_DIAG_INFO` (`struct tcp_info`), Fluxus reads:

- `tcpi_bytes_acked` (byte offset `120`, `u64`) — acknowledged outbound TCP payload bytes (`tx_bytes`)
- `tcpi_bytes_received` (byte offset `128`, `u64`) — received TCP payload bytes (`rx_bytes`)

### Kernel Cookies vs. 4-Tuple Port Identity

A TCP 4-tuple `(src_ip, src_port, dst_ip, dst_port)` is **not** a safe socket identity: when a client closes a connection and the kernel reuses the same ephemeral local port for a new connection to the same server, the 4-tuple collides while the new socket's byte counters start near zero.

Fluxus keys every tracked socket by its **64-bit kernel socket cookie** (`idiag_id.idiag_cookie`, falling back to `idiag_inode` only when `cookie == INET_DIAG_NOCOOKIE = u64::MAX`). A new connection on a reused port receives a distinct cookie, so Fluxus detects the new socket cleanly without false backward-counter resets.

---

## 3. Socket-to-Process Attribution

`NETLINK_SOCK_DIAG` reports socket `idiag_inode` and `idiag_uid`, not PIDs. Fluxus maps inodes to processes in `procmap.rs`:

1. **Inode scan:** Walks `/proc/<pid>/fd/*` symlinks looking for `socket:[<inode>]`.
2. **PID reuse protection:** Reads field 22 (`starttime`, clock ticks since boot) of `/proc/<pid>/stat` only for PIDs owning a requested socket inode, forming `PidKey { pid, start_time }`. If the OS reuses a PID, the new `start_time` produces a distinct `PidKey` and triggers fresh identity resolution.
3. **Rate-limited `/proc` scanning:** Scans for unknown inodes are rate-limited to at most once every `2 s`, with a `30 s` safety-net full rescan, and active + listening inodes are resolved in a single pass per tick so listening-port refreshes do not evict active connection inodes.
4. **App identity (`app_identity.rs`):** Resolves `/proc/<pid>/exe` (stripping `" (deleted)"`), separates interpreter scripts (`python*`, `node`, `java`, `ruby`, `perl`, `bash`, `sh`) via `/proc/<pid>/cmdline`, matches against indexed XDG `.desktop` files for friendly names/icons, and falls back to `/proc/<pid>/comm`.
5. **Permission boundary & UID grouping:** Without root, reading `/proc/<pid>/fd` for processes owned by other users (such as `root` or `systemd-resolve`) fails with `EACCES`. Fluxus skips unreadable `/proc/<pid>/fd` directories silently and groups those sockets by `idiag_uid` (`"root (system)"`, `"system services"`, or username via `/etc/passwd`).

---

## 4. Per-Socket Delta Rules (`per_app.rs`)

| Event | Engine Behavior |
| --- | --- |
| **First tick (baseline)** | Records initial `(rx_bytes, tx_bytes)` with `0` delta so pre-existing connections do not spike session totals at startup. |
| **New socket mid-session** | Socket born after the initial baseline tick counts its full initial `(rx_bytes, tx_bytes)` as its first delta (capturing data transferred between creation and first poll). |
| **Counter decrease** | Emits `0` delta for that tick and re-baselines `prev = curr`. |
| **Closed socket** | Removed from active socket map; the owning app retains its accumulated `session_rx` / `session_tx` total (vanished session apps are capped at `2,000` in memory). |
| **Suspend / resume (`> 5×` interval)** | Emits `0.0 B/s` rates and `0` deltas for that tick, re-baselining all active sockets to prevent artificial spikes on wake. |

---

## 5. Reconciliation: App Totals vs. Interface Totals

Fluxus computes **Other / unattributed** rate as:

$$\text{Other}_{\text{rate}} = \max\left(0,\; \text{InterfaceTotal}_{\text{rate}} - \sum_{\text{app}} \text{App}_{\text{rate}}\right)$$

Per-app TCP sums intentionally differ from `/proc/net/dev` interface totals for five technical reasons:

1. **Protocol overhead:** `tcp_info` counts TCP payload bytes, whereas `/proc/net/dev` counts full Layer-2 frames (Ethernet/IP/TCP headers and TCP retransmissions). During HTTP/1.1 downloads (`curl --http1.1`), [docs/validation.md](validation.md) notes `"Other"` is typically **~3–8%** of interface traffic (live exact measurement: **TODO: measure**).
2. **UDP and QUIC (HTTP/3) traffic:** `NETLINK_SOCK_DIAG` lacks per-socket byte counters for UDP on standard Linux kernels. Browser video streams over QUIC/HTTP/3, DNS queries, VoIP, and gaming traffic appear in interface totals and roll into **Other / unattributed**.
3. **Short-lived TCP sockets:** A connection that opens, transfers data, and closes completely between two 1-second polls disappears before the next netlink dump.
4. **Local-IP interface approximation:** Per-interface app filtering matches each socket's local IP (`getifaddrs`) rather than packet egress. VPN sockets match the tunnel interface (`tun0`/`wg0`) rather than the physical NIC, and unmatched/duplicate local IPs record under `"unknown"` (see [docs/per-app-design.md](per-app-design.md)).
5. **Other-user processes:** Unprivileged `/proc/<pid>/fd` cannot identify root/system daemon PIDs, so they are grouped by UID rather than app name.

---

## 6. Comparison with Alternatives

| Approach | Privileges Needed | Protocol Coverage | Per-App Accuracy | CPU / Overhead | Trade-offs |
| --- | --- | --- | --- | --- | --- |
| **Fluxus (`sock_diag` + `/proc`)** | **None** (unprivileged user) | TCP (`tcp_info`) per app; all L2/L3 in interface totals | High for long-lived TCP; misses sub-poll short sockets & UDP | Low (`11.66 ms` @ 1,020 sockets; `5,880 KiB` RSS after 5k bench) | No packet capture; UDP rolls into *Other*; other users' PIDs grouped by UID |
| **`nethogs` (`libpcap` raw sockets)** | `root` or `CAP_NET_RAW` + `CAP_NET_ADMIN` | TCP + UDP (L2/L3 frame sizes) | Captures short-lived flows too | Higher (per-packet userspace inspection) | Requires elevated privileges; inspects every packet |
| **eBPF (`BPF_PROG_TYPE_CGROUP_SKB` / kprobes)** | `root` or `CAP_BPF` + `CAP_PERFMON` | TCP + UDP + all IP flows | Exact per-packet/cgroup or socket | Very low (in-kernel aggregation) | Requires root/`CAP_BPF` and kernel BTF/eBPF support |
| **cgroup v2 (`memory`/`net_cls` / systemd slices)** | Root / systemd unit integration | Per-cgroup / service slice | Exact per-service when isolated in cgroups | Very low | Groups by systemd/cgroup slice, not arbitrary desktop binaries |
| **NetworkManager / `nmcli` stats** | None | Interface-level only | None (no per-app breakdown) | Minimal | No per-process or socket attribution |
