use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::menu::{MenuBuilder, MenuItem, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::caps::{AlertManager, NETWORK_CAPS_EVENT};
use crate::models::{CapStatus, NetworkTick};
use crate::sampler::{NETWORK_APPS_EVENT, NETWORK_TICK_EVENT, SamplerHandle};
use crate::settings::SettingsStore;

const TRAY_UPDATE_MIN_INTERVAL: Duration = Duration::from_millis(900);
const TRAY_ICON_BYTES: &[u8] = include_bytes!("../icons/tray-mono.png");

/// Returns `true` when closing the main window should hide to tray instead of quitting.
pub fn should_hide_on_close(close_to_tray: bool, tray_available: bool) -> bool {
    close_to_tray && tray_available
}

/// Returns `true` when the app should remain hidden at startup.
pub fn should_start_minimized(
    start_minimized_setting: bool,
    args: &[String],
    tray_available: bool,
) -> bool {
    let has_flag = args.iter().any(|arg| arg == "--minimized");
    (start_minimized_setting || has_flag) && tray_available
}

/// Formatted dynamic text lines displayed inside the system tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuLines {
    /// Disabled menu item displaying current download throughput.
    pub rx_line: String,
    /// Disabled menu item displaying current upload throughput.
    pub tx_line: String,
    /// Optional disabled menu item displaying the highest-percentage enabled data cap.
    pub cap_line: Option<String>,
}

/// Formats tray menu strings for live rates and the worst enabled data cap (if any).
pub fn format_tray_menu_lines(
    rx_bytes_per_sec: f64,
    tx_bytes_per_sec: f64,
    caps: &[CapStatus],
    cap_names: &HashMap<String, String>,
) -> TrayMenuLines {
    let rx_line = format!("Download: {}", format_rate_compact(rx_bytes_per_sec));
    let tx_line = format!("Upload: {}", format_rate_compact(tx_bytes_per_sec));
    let cap_line = caps
        .iter()
        .max_by(|a, b| a.percent.total_cmp(&b.percent))
        .map(|worst| {
            let name = cap_names
                .get(&worst.cap_id)
                .map(String::as_str)
                .unwrap_or("Data cap");
            format!("{name}: {:.0}%", worst.percent)
        });

    TrayMenuLines {
        rx_line,
        tx_line,
        cap_line,
    }
}

/// Rate-limits and deduplicates tray menu text updates to avoid GTK/DBus menu flicker.
#[derive(Debug)]
pub struct TrayUpdateThrottle {
    min_interval: Duration,
    last_update: Option<Instant>,
    last_lines: Option<TrayMenuLines>,
}

impl TrayUpdateThrottle {
    /// Creates a new [`TrayUpdateThrottle`] with the given minimum update interval.
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last_update: None,
            last_lines: None,
        }
    }

    /// Returns `Some(&TrayMenuLines)` when `min_interval` has elapsed and text changed.
    pub fn prepare_update(&mut self, now: Instant, next: TrayMenuLines) -> Option<&TrayMenuLines> {
        if let Some(prev_at) = self.last_update
            && now.saturating_duration_since(prev_at) < self.min_interval
        {
            return None;
        }
        if self.last_lines.as_ref() == Some(&next) {
            return None;
        }
        self.last_update = Some(now);
        self.last_lines = Some(next);
        self.last_lines.as_ref()
    }
}

/// Manages the optional Linux system tray icon and live-updated menu items.
pub struct TrayController {
    available: AtomicBool,
    toggle_item: Option<MenuItem<Wry>>,
    rx_item: Option<MenuItem<Wry>>,
    tx_item: Option<MenuItem<Wry>>,
    cap_item: Option<MenuItem<Wry>>,
    _tray: Option<TrayIcon<Wry>>,
    throttle: Mutex<TrayUpdateThrottle>,
}

impl std::fmt::Debug for TrayController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayController")
            .field("available", &self.is_available())
            .finish()
    }
}

