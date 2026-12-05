# System Tray, GNOME AppIndicator & Background Mode

Fluxus uses Tauri v2's `tray-icon` backend (`libayatana-appindicator` / `StatusNotifierItem` on Linux) to provide a monochrome tray icon, live speed/cap status menu items, close-to-tray, and `--minimized` autostart launches.

## Why GNOME Needs an Extension

GNOME Shell removed built-in legacy system tray / StatusNotifier support in GNOME 3.26. Without an extension exposing the `org.kde.StatusNotifierWatcher` D-Bus service, no tray icon can appear on stock GNOME.

### Enabling Tray Support on GNOME

- **Ubuntu / Pop!\_OS:** Install or enable the bundled Ubuntu AppIndicators package:
  ```bash
  sudo apt install gnome-shell-extension-appindicator
  gnome-extensions enable ubuntu-appindicators@ubuntu.com
  ```
- **Fedora / Arch / Other GNOME:** Install **AppIndicator and KStatusNotifierItem Support** (`gnome-shell-extension-appindicator`) from your distribution packages or GNOME Extensions, then log out and back in (or restart GNOME Shell on X11).

### Verifying StatusNotifier Host Support

Run the following command in a terminal to check whether your desktop session currently has a StatusNotifierWatcher registered on the session D-Bus:

```bash
busctl --user list | grep -i StatusNotifier
```

If `org.kde.StatusNotifierWatcher` is listed, Tauri's tray icon can register with your panel.

## Fallback Behavior When Tray Is Unavailable

If no StatusNotifier host is available at startup (or `libayatana-appindicator` cannot initialize):

1. Fluxus logs a warning and continues starting normally — sampling, SQLite persistence, and data cap alerts are **unaffected**.
2. `DiagnosticsInfo.trayAvailable` is set to `false` and a one-time non-blocking warning (`"TRAY_UNAVAILABLE"`) is recorded.
3. `closeToTray` is forced to `false` so clicking the window close button (`×`) exits the application cleanly instead of hiding an unreachable window.
4. In **Settings → General → Desktop & Background**, **Close to tray** and **Start minimized** are disabled with a `"Tray not available on this desktop"` notice. **Launch at login** remains available.

## Background Efficiency (Visible vs. Hidden Mode)

When the main window is hidden to the tray or minimized:

- `run_loop` and `run_apps_loop` continue sampling `/proc/net/dev` and `NETLINK_SOCK_DIAG`, flushing deltas to SQLite every 10 seconds, evaluating data caps and rate alerts, and updating the tray menu (throttled to `>= 900 ms` and skipped when text is unchanged).
- Frontend WebView IPC emissions (`"network://tick"` and `"network://apps"`) are gated off (`should_emit_to_frontend(false)`), eliminating React/uPlot/table re-renders while hidden.
- When the window is shown or restored, Fluxus immediately emits the latest cached `NetworkTick`, `AppsTick`, and `CapStatus[]` snapshots so the UI is current right away.

## Manual Desktop Environment Test Matrix

| Desktop Environment              | Session / Notes                                                           | Tray Icon & Menu                           | Close to Tray                          | Left-Click Toggle  | Status                 |
| -------------------------------- | ------------------------------------------------------------------------- | ------------------------------------------ | -------------------------------------- | ------------------ | ---------------------- |
| **GNOME (without AppIndicator)** | Stock GNOME without `StatusNotifierWatcher`                               | Graceful fallback (`trayAvailable: false`) | Forced off; close button quits cleanly | N/A (fallback)     | **Untested (live DE)** |
| **GNOME (with AppIndicator)**    | GNOME + `appindicatorsupport@rgcjonas.gmail.com` / `ubuntu-appindicators` | Menu items + monochrome icon               | Hides window; `Quit` flushes & exits   | Platform-dependent | **Untested (live DE)** |
| **KDE Plasma**                   | Native `StatusNotifierWatcher` in Plasma panel                            | Menu items + monochrome icon               | Hides window; `Quit` flushes & exits   | Toggles window     | **Untested (live DE)** |
| **XFCE**                         | `xfce4-panel` Status Tray Plugin                                          | Menu items + monochrome icon               | Hides window; `Quit` flushes & exits   | Toggles window     | **Untested (live DE)** |

> Automated unit tests verify `should_hide_on_close`, `should_start_minimized`, `should_emit_to_frontend` visibility gating, `TrayUpdateThrottle` (`900 ms` + diff deduplication), and the disabled Settings UI fallback state when `trayAvailable: false`.
