import { beforeEach, describe, expect, it } from "vitest";
import {
  ALL_INTERFACES_KEY,
  MAX_SAMPLES,
  STALE_THRESHOLD_MS,
  selectCurrentStats,
  selectSeries,
  useNetworkStore,
} from "@/store/networkStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";
import type { NetworkTick } from "@/types/generated/NetworkTick";

function makeTick(
  timestampMs: number,
  eth0: { rxRate: number; txRate: number; rxTotal: number; txTotal: number },
  wlan0?: { rxRate: number; txRate: number; rxTotal: number; txTotal: number },
): NetworkTick {
  const interfaces = [
    {
      name: "eth0",
      rxBytesPerSec: eth0.rxRate,
      txBytesPerSec: eth0.txRate,
      rxTotal: eth0.rxTotal,
      txTotal: eth0.txTotal,
      isUp: true,
    },
  ];

  if (wlan0) {
    interfaces.push({
      name: "wlan0",
      rxBytesPerSec: wlan0.rxRate,
      txBytesPerSec: wlan0.txRate,
      rxTotal: wlan0.rxTotal,
      txTotal: wlan0.txTotal,
      isUp: true,
    });
  }

  return {
    timestampMs,
    interfaces,
    total: {
      rxBytesPerSec: eth0.rxRate + (wlan0?.rxRate ?? 0),
      txBytesPerSec: eth0.txRate + (wlan0?.txRate ?? 0),
      rxTotal: eth0.rxTotal + (wlan0?.rxTotal ?? 0),
      txTotal: eth0.txTotal + (wlan0?.txTotal ?? 0),
    },
  };
}

describe("networkStore", () => {
  beforeEach(() => {
    useNetworkStore.getState().reset();
    useSettingsStore.getState().reset();
  });

  it("ignores zeroed startup snapshot and remains connecting", () => {
    useNetworkStore.getState().pushTick({
      timestampMs: 0,
      interfaces: [],
      total: {
        rxBytesPerSec: 0,
        txBytesPerSec: 0,
        rxTotal: 0,
        txTotal: 0,
      },
    });

    const state = useNetworkStore.getState();
    expect(state.status).toBe("connecting");
    expect(state.latestTick).toBeNull();
    expect(selectSeries(state).timestamps).toHaveLength(0);
  });

  it("caps ring buffer at 120 samples", () => {
    for (let i = 1; i <= MAX_SAMPLES + 15; i += 1) {
      useNetworkStore.getState().pushTick(
        makeTick(i * 1000, {
          rxRate: i,
          txRate: i * 2,
          rxTotal: i,
          txTotal: i,
        }),
        i * 1000,
      );
    }

    const series = selectSeries(useNetworkStore.getState());
    expect(series.timestamps).toHaveLength(MAX_SAMPLES);
    expect(series.timestamps[0]).toBe(16);
    expect(series.timestamps[MAX_SAMPLES - 1]).toBe(MAX_SAMPLES + 15);
    expect(series.rx[0]).toBe(16);
    expect(series.tx[MAX_SAMPLES - 1]).toBe((MAX_SAMPLES + 15) * 2);
  });

  it("computes session totals by diffing kernel counters and handles counter resets", () => {
    const store = useNetworkStore.getState();

    store.pushTick(
      makeTick(
        1000,
        { rxRate: 0, txRate: 0, rxTotal: 10_000, txTotal: 5_000 },
        { rxRate: 0, txRate: 0, rxTotal: 1_000, txTotal: 500 },
      ),
      1000,
    );

    store.pushTick(
      makeTick(
        2000,
        { rxRate: 2_000, txRate: 1_000, rxTotal: 12_000, txTotal: 6_000 },
        { rxRate: 500, txRate: 250, rxTotal: 1_500, txTotal: 750 },
      ),
      2000,
    );

    // Simulate eth0 counter reset to 300/100 while wlan0 keeps growing
    store.pushTick(
      makeTick(
        3000,
        { rxRate: 0, txRate: 0, rxTotal: 300, txTotal: 100 },
        { rxRate: 500, txRate: 250, rxTotal: 2_000, txTotal: 1_000 },
      ),
      3000,
    );

    store.selectInterface("eth0");
    expect(selectCurrentStats(useNetworkStore.getState())).toEqual({
      rxBytesPerSec: 0,
      txBytesPerSec: 0,
      sessionRx: 2_000,
      sessionTx: 1_000,
    });

    store.selectInterface(ALL_INTERFACES_KEY);
    expect(selectCurrentStats(useNetworkStore.getState())).toEqual({
      rxBytesPerSec: 500,
      txBytesPerSec: 250,
      sessionRx: 2_500,
      sessionTx: 1_250,
    });
  });

  it("marks status stale after 3 seconds without ticks and recovers on next tick", () => {
    const store = useNetworkStore.getState();
    store.pushTick(
      makeTick(1000, { rxRate: 100, txRate: 50, rxTotal: 100, txTotal: 50 }),
      10_000,
    );
    expect(useNetworkStore.getState().status).toBe("live");

    store.markStaleIfNeeded(10_000 + STALE_THRESHOLD_MS);
    expect(useNetworkStore.getState().status).toBe("live");

    store.markStaleIfNeeded(10_000 + STALE_THRESHOLD_MS + 1);
    expect(useNetworkStore.getState().status).toBe("stale");

    store.pushTick(
      makeTick(2000, { rxRate: 200, txRate: 100, rxTotal: 300, txTotal: 150 }),
      14_000,
    );
    expect(useNetworkStore.getState().status).toBe("live");
  });

  it("scales stale threshold for slower 2s sample intervals and deduplicates warnings", () => {
    const store = useNetworkStore.getState();
    useSettingsStore.setState({
      settings: {
        ...DEFAULT_SETTINGS,
        sampleIntervalMs: 2_000,
      },
    });
    store.pushTick(
      makeTick(1000, { rxRate: 100, txRate: 50, rxTotal: 100, txTotal: 50 }),
      10_000,
    );

    // 2s * 2 = 4s threshold: 3.5s should still be live
    store.markStaleIfNeeded(13_500);
    expect(useNetworkStore.getState().status).toBe("live");

    store.markStaleIfNeeded(14_001);
    expect(useNetworkStore.getState().status).toBe("stale");

    store.addWarning({
      code: "STORAGE_UNAVAILABLE",
      message: "Disk read-only",
      timestampMs: 1_000,
    });
    store.addWarning({
      code: "STORAGE_UNAVAILABLE",
      message: "Disk read-only",
      timestampMs: 2_000,
    });
    expect(useNetworkStore.getState().warnings).toHaveLength(1);

    store.dismissWarning(0);
    expect(useNetworkStore.getState().warnings).toHaveLength(0);
  });
});