impl TrayController {
    /// Builds the system tray icon and menu, degrading cleanly if no tray host is available.
    pub fn init(app: &AppHandle, initially_visible: bool) -> Self {
        match Self::try_build(app, initially_visible) {
            Ok(controller) => controller,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "system tray unavailable on this desktop; disabling close-to-tray"
                );
                Self::unavailable()
            }
        }
    }

    /// Returns a no-op [`TrayController`] representing an unavailable tray host.
    pub fn unavailable() -> Self {
        Self {
            available: AtomicBool::new(false),
            toggle_item: None,
            rx_item: None,
            tx_item: None,
            cap_item: None,
            _tray: None,
            throttle: Mutex::new(TrayUpdateThrottle::new(TRAY_UPDATE_MIN_INTERVAL)),
        }
    }

    /// Returns `true` when the tray icon was created successfully.
    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Acquire)
    }

    fn try_build(app: &AppHandle, initially_visible: bool) -> anyhow::Result<Self> {
        let toggle_label = if initially_visible {
            "Hide Fluxus"
        } else {
            "Show Fluxus"
        };
        let toggle_item = MenuItemBuilder::with_id("toggle", toggle_label).build(app)?;
        let rx_item = MenuItemBuilder::with_id("rx_info", "Download: 0 B/s")
            .enabled(false)
            .build(app)?;
        let tx_item = MenuItemBuilder::with_id("tx_info", "Upload: 0 B/s")
            .enabled(false)
            .build(app)?;
        let cap_item = MenuItemBuilder::with_id("cap_info", "No active data caps")
            .enabled(false)
            .build(app)?;
        let quit_item = MenuItemBuilder::with_id("quit", "Quit").build(app)?;

        let menu = MenuBuilder::new(app)
            .item(&toggle_item)
            .separator()
            .item(&rx_item)
            .item(&tx_item)
            .item(&cap_item)
            .separator()
            .item(&quit_item)
            .build()?;

        let icon = tauri::image::Image::from_bytes(TRAY_ICON_BYTES)
            .ok()
            .or_else(|| app.default_window_icon().cloned())
            .ok_or_else(|| anyhow::anyhow!("missing tray icon image"))?;

        let tray = TrayIconBuilder::with_id("fluxus-tray")
            .icon(icon)
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    toggle_main_window(tray.app_handle());
                }
            })
            .on_menu_event(|app_handle, event| match event.id().as_ref() {
                "toggle" => toggle_main_window(app_handle),
                "quit" => quit_app(app_handle),
                _ => {}
            })
            .build(app)?;

        Ok(Self {
            available: AtomicBool::new(true),
            toggle_item: Some(toggle_item),
            rx_item: Some(rx_item),
            tx_item: Some(tx_item),
            cap_item: Some(cap_item),
            _tray: Some(tray),
            throttle: Mutex::new(TrayUpdateThrottle::new(TRAY_UPDATE_MIN_INTERVAL)),
        })
    }

    /// Updates the toggle menu item text to reflect current window visibility.
    pub fn set_window_visible_label(&self, visible: bool) {
        if let Some(item) = &self.toggle_item {
            let label = if visible {
                "Hide Fluxus"
            } else {
                "Show Fluxus"
            };
            let _ = item.set_text(label);
        }
    }

    /// Updates tray speed and cap menu items if `TRAY_UPDATE_MIN_INTERVAL` elapsed and text changed.
    pub fn update_from_tick(&self, app: &AppHandle, tick: &NetworkTick) {
        if !self.is_available() {
            return;
        }

        let caps = app
            .try_state::<std::sync::Arc<AlertManager>>()
            .map(|m| m.latest_cap_statuses())
            .unwrap_or_default();
        let cap_names = app
            .try_state::<std::sync::Arc<SettingsStore>>()
            .and_then(|s| s.get().ok())
            .map(|settings| {
                settings
                    .data_caps
                    .into_iter()
                    .map(|c| (c.id, c.name))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();

        let next = format_tray_menu_lines(
            tick.total.rx_bytes_per_sec,
            tick.total.tx_bytes_per_sec,
            &caps,
            &cap_names,
        );

        let Ok(mut throttle) = self.throttle.lock() else {
            return;
        };
        let Some(lines) = throttle.prepare_update(Instant::now(), next) else {
            return;
        };

        if let Some(rx_item) = &self.rx_item {
            let _ = rx_item.set_text(&lines.rx_line);
        }
        if let Some(tx_item) = &self.tx_item {
            let _ = tx_item.set_text(&lines.tx_line);
        }
        if let Some(cap_item) = &self.cap_item {
            let text = lines.cap_line.as_deref().unwrap_or("No active data caps");
            let _ = cap_item.set_text(text);
        }
    }
}

/// Shows, unminimizes, and focuses the main window, emitting fresh snapshots immediately.
pub fn show_main_window(app: &AppHandle) {
    if let Some(sampler) = app.try_state::<SamplerHandle>() {
        sampler.set_window_visible(true);
    }
    if let Some(tray) = app.try_state::<TrayController>() {
        tray.set_window_visible_label(true);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }

    let emit_app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(sampler) = emit_app.try_state::<SamplerHandle>() {
            let tick = sampler.snapshot().await;
            let _ = emit_app.emit(NETWORK_TICK_EVENT, &tick);
            let apps_tick = sampler.apps_snapshot().await;
            let _ = emit_app.emit(NETWORK_APPS_EVENT, &apps_tick);
        }
        if let Some(alerts) = emit_app.try_state::<std::sync::Arc<AlertManager>>() {
            let caps = alerts.latest_cap_statuses();
            let _ = emit_app.emit(NETWORK_CAPS_EVENT, &caps);
        }
    });
}

