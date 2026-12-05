import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  getSettings,
  onSettingsChanged,
  resetSettings as ipcResetSettings,
  updateSettings as ipcUpdateSettings,
} from "@/lib/tauri";
import { applyThemePreference } from "@/lib/theme";
import type { FieldAdjustment } from "@/types/generated/FieldAdjustment";
import type { Settings } from "@/types/generated/Settings";
import type { SettingsPatch } from "@/types/generated/SettingsPatch";

/** Banner ID for the Phase 2 per-app TCP/UDP limitations notice. */
export const APPS_LIMITATIONS_BANNER_ID = "apps_limitations";

export const DEFAULT_SETTINGS: Settings = {
  version: 1,
  sampleIntervalMs: 1_000,
  theme: "system",
  excludeLoopback: true,
  retentionDays: null,
  timezone: "auto",
  closeToTray: false,
  startMinimized: false,
  autostart: false,
  notificationsEnabled: true,
  dismissedBanners: [],
  billingCycleDay: 1,
  weekStart: "monday",
  dataCaps: [],
  alertRules: [],
  reverseDnsEnabled: false,
};

export interface SettingsState {
  settings: Settings;
  hydrated: boolean;
  updating: boolean;
  error: string | null;
  lastAdjusted: FieldAdjustment[];
  hydrate: () => Promise<void>;
  subscribe: () => Promise<UnlistenFn>;
  updateSettings: (patch: SettingsPatch) => Promise<Settings>;
  resetSettings: () => Promise<Settings>;
  dismissBanner: (bannerId: string) => Promise<void>;
  clearError: () => void;
  reset: () => void;
}

function mergePatch(current: Settings, patch: SettingsPatch): Settings {
  return {
    ...current,
    ...(patch.sampleIntervalMs !== undefined
      ? { sampleIntervalMs: patch.sampleIntervalMs }
      : {}),
    ...(patch.theme !== undefined ? { theme: patch.theme } : {}),
    ...(patch.excludeLoopback !== undefined
      ? { excludeLoopback: patch.excludeLoopback }
      : {}),
    ...(patch.retentionDays !== undefined
      ? { retentionDays: patch.retentionDays }
      : {}),
    ...(patch.timezone !== undefined ? { timezone: patch.timezone } : {}),
    ...(patch.closeToTray !== undefined
      ? { closeToTray: patch.closeToTray }
      : {}),
    ...(patch.startMinimized !== undefined
      ? { startMinimized: patch.startMinimized }
      : {}),
    ...(patch.autostart !== undefined ? { autostart: patch.autostart } : {}),
    ...(patch.notificationsEnabled !== undefined
      ? { notificationsEnabled: patch.notificationsEnabled }
      : {}),
    ...(patch.dismissedBanners !== undefined
      ? { dismissedBanners: patch.dismissedBanners }
      : {}),
    ...(patch.billingCycleDay !== undefined
      ? { billingCycleDay: patch.billingCycleDay }
      : {}),
    ...(patch.weekStart !== undefined ? { weekStart: patch.weekStart } : {}),
    ...(patch.dataCaps !== undefined ? { dataCaps: patch.dataCaps } : {}),
    ...(patch.alertRules !== undefined ? { alertRules: patch.alertRules } : {}),
    ...(patch.reverseDnsEnabled !== undefined
      ? { reverseDnsEnabled: patch.reverseDnsEnabled }
      : {}),
  };
}

const INITIAL_STATE = {
  settings: DEFAULT_SETTINGS,
  hydrated: false,
  updating: false,
  error: null as string | null,
  lastAdjusted: [] as FieldAdjustment[],
};

export const useSettingsStore = create<SettingsState>()((set, get) => ({
  ...INITIAL_STATE,

  hydrate: async () => {
    try {
      const settings = await getSettings();
      applyThemePreference(settings.theme);
      set({ settings, hydrated: true, error: null });
    } catch (err: unknown) {
      const message =
        err instanceof Error ? err.message : "Failed to load settings";
      set({ error: message });
      throw err;
    }
  },

  subscribe: async () => {
    return onSettingsChanged((next) => {
      applyThemePreference(next.theme);
      set({ settings: next, hydrated: true });
    });
  },

  updateSettings: async (patch) => {
    const previous = get().settings;
    const optimistic = mergePatch(previous, patch);

    if (optimistic.theme !== previous.theme) {
      applyThemePreference(optimistic.theme);
    }
    set({
      settings: optimistic,
      updating: true,
      error: null,
      lastAdjusted: [],
    });

    try {
      const result = await ipcUpdateSettings(patch);
      applyThemePreference(result.settings.theme);
      set({
        settings: result.settings,
        hydrated: true,
        updating: false,
        error: null,
        lastAdjusted: result.adjusted,
      });
      return result.settings;
    } catch (err: unknown) {
      // Roll back optimistic state and theme on backend failure.
      applyThemePreference(previous.theme);
      const message =
        err instanceof Error ? err.message : "Failed to save settings";
      set({
        settings: previous,
        updating: false,
        error: message,
      });
      throw err;
    }
  },

  resetSettings: async () => {
    const previous = get().settings;
    set({ updating: true, error: null, lastAdjusted: [] });
    try {
      const defaults = await ipcResetSettings();
      applyThemePreference(defaults.theme);
      set({
        settings: defaults,
        hydrated: true,
        updating: false,
        error: null,
      });
      return defaults;
    } catch (err: unknown) {
      applyThemePreference(previous.theme);
      const message =
        err instanceof Error ? err.message : "Failed to reset settings";
      set({
        settings: previous,
        updating: false,
        error: message,
      });
      throw err;
    }
  },

  dismissBanner: async (bannerId) => {
    const current = get().settings.dismissedBanners;
    if (current.includes(bannerId)) {
      return;
    }
    await get().updateSettings({
      dismissedBanners: [...current, bannerId],
    });
  },

  clearError: () => set({ error: null }),

  reset: () => set({ ...INITIAL_STATE }),
}));
