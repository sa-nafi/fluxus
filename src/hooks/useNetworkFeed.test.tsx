import { render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useNetworkFeed } from "@/hooks/useNetworkFeed";
import { useNetworkStore } from "@/store/networkStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";
import type { NetworkTick } from "@/types/generated/NetworkTick";
import type { Settings } from "@/types/generated/Settings";
import type { WarningEvent } from "@/types/generated/WarningEvent";

const mockGetSnapshot = vi.fn();
const mockGetSettings = vi.fn();
const mockGetWarnings = vi.fn();
const mockOnNetworkTick = vi.fn();
const mockOnWarning = vi.fn();
const mockOnSettingsChanged = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getSnapshot: (...args: unknown[]) => mockGetSnapshot(...args),
  getSettings: (...args: unknown[]) => mockGetSettings(...args),
  getWarnings: (...args: unknown[]) => mockGetWarnings(...args),
  onNetworkTick: (...args: unknown[]) => mockOnNetworkTick(...args),
  onWarning: (...args: unknown[]) => mockOnWarning(...args),
  onSettingsChanged: (...args: unknown[]) => mockOnSettingsChanged(...args),
}));

function TestHost() {
  useNetworkFeed();
  return null;
}

describe("useNetworkFeed", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers();
    useNetworkStore.getState().reset();
    useSettingsStore.getState().reset();
    document.documentElement.classList.remove("dark");
    vi.stubGlobal(
      "matchMedia",
      vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    );
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("marks live feed stale after >3s without ticks and cleans up listeners on unmount", async () => {
    const unlistenTick = vi.fn();
    const unlistenWarn = vi.fn();
    const unlistenSettings = vi.fn();
    let emitTick: ((tick: NetworkTick) => void) | undefined;
    let emitWarn: ((w: WarningEvent) => void) | undefined;
    let emitSettings: ((s: Settings) => void) | undefined;

    mockGetSnapshot.mockResolvedValue({
      timestampMs: 0,
      interfaces: [],
      total: { rxBytesPerSec: 0, txBytesPerSec: 0, rxTotal: 0, txTotal: 0 },
    });
    mockGetSettings.mockResolvedValue({ ...DEFAULT_SETTINGS });
    mockGetWarnings.mockResolvedValue([]);
    mockOnNetworkTick.mockImplementation((cb: (tick: NetworkTick) => void) => {
      emitTick = cb;
      return Promise.resolve(unlistenTick);
    });
    mockOnWarning.mockImplementation((cb: (w: WarningEvent) => void) => {
      emitWarn = cb;
      return Promise.resolve(unlistenWarn);
    });
    mockOnSettingsChanged.mockImplementation((cb: (s: Settings) => void) => {
      emitSettings = cb;
      return Promise.resolve(unlistenSettings);
    });

    const { unmount } = render(<TestHost />);
    await vi.advanceTimersByTimeAsync(0);

    emitSettings?.({ ...DEFAULT_SETTINGS, theme: "dark" });
    expect(document.documentElement.classList.contains("dark")).toBe(true);

    emitTick?.({
      timestampMs: 10_000,
      interfaces: [
        {
          name: "eth0",
          rxBytesPerSec: 1_000,
          txBytesPerSec: 500,
          rxTotal: 1_000,
          txTotal: 500,
          isUp: true,
        },
      ],
      total: {
        rxBytesPerSec: 1_000,
        txBytesPerSec: 500,
        rxTotal: 1_000,
        txTotal: 500,
      },
    });
    expect(useNetworkStore.getState().status).toBe("live");

    emitWarn?.({
      code: "STORAGE_WRITE_ERROR",
      message: "Read-only filesystem",
      timestampMs: 10_000,
    });
    expect(useNetworkStore.getState().warnings).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(4_000);
    expect(useNetworkStore.getState().status).toBe("stale");

    unmount();
    expect(unlistenTick).toHaveBeenCalledTimes(1);
    expect(unlistenWarn).toHaveBeenCalledTimes(1);
    expect(unlistenSettings).toHaveBeenCalledTimes(1);
  });
});
