import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { NetworkTick } from "@/types/generated/NetworkTick";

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
