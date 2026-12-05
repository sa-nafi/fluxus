import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import type { AlertRecord } from "@/types/generated/AlertRecord";
import type { AppUsage } from "@/types/generated/AppUsage";
import type { AppsTick } from "@/types/generated/AppsTick";
import type { CapStatus } from "@/types/generated/CapStatus";
import type { ConnectionFilter } from "@/types/generated/ConnectionFilter";
import type { ConnectionPage } from "@/types/generated/ConnectionPage";
import type { DayUsage } from "@/types/generated/DayUsage";
import type { DbInfo } from "@/types/generated/DbInfo";
import type { DiagnosticsInfo } from "@/types/generated/DiagnosticsInfo";
import type { ExportFormat } from "@/types/generated/ExportFormat";
import type { ExportScope } from "@/types/generated/ExportScope";
import type { InterfaceUsage } from "@/types/generated/InterfaceUsage";
import type { MonthUsage } from "@/types/generated/MonthUsage";
import type { NetworkTick } from "@/types/generated/NetworkTick";
import type { RestoreResult } from "@/types/generated/RestoreResult";
import type { Settings } from "@/types/generated/Settings";
import type { SettingsPatch } from "@/types/generated/SettingsPatch";
import type { TotalUsage } from "@/types/generated/TotalUsage";
import type { UpdateSettingsResult } from "@/types/generated/UpdateSettingsResult";
import type { VacuumResult } from "@/types/generated/VacuumResult";
import type { WarningEvent } from "@/types/generated/WarningEvent";

/** Tauri event emitted once per sampler tick. */
export const NETWORK_TICK_EVENT = "network://tick";
/** Tauri event emitted once per per-app sampler tick. */
export const NETWORK_APPS_EVENT = "network://apps";
/** Tauri event emitted for non-fatal backend warnings. */
export const WARNING_EVENT = "fluxus://warning";
/** Tauri event emitted whenever application settings change. */
export const SETTINGS_CHANGED_EVENT = "settings://changed";
/** Tauri event emitted after each data cap evaluation (`CapStatus[]`). */
export const NETWORK_CAPS_EVENT = "network://caps";
/** Tauri event emitted when a cap threshold or rate alert fires (`AlertRecord`). */
export const FLUXUS_ALERT_EVENT = "fluxus://alert";

/** Returns the most recent network tick, or a zeroed tick if none has been sampled yet. */
export function getSnapshot(): Promise<NetworkTick> {
  return invoke<NetworkTick>("get_snapshot");
}

/** Returns the most recent per-app bandwidth tick, or a zeroed tick if none exists yet. */
export function getAppsSnapshot(): Promise<AppsTick> {
  return invoke<AppsTick>("get_apps_snapshot");
}

/** Sets the active per-app interface scope (`null` = all non-loopback interfaces). */
export function setAppsScope(iface: string | null): Promise<void> {
  return invoke<void>("set_apps_scope", { interface: iface });
}

/**
 * Deprecated: use `updateSettings({ excludeLoopback })` instead.
 * @deprecated
 */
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

/**
 * Deprecated: use `updateSettings({ sampleIntervalMs })` instead.
 * @deprecated
 */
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

/** Subscribes to live `settings://changed` events and returns an unlisten function. */
export function onSettingsChanged(
  cb: (settings: Settings) => void,
): Promise<UnlistenFn> {
  return listen<Settings>(SETTINGS_CHANGED_EVENT, (event) => cb(event.payload));
}

/** Returns persisted application settings. */
export function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

/** Applies a partial settings update, returning the saved `Settings` and any adjusted fields. */
export function updateSettings(
  patch: SettingsPatch,
): Promise<UpdateSettingsResult> {
  return invoke<UpdateSettingsResult>("update_settings", { patch });
}

/** Resets all preferences to backend defaults and returns the resulting `Settings`. */
export function resetSettings(): Promise<Settings> {
  return invoke<Settings>("reset_settings");
}

/** Clears all persisted usage history; requires `confirmationToken === "RESET"`. */
export function resetUsageData(confirmationToken: string): Promise<void> {
  return invoke<void>("reset_usage_data", { confirmationToken });
}

/** Returns SQLite database path, sizes, live per-table row counts, and bucket bounds. */
export function getDbInfo(): Promise<DbInfo> {
  return invoke<DbInfo>("get_db_info");
}

/** Applies configured retention policy immediately and returns deleted row count. */
export function pruneNow(): Promise<number> {
  return invoke<number>("prune_now");
}

/** Runs SQLite `VACUUM` safely in the background and returns before/after byte sizes. */
export function vacuumDb(): Promise<VacuumResult> {
  return invoke<VacuumResult>("vacuum_db");
}

