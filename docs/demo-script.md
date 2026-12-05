# 5-Minute Live Demo Script

This script walks through a live demonstration of Fluxus for a Computer Networks lab evaluation.

---

## Pre-Demo Setup (2 minutes before)

1. Launch Fluxus:
   ```bash
   fluxus   # or: npm run tauri dev
   ```
2. Confirm **Settings → General → Exclude loopback** is **ON** for external tests (or toggle **OFF** right before the `iperf3` localhost step).
3. Open a terminal alongside the Fluxus window.

---

## Minute 0:00 – 1:00 | Live Dashboard & `/proc/net/dev` Rates

1. Show the **Live** tab (`All interfaces`).
2. Start a steady external HTTP/1.1 download:
   ```bash
   curl --http1.1 -o /dev/null https://speed.hetzner.de/100MB.bin
   ```
3. **Point at on screen:**
   - Download speed card jumps immediately; the rolling 2-minute `uPlot` area chart traces the throughput.
   - Mention that rates are computed from real elapsed `Instant` deltas over `/proc/net/dev` 64-bit byte counters.
4. Switch the interface dropdown to your active NIC (e.g., `wlan0` or `eth0`) and back to **All interfaces**.

---

## Minute 1:00 – 2:15 | Per-App Attribution (`NETLINK_SOCK_DIAG` + `/proc`)

1. Switch to the **Apps** tab while `curl` is still running (or re-run a quick download).
2. **Point at on screen:**
   - `curl` rises to the top of the stacked Top-5 chart and **Apps** table within 1–2 seconds.
   - Hover over the `curl` row to show **hover-freeze** (row order stays stable under the cursor), then expand the row to reveal PID, executable path (`/usr/bin/curl`), and all-time usage.
   - Point at the **Other / unattributed** footer row (small `~3–8%` overhead during HTTP/1.1 due to L2/IP/TCP headers).
3. *(Optional QUIC contrast)* Play a high-bitrate YouTube video in Chrome/Firefox (HTTP/3 over UDP 443) and show that QUIC traffic appears in **Live** and rolls into **Other / unattributed** on **Apps** because `NETLINK_SOCK_DIAG` only provides per-socket byte counters for TCP.

---

## Minute 2:15 – 3:15 | Loopback `iperf3` Test (Optional)

1. In **Settings → General**, temporarily turn **Exclude loopback** **OFF**.
2. Run a 10-second `iperf3` loopback test:
   ```bash
   iperf3 -s -1 &
   iperf3 -c 127.0.0.1 -t 10
   ```
3. **Point at on screen:**
   - `iperf3` appears in **Apps** and **Live** (`lo`) with high throughput; turn **Exclude loopback** back **ON** afterward.

---

## Minute 3:15 – 4:15 | Connection Inspector & Privacy Boundary

1. On the **Apps** tab, click **View connections** inside an expanded app row (or click the **Connections** tab directly).
2. **Point at on screen:**
   - The **"Connection details are live only and are never saved"** banner.
   - Live TCP sockets with `ESTABLISHED` / `TIME_WAIT` badges, local/remote `ip:port`, service name (`https`, `ssh`, etc. from embedded table + `/etc/services`), per-socket rates, and age.
   - Open the collapsible **TCP States** explainer and demonstrate the read-only **Copy ip:port** action.

---

## Minute 4:15 – 5:00 | History, Data Caps & Export

1. Open **History → Interfaces** and **History → Apps** to show persistent hourly buckets surviving across ticks/restarts, and click an app for its daily drill-down modal.
2. Open the header **Alerts** popover (or **Settings → Alerts**) to show a configured data cap / rate rule.
3. Show **Settings → Privacy** (confirming zero remote IPs/hostnames in SQLite) and **Settings → Data** (`Backup` / `Export`).

---

## Demo-Day Troubleshooting

- **Pre-seed History before the demo:** If presenting on a fresh machine, run `curl` or `python3 scripts/socket_load.py --count 200 --duration 20` (with **Exclude loopback** off briefly) for ~15 seconds and wait for the 10-second SQLite flush so **History** charts are populated before the talk.
- **Noisy desktop notifications:** Toggle **Settings → Alerts → Desktop notifications** **OFF**; alerts still appear cleanly in-app via `"fluxus://alert"` toasts and the header Alerts popover.
- **No tray icon on GNOME:** Stock GNOME hides tray icons without the AppIndicator extension (see [docs/tray-and-gnome.md](tray-and-gnome.md)); Fluxus falls back cleanly with close-button quit enabled.
- **No internet / slow Wi-Fi:** Use the `iperf3 -c 127.0.0.1` loopback test (with **Exclude loopback** off) or `python3 scripts/socket_load.py --count 200 --duration 30` so all traffic stays local.
- **Optional `ping -f` (ICMP flood):** Only run `sudo ping -f -c 500 127.0.0.1` if permitted on the test host; ICMP traffic appears in **Live** (`lo` when loopback is included) and in **Other / unattributed** on **Apps** (since it is not TCP).
