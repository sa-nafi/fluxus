import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  clearAlerts as ipcClearAlerts,
  getAlerts,
  getCapStatus,
  onAlert,
  onCapsUpdate,
} from "@/lib/tauri";
import type { AlertRecord } from "@/types/generated/AlertRecord";
import type { CapStatus } from "@/types/generated/CapStatus";

const MAX_VISIBLE_TOASTS = 5;

export interface AlertsState {
  capStatuses: CapStatus[];
  alerts: AlertRecord[];
  toasts: AlertRecord[];
  loading: boolean;
  hydrated: boolean;
  hydrate: () => Promise<void>;
  subscribe: () => Promise<UnlistenFn>;
  pushAlert: (alert: AlertRecord) => void;
  setCapStatuses: (statuses: CapStatus[]) => void;
  dismissToast: (id: string) => void;
  clearAlerts: () => Promise<void>;
  reset: () => void;
}

const INITIAL_STATE = {
  capStatuses: [] as CapStatus[],
  alerts: [] as AlertRecord[],
  toasts: [] as AlertRecord[],
  loading: false,
  hydrated: false,
};

export const useAlertsStore = create<AlertsState>()((set) => ({
  ...INITIAL_STATE,

  hydrate: async () => {
    set({ loading: true });
    try {
      const [capStatuses, alerts] = await Promise.all([
        getCapStatus(),
        getAlerts(),
      ]);
      set({ capStatuses, alerts, loading: false, hydrated: true });
    } catch (err: unknown) {
      console.error("Failed to hydrate caps and alerts:", err);
      set({ loading: false });
    }
  },

  subscribe: async () => {
    const [unlistenCaps, unlistenAlert] = await Promise.all([
      onCapsUpdate((statuses) => {
        set({ capStatuses: statuses });
      }),
      onAlert((alert) => {
        set((state) => {
          const alerts = state.alerts.some((a) => a.id === alert.id)
            ? state.alerts
            : [alert, ...state.alerts].slice(0, 200);
          const toasts = state.toasts.some((t) => t.id === alert.id)
            ? state.toasts
            : [...state.toasts, alert].slice(-MAX_VISIBLE_TOASTS);
          return { alerts, toasts };
        });
      }),
    ]);

    return () => {
      unlistenCaps();
      unlistenAlert();
    };
  },

  pushAlert: (alert) =>
    set((state) => ({
      alerts: state.alerts.some((a) => a.id === alert.id)
        ? state.alerts
        : [alert, ...state.alerts].slice(0, 200),
      toasts: state.toasts.some((t) => t.id === alert.id)
        ? state.toasts
        : [...state.toasts, alert].slice(-MAX_VISIBLE_TOASTS),
    })),

  setCapStatuses: (capStatuses) => set({ capStatuses }),

  dismissToast: (id) =>
    set((state) => ({
      toasts: state.toasts.filter((t) => t.id !== id),
    })),

  clearAlerts: async () => {
    await ipcClearAlerts();
    set({ alerts: [] });
  },

  reset: () => set({ ...INITIAL_STATE }),
}));
