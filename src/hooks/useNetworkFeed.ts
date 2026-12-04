import { useEffect } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  getSettings,
  getSnapshot,
  getWarnings,
  onNetworkTick,
  onWarning,
} from "@/lib/tauri";
import { applyThemePreference } from "@/lib/theme";
import { useNetworkStore } from "@/store/networkStore";

/**
 * Hydrates initial snapshot, settings, and startup warnings, and subscribes to
 * live `network://tick` and `fluxus://warning` events (StrictMode-safe).
 */
export function useNetworkFeed(): void {
  useEffect(() => {
    let cancelled = false;
    let unlistenTick: UnlistenFn | undefined;
    let unlistenWarning: UnlistenFn | undefined;

    void getSnapshot()
      .then((tick) => {
        if (!cancelled) {
          useNetworkStore.getState().pushTick(tick);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to fetch initial network snapshot:", err);
      });

    void getSettings()
      .then((settings) => {
        if (!cancelled) {
          useNetworkStore.getState().setSettings(settings);
          applyThemePreference(settings.theme);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to load application settings:", err);
      });

    void getWarnings()
      .then((warnings) => {
        if (!cancelled) {
          for (const warning of warnings) {
            useNetworkStore.getState().addWarning(warning);
          }
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to load startup warnings:", err);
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
          unlistenTick = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to network ticks:", err);
      });

    void onWarning((warning) => {
      if (!cancelled) {
        useNetworkStore.getState().addWarning(warning);
      }
    })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlistenWarning = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to backend warnings:", err);
      });

    const staleTimer = window.setInterval(() => {
      useNetworkStore.getState().markStaleIfNeeded();
    }, 1_000);

    return () => {
      cancelled = true;
      window.clearInterval(staleTimer);
      unlistenTick?.();
      unlistenWarning?.();
    };
  }, []);
}
