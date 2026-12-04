import { useEffect } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getSnapshot, onNetworkTick } from "@/lib/tauri";
import { useNetworkStore } from "@/store/networkStore";

/**
 * Hydrates the store from the latest backend snapshot and subscribes to live
 * `network://tick` events for the component's lifetime (StrictMode-safe).
 */
export function useNetworkFeed(): void {
  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;

    void getSnapshot()
      .then((tick) => {
        if (!cancelled) {
          useNetworkStore.getState().pushTick(tick);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to fetch initial network snapshot:", err);
      });

    void onNetworkTick((tick) => {
      if (!cancelled) {
        useNetworkStore.getState().pushTick(tick);
      }
    })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to network ticks:", err);
      });

    const staleTimer = window.setInterval(() => {
      useNetworkStore.getState().markStaleIfNeeded();
    }, 1_000);

    return () => {
      cancelled = true;
      window.clearInterval(staleTimer);
      unlisten?.();
    };
  }, []);
}
