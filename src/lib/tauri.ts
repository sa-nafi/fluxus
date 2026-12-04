import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import type { DayUsage } from "@/types/generated/DayUsage";
import type { ExportFormat } from "@/types/generated/ExportFormat";
import type { InterfaceUsage } from "@/types/generated/InterfaceUsage";
import type { MonthUsage } from "@/types/generated/MonthUsage";
import type { NetworkTick } from "@/types/generated/NetworkTick";
import type { TotalUsage } from "@/types/generated/TotalUsage";

/** Tauri event emitted once per sampler tick. */
export const NETWORK_TICK_EVENT = "network://tick";

/** Returns the most recent network tick, or a zeroed tick if none has been sampled yet. */
export function getSnapshot(): Promise<NetworkTick> {
  return invoke<NetworkTick>("get_snapshot");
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

/** Returns all-time persisted receive and transmit byte totals. */
export function getTotalUsage(): Promise<TotalUsage> {
  return invoke<TotalUsage>("get_total_usage");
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

/** Exports persisted hourly usage records as CSV or JSON text. */
export function exportUsage(format: ExportFormat): Promise<string> {
  return invoke<string>("export_usage", { format });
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
): Promise<void> {
  return invoke<void>("write_export_file", { path, format });
}
