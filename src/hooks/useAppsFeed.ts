import { useEffect } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getAppsSnapshot, onAppsTick, onWarning } from "@/lib/tauri";
import { useAppsStore } from "@/store/appsStore";
import { useNetworkStore } from "@/store/networkStore";

const SOCK_DIAG_UNAVAILABLE_CODE = "SOCK_DIAG_UNAVAILABLE";

/**
 * Hydrates initial per-app snapshot and subscribes to live `network://apps` ticks
 * and backend `SOCK_DIAG_UNAVAILABLE` warnings (StrictMode-safe).
 */
export function useAppsFeed(): void {
  useEffect(() => {
    let cancelled = false;
    let unlistenApps: UnlistenFn | undefined;
    let unlistenWarn: UnlistenFn | undefined;

    const existingWarnings = useNetworkStore.getState().warnings;
    if (existingWarnings.some((w) => w.code === SOCK_DIAG_UNAVAILABLE_CODE)) {
      useAppsStore.getState().markUnavailable();
    }

    void getAppsSnapshot()
      .then((tick) => {
        if (!cancelled) {
          useAppsStore.getState().pushTick(tick);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to fetch initial apps snapshot:", err);
      });

    void onAppsTick((tick) => {
      if (!cancelled) {
        useAppsStore.getState().pushTick(tick);
      }
    })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlistenApps = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to per-app ticks:", err);
      });

    void onWarning((warning) => {
      if (!cancelled && warning.code === SOCK_DIAG_UNAVAILABLE_CODE) {
        useAppsStore.getState().markUnavailable();
      }
    })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlistenWarn = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to apps warnings:", err);
      });

    const staleTimer = window.setInterval(() => {
      useAppsStore.getState().markStaleIfNeeded();
    }, 1_000);

    return () => {
      cancelled = true;
      window.clearInterval(staleTimer);
      unlistenApps?.();
      unlistenWarn?.();
    };
  }, []);
}