/// Hides the main window and disables frontend tick emission while sampling continues.
pub fn hide_main_window(app: &AppHandle) {
    if let Some(sampler) = app.try_state::<SamplerHandle>() {
        sampler.set_window_visible(false);
    }
    if let Some(tray) = app.try_state::<TrayController>() {
        tray.set_window_visible_label(false);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

/// Toggles main window visibility from tray click or menu item.
pub fn toggle_main_window(app: &AppHandle) {
    let is_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if is_visible {
        hide_main_window(app);
    } else {
        show_main_window(app);
    }
}

/// Flushes pending storage deltas and exits the application cleanly.
pub fn quit_app(app: &AppHandle) {
    if let Some(sampler) = app.try_state::<SamplerHandle>() {
        sampler.shutdown();
    }
    app.exit(0);
}

fn format_rate_compact(bytes_per_sec: f64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes_per_sec >= GIB {
        format!("{:.2} GB/s", bytes_per_sec / GIB)
    } else if bytes_per_sec >= MIB {
        format!("{:.2} MB/s", bytes_per_sec / MIB)
    } else if bytes_per_sec >= KIB {
        format!("{:.1} KB/s", bytes_per_sec / KIB)
    } else {
        format!("{:.0} B/s", bytes_per_sec.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CapState;

    #[test]
    fn hide_on_close_and_start_minimized_require_available_tray() {
        assert!(should_hide_on_close(true, true));
        assert!(!should_hide_on_close(true, false));
        assert!(!should_hide_on_close(false, true));

        assert!(should_start_minimized(true, &[], true));
        assert!(should_start_minimized(
            false,
            &["fluxus".into(), "--minimized".into()],
            true
        ));
        assert!(!should_start_minimized(
            true,
            &["--minimized".into()],
            false
        ));
        assert!(!should_start_minimized(false, &[], true));
    }

    #[test]
    fn throttle_gates_frequency_and_skips_duplicate_lines() {
        let mut throttle = TrayUpdateThrottle::new(Duration::from_millis(900));
        let t0 = Instant::now();
        let l1 = TrayMenuLines {
            rx_line: "Download: 1.00 MB/s".into(),
            tx_line: "Upload: 0 B/s".into(),
            cap_line: Some("Monthly cap: 82%".into()),
        };

        assert_eq!(throttle.prepare_update(t0, l1.clone()), Some(&l1));
        // Too soon (< 900ms) -> suppressed
        assert_eq!(
            throttle.prepare_update(
                t0 + Duration::from_millis(500),
                TrayMenuLines {
                    rx_line: "Download: 2.00 MB/s".into(),
                    ..l1.clone()
                }
            ),
            None
        );
        // After 900ms with identical text -> skipped to avoid flicker
        assert_eq!(
            throttle.prepare_update(t0 + Duration::from_millis(1_000), l1.clone()),
            None
        );
        // After 900ms with changed text -> applied
        let l2 = TrayMenuLines {
            rx_line: "Download: 2.50 MB/s".into(),
            ..l1
        };
        assert_eq!(
            throttle.prepare_update(t0 + Duration::from_millis(1_000), l2.clone()),
            Some(&l2)
        );
    }

    #[test]
    fn formats_worst_cap_status_and_rates() {
        let caps = vec![
            CapStatus {
                cap_id: "c1".into(),
                used_bytes: 20,
                limit_bytes: 100,
                percent: 20.0,
                period_start_ms: 0,
                period_end_ms: 100,
                state: CapState::Ok,
                projected_bytes: None,
            },
            CapStatus {
                cap_id: "c2".into(),
                used_bytes: 82,
                limit_bytes: 100,
                percent: 82.0,
                period_start_ms: 0,
                period_end_ms: 100,
                state: CapState::Warning,
                projected_bytes: None,
            },
        ];
        let names = HashMap::from([
            ("c1".into(), "Daily".into()),
            ("c2".into(), "Monthly cap".into()),
        ]);
        let lines = format_tray_menu_lines(2.0 * 1024.0 * 1024.0, 512.0 * 1024.0, &caps, &names);
        assert_eq!(lines.rx_line, "Download: 2.00 MB/s");
        assert_eq!(lines.tx_line, "Upload: 512.0 KB/s");
        assert_eq!(lines.cap_line.as_deref(), Some("Monthly cap: 82%"));
    }
}