/** Creates a consistent online SQLite backup at `destPath`. */
export function backupDatabase(destPath: string): Promise<void> {
  return invoke<void>("backup_database", { destPath });
}

/** Validates and stages a SQLite backup file to be restored on next application launch. */
export function restoreDatabase(srcPath: string): Promise<RestoreResult> {
  return invoke<RestoreResult>("restore_database", { srcPath });
}

/** Returns privacy-safe runtime and environment diagnostics. */
export function getDiagnostics(): Promise<DiagnosticsInfo> {
  return invoke<DiagnosticsInfo>("get_diagnostics");
}

/** Returns all-time persisted receive and transmit byte totals. */
export function getTotalUsage(): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_total_usage");
}

/** Returns all-time persisted receive and transmit byte totals for a single app. */
export function getAppTotalUsage(
  appId: string,
  iface: string | null = null,
): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_app_total_usage", {
    appId,
    interface: iface,
  });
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
  iface: string | null = null,
): Promise<AppUsage[]> {
  return invoke<AppUsage[]>("get_top_apps", {
    fromMs,
    toMs,
    limit,
    interface: iface,
  });
}

/** Returns total persisted per-app bytes across all apps within `[fromMs, toMs]`. */
export function getAppsRangeTotal(
  fromMs: number,
  toMs: number,
  iface: string | null = null,
): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_apps_range_total", {
    fromMs,
    toMs,
    interface: iface,
  });
}

/** Returns persisted usage for `appId` grouped by local calendar day (`YYYY-MM-DD`). */
export function getAppUsageByDay(
  appId: string,
  fromMs: number,
  toMs: number,
  tzOffsetMinutes: number,
  iface: string | null = null,
): Promise<DayUsage[]> {
  return invoke<DayUsage[]>("get_app_usage_by_day", {
    appId,
    fromMs,
    toMs,
    tzOffsetMinutes,
    interface: iface,
  });
}

/** Exports persisted hourly usage records as CSV or JSON text. */
export function exportUsage(
  format: ExportFormat,
  scope: ExportScope = "interfaces",
  iface: string | null = null,
): Promise<string> {
  return invoke<string>("export_usage", { format, scope, interface: iface });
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

/** Opens the native OS save dialog for backing up the SQLite database. */
export function saveBackupDialog(
  defaultFilename: string,
): Promise<string | null> {
  return save({
    defaultPath: defaultFilename,
    filters: [
      {
        name: "SQLite Database",
        extensions: ["db", "sqlite", "sqlite3"],
      },
    ],
  });
}

/** Opens the native OS file picker for selecting a SQLite backup file to restore. */
export async function openRestoreDialog(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    filters: [
      {
        name: "SQLite Database",
        extensions: ["db", "sqlite", "sqlite3", "bak"],
      },
    ],
  });
  return typeof selected === "string" ? selected : null;
}

/** Writes exported CSV or JSON usage data to `path` via the Rust backend. */
export function writeExportFile(
  path: string,
  format: ExportFormat,
  scope: ExportScope = "interfaces",
  iface: string | null = null,
): Promise<void> {
  return invoke<void>("write_export_file", {
    path,
    format,
    scope,
    interface: iface,
  });
}

/** Returns the latest evaluated data cap statuses. */
export function getCapStatus(): Promise<CapStatus[]> {
  return invoke<CapStatus[]>("get_cap_status");
}

/** Returns up to 200 most recent fired cap and rate alerts. */
export function getAlerts(): Promise<AlertRecord[]> {
  return invoke<AlertRecord[]>("get_alerts");
}

/** Clears all persisted alert history entries, returning the count removed. */
export function clearAlerts(): Promise<number> {
  return invoke<number>("clear_alerts");
}

/** Subscribes to `"network://caps"` events. */
export function onCapsUpdate(
  cb: (statuses: CapStatus[]) => void,
): Promise<UnlistenFn> {
  return listen<CapStatus[]>(NETWORK_CAPS_EVENT, (event) => cb(event.payload));
}

/** Subscribes to `"fluxus://alert"` events. */
export function onAlert(cb: (alert: AlertRecord) => void): Promise<UnlistenFn> {
  return listen<AlertRecord>(FLUXUS_ALERT_EVENT, (event) => cb(event.payload));
}

/** Fetches an on-demand, bounded page of live TCP connections (never persisted or exported). */
export function getConnections(
  filter: ConnectionFilter = {},
): Promise<ConnectionPage> {
  return invoke<ConnectionPage>("get_connections", { filter });
}
