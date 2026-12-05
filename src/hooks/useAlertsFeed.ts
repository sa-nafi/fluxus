import { useEffect } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { useAlertsStore } from "@/store/alertsStore";

/** Hydrates initial cap statuses and alert history, and subscribes to live cap/alert events. */
export function useAlertsFeed(): void {
  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;

    void useAlertsStore.getState().hydrate();
    void useAlertsStore
      .getState()
      .subscribe()
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to subscribe to cap/alert events:", err);
      });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);
}
