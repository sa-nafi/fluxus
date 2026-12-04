import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import type { AppSettings } from "@/types/generated/AppSettings";
import type { AppUsage } from "@/types/generated/AppUsage";
import type { AppsTick } from "@/types/generated/AppsTick";
import type { DayUsage } from "@/types/generated/DayUsage";
import type { ExportFormat } from "@/types/generated/ExportFormat";
import type { ExportScope } from "@/types/generated/ExportScope";
import type { InterfaceUsage } from "@/types/generated/InterfaceUsage";
import type { MonthUsage } from "@/types/generated/MonthUsage";
import type { NetworkTick } from "@/types/generated/NetworkTick";
import type { TotalUsage } from "@/types/generated/TotalUsage";
import type { WarningEvent } from "@/types/generated/WarningEvent";

/** Tauri event emitted once per sampler tick. */
export const NETWORK_TICK_EVENT = "network://tick";
/** Tauri event emitted once per per-app sampler tick. */
export const NETWORK_APPS_EVENT = "network://apps";
/** Tauri event emitted for non-fatal backend warnings. */
export const WARNING_EVENT = "fluxus://warning";

/** Returns the most recent network tick, or a zeroed tick if none has been sampled yet. */
export function getSnapshot(): Promise<NetworkTick> {
  return invoke<NetworkTick>("get_snapshot");
}

/** Returns the most recent per-app bandwidth tick, or a zeroed tick if none exists yet. */
export function getAppsSnapshot(): Promise<AppsTick> {
  return invoke<AppsTick>("get_apps_snapshot");
}

/** Updates whether loopback-only TCP sockets are excluded from per-app tracking. */
export function setExcludeLoopback(exclude: boolean): Promise<void> {
  return invoke<void>("set_exclude_loopback", { exclude });
}

/** Fetches a small PNG/SVG data URI icon for `appId`, or `null` if unavailable. */
export function getAppIcon(appId: string): Promise<string | null> {
  return invoke<string | null>("get_app_icon", { appId });
}

/** Forces an immediate refresh of the backend `.desktop` entry index. */
export function refreshDesktopIndex(): Promise<void> {
  return invoke<void>("refresh_desktop_index");
}

/** Returns the sorted list of available network interface names. */
export function listInterfaces(): Promise<string[]> {
  return invoke<string[]>("list_interfaces");
}

/** Updates the sampler interval in milliseconds (clamped server-side to 250..=10000). */
export function setSampleInterval(ms: number): Promise<void> {
  return invoke<void>("set_sample_interval", { ms });
}

/** Subscribes to live `network://tick` events and returns an unlisten function. */
export function onNetworkTick(
  cb: (tick: NetworkTick) => void,
): Promise<UnlistenFn> {
  return listen<NetworkTick>(NETWORK_TICK_EVENT, (event) => cb(event.payload));
}

/** Subscribes to live `network://apps` events and returns an unlisten function. */
export function onAppsTick(cb: (tick: AppsTick) => void): Promise<UnlistenFn> {
  return listen<AppsTick>(NETWORK_APPS_EVENT, (event) => cb(event.payload));
}

/** Returns non-fatal backend warnings recorded since startup. */
export function getWarnings(): Promise<WarningEvent[]> {
  return invoke<WarningEvent[]>("get_warnings");
}

/** Subscribes to live `fluxus://warning` events and returns an unlisten function. */
export function onWarning(
  cb: (warning: WarningEvent) => void,
): Promise<UnlistenFn> {
  return listen<WarningEvent>(WARNING_EVENT, (event) => cb(event.payload));
}

/** Returns persisted application settings. */
export function getSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("get_settings");
}

/** Saves and applies updated application settings. */
export function updateSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>("update_settings", { settings });
}

/** Clears all persisted usage history and unflushed in-memory deltas. */
export function resetUsageData(): Promise<void> {
  return invoke<void>("reset_usage_data");
}

/** Returns all-time persisted receive and transmit byte totals. */
export function getTotalUsage(): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_total_usage");
}

/** Returns all-time persisted receive and transmit byte totals for a single app. */
export function getAppTotalUsage(appId: string): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_app_total_usage", { appId });
}

/** Returns persisted usage grouped by local calendar day (`YYYY-MM-DD`). */
export function getUsageByDay(
  fromMs: number,
  toMs: number,
  tzOffsetMinutes: number,
): Promise<DayUsage[]> {
  return invoke<DayUsage[]>("get_usage_by_day", {
    fromMs,
    toMs,
    tzOffsetMinutes,
  });
}

/** Returns persisted usage grouped by local calendar month (`YYYY-MM`). */
export function getUsageByMonth(
  fromMs: number,
  toMs: number,
  tzOffsetMinutes: number,
): Promise<MonthUsage[]> {
  return invoke<MonthUsage[]>("get_usage_by_month", {
    fromMs,
    toMs,
    tzOffsetMinutes,
  });
}

/** Returns persisted usage grouped by interface within `[fromMs, toMs]`. */
export function getUsageByInterface(
  fromMs: number,
  toMs: number,
): Promise<InterfaceUsage[]> {
  return invoke<InterfaceUsage[]>("get_usage_by_interface", { fromMs, toMs });
}

/** Returns top applications by combined persisted bytes within `[fromMs, toMs]`. */
export function getTopApps(
  fromMs: number,
  toMs: number,
  limit: number,
): Promise<AppUsage[]> {
  return invoke<AppUsage[]>("get_top_apps", { fromMs, toMs, limit });
}

/** Returns total persisted per-app bytes across all apps within `[fromMs, toMs]`. */
export function getAppsRangeTotal(
  fromMs: number,
  toMs: number,
): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_apps_range_total", { fromMs, toMs });
}

/** Returns persisted usage for `appId` grouped by local calendar day (`YYYY-MM-DD`). */
export function getAppUsageByDay(
  appId: string,
  fromMs: number,
  toMs: number,
  tzOffsetMinutes: number,
): Promise<DayUsage[]> {
  return invoke<DayUsage[]>("get_app_usage_by_day", {
    appId,
    fromMs,
    toMs,
    tzOffsetMinutes,
  });
}

/** Exports persisted hourly usage records as CSV or JSON text. */
export function exportUsage(
  format: ExportFormat,
  scope: ExportScope = "interfaces",
): Promise<string> {
  return invoke<string>("export_usage", { format, scope });
}

/** Opens the native OS save dialog for exporting usage data. */
export function saveExportDialog(
  format: ExportFormat,
  defaultFilename: string,
): Promise<string | null> {
  return save({
    defaultPath: defaultFilename,
    filters: [
      {
        name: format === "csv" ? "CSV (Comma Separated)" : "JSON",
        extensions: [format],
      },
    ],
  });
}

/** Writes exported CSV or JSON usage data to `path` via the Rust backend. */
export function writeExportFile(
  path: string,
  format: ExportFormat,
  scope: ExportScope = "interfaces",
): Promise<void> {
  return invoke<void>("write_export_file", { path, format, scope });
}
