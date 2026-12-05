import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  APPS_LIMITATIONS_BANNER_ID,
  DEFAULT_SETTINGS,
  useSettingsStore,
} from "@/store/settingsStore";
import type { Settings } from "@/types/generated/Settings";

const mockGetSettings = vi.fn();
const mockUpdateSettings = vi.fn();
const mockResetSettings = vi.fn();
const mockOnSettingsChanged = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getSettings: (...args: unknown[]) => mockGetSettings(...args),
  updateSettings: (...args: unknown[]) => mockUpdateSettings(...args),
  resetSettings: (...args: unknown[]) => mockResetSettings(...args),
  onSettingsChanged: (...args: unknown[]) => mockOnSettingsChanged(...args),
}));

describe("settingsStore", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSettingsStore.getState().reset();
    document.documentElement.classList.remove("dark");
    window.localStorage.clear();
    vi.stubGlobal(
      "matchMedia",
      vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    );
  });

  it("hydrates from get_settings and applies theme immediately", async () => {
    mockGetSettings.mockResolvedValue({
      ...DEFAULT_SETTINGS,
      theme: "dark",
      sampleIntervalMs: 500,
    });

    await useSettingsStore.getState().hydrate();

    const state = useSettingsStore.getState();
    expect(state.hydrated).toBe(true);
    expect(state.settings.theme).toBe("dark");
    expect(state.settings.sampleIntervalMs).toBe(500);
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("listens to settings://changed and updates theme immediately", async () => {
    let listener: ((s: Settings) => void) | undefined;
    const unlisten = vi.fn();
    mockOnSettingsChanged.mockImplementation((cb: (s: Settings) => void) => {
      listener = cb;
      return Promise.resolve(unlisten);
    });

    const stop = await useSettingsStore.getState().subscribe();
    listener?.({ ...DEFAULT_SETTINGS, theme: "dark", excludeLoopback: false });

    expect(useSettingsStore.getState().settings.excludeLoopback).toBe(false);
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    stop();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("applies optimistic update and rolls back state and theme on error", async () => {
    useSettingsStore.setState({
      settings: {
        ...DEFAULT_SETTINGS,
        theme: "light",
        sampleIntervalMs: 1_000,
      },
      hydrated: true,
    });

    let rejectUpdate: ((err: Error) => void) | undefined;
    mockUpdateSettings.mockImplementation(
      () =>
        new Promise((_, reject) => {
          rejectUpdate = reject;
        }),
    );

    const promise = useSettingsStore
      .getState()
      .updateSettings({ theme: "dark", sampleIntervalMs: 500 });

    // Optimistic state and dark class applied immediately
    expect(useSettingsStore.getState().settings.theme).toBe("dark");
    expect(useSettingsStore.getState().settings.sampleIntervalMs).toBe(500);
    expect(document.documentElement.classList.contains("dark")).toBe(true);

    rejectUpdate?.(new Error("Disk read-only"));
    await expect(promise).rejects.toThrow("Disk read-only");

    // Rolled back to previous light theme and 1000ms interval
    const rolledBack = useSettingsStore.getState();
    expect(rolledBack.settings.theme).toBe("light");
    expect(rolledBack.settings.sampleIntervalMs).toBe(1_000);
    expect(rolledBack.error).toBe("Disk read-only");
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("records adjusted fields and deduplicates dismissed banners", async () => {
    mockUpdateSettings.mockResolvedValueOnce({
      settings: {
        ...DEFAULT_SETTINGS,
        dismissedBanners: [APPS_LIMITATIONS_BANNER_ID],
      },
      adjusted: [
        { field: "sampleIntervalMs", reason: "Clamped to 250..=10000 ms" },
      ],
    });

    await useSettingsStore.getState().dismissBanner(APPS_LIMITATIONS_BANNER_ID);
    await useSettingsStore.getState().dismissBanner(APPS_LIMITATIONS_BANNER_ID);

    expect(mockUpdateSettings).toHaveBeenCalledTimes(1);
    expect(useSettingsStore.getState().lastAdjusted).toHaveLength(1);
  });
});
