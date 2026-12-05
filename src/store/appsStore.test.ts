import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  IDLE_SESSION_THRESHOLD_BYTES,
  MAX_SPARKLINE_SAMPLES,
  SPARKLINE_EVICT_MS,
  getDisplayedRates,
  selectTableRows,
  useAppsStore,
} from "@/store/appsStore";
import type { AppSample } from "@/types/generated/AppSample";
import type { AppsTick } from "@/types/generated/AppsTick";

const mockSetAppsScope = vi.fn().mockResolvedValue(undefined);

vi.mock("@/lib/tauri", () => ({
  setAppsScope: (...args: unknown[]) => mockSetAppsScope(...args),
}));

function makeApp(overrides: Partial<AppSample> & { appId: string }): AppSample {
  return {
    name: overrides.appId.split("/").pop() ?? overrides.appId,
    exePath: overrides.appId,
    attributed: true,
    rxBytesPerSec: 0,
    txBytesPerSec: 0,
    sessionRx: 0,
    sessionTx: 0,
    connectionCount: 1,
    pids: [100],
    ...overrides,
  };
}

function makeTick(
  timestampMs: number,
  apps: AppSample[],
  other = { rxBytesPerSec: 50, txBytesPerSec: 10 },
  iface: string | null = null,
): AppsTick {
  return {
    timestampMs,
    interface: iface,
    apps,
    other,
    stats: {
      socketsSeen: apps.length,
      socketsAttributed: apps.filter((a) => a.attributed).length,
      collectionMs: 5,
    },
  };
}

describe("appsStore", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useAppsStore.getState().reset();
  });

  it("caps sparkline history at 60 samples and evicts stale apps after 5 minutes", () => {
    const store = useAppsStore.getState();

    for (let i = 0; i < MAX_SPARKLINE_SAMPLES + 10; i += 1) {
      const apps =
        i === 0
          ? [
              makeApp({ appId: "/usr/bin/curl", rxBytesPerSec: i * 100 }),
              makeApp({ appId: "/usr/bin/old", rxBytesPerSec: 10 }),
            ]
          : [makeApp({ appId: "/usr/bin/curl", rxBytesPerSec: i * 100 })];

      store.pushTick(makeTick(1_000 + i * 1_000, apps), 1_000 + i * 1_000);
    }

    let state = useAppsStore.getState();
    expect(state.sparklines["/usr/bin/curl"].samples).toHaveLength(
      MAX_SPARKLINE_SAMPLES,
    );
    expect(state.sparklines["/usr/bin/curl"].samples[0].rx).toBe(1_000);
    expect(state.sparklines["/usr/bin/old"]).toBeDefined();

    // Advance beyond 5 minutes from when `/usr/bin/old` was last seen at 1_000ms
    const staleNow = 1_000 + SPARKLINE_EVICT_MS + 1;
    store.pushTick(
      makeTick(staleNow, [
        makeApp({ appId: "/usr/bin/curl", rxBytesPerSec: 9_999 }),
      ]),
      staleNow,
    );

    state = useAppsStore.getState();
    expect(state.sparklines["/usr/bin/old"]).toBeUndefined();
    expect(state.sparklines["/usr/bin/curl"]).toBeDefined();
  });

  it("sorts and filters rows by search text and hideIdle threshold", () => {
    const store = useAppsStore.getState();
    store.pushTick(
      makeTick(1_000, [
        makeApp({
          appId: "/usr/lib/firefox/firefox",
          name: "Firefox",
          rxBytesPerSec: 500,
          txBytesPerSec: 100,
          sessionRx: 5_000,
        }),
        makeApp({
          appId: "/usr/bin/curl",
          name: "Curl",
          rxBytesPerSec: 2_000,
          txBytesPerSec: 200,
          sessionRx: 20_000,
        }),
        makeApp({
          appId: "/usr/bin/idle-small",
          name: "Idle Small",
          rxBytesPerSec: 0,
          txBytesPerSec: 0,
          sessionRx: IDLE_SESSION_THRESHOLD_BYTES - 1,
        }),
        makeApp({
          appId: "/usr/bin/idle-heavy",
          name: "Idle Heavy",
          rxBytesPerSec: 0,
          txBytesPerSec: 0,
          sessionRx: IDLE_SESSION_THRESHOLD_BYTES,
        }),
      ]),
      1_000,
    );

    // Default sort: total rate desc
    let rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual([
      "Curl",
      "Firefox",
      "Idle Heavy",
      "Idle Small",
    ]);

    // Hide idle hides zero-rate app below 100 KiB, keeps Idle Heavy
    store.setHideIdle(true);
    rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual([
      "Curl",
      "Firefox",
      "Idle Heavy",
    ]);

    // Search filters by exePath as well as name
    store.setHideIdle(false);
    store.setSearch("firefox/firefox");
    rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual(["Firefox"]);

    // Sort by name ascending
    store.setSearch("");
    store.setSort("app", "asc");
    rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual([
      "Curl",
      "Firefox",
      "Idle Heavy",
      "Idle Small",
    ]);
  });

  it("freezes row order while paused or hovered on new ticks", () => {
    const store = useAppsStore.getState();
    store.pushTick(
      makeTick(1_000, [
        makeApp({ appId: "/usr/bin/curl", name: "Curl", rxBytesPerSec: 2_000 }),
        makeApp({
          appId: "/usr/bin/firefox",
          name: "Firefox",
          rxBytesPerSec: 500,
        }),
      ]),
      1_000,
    );

    expect(
      selectTableRows(useAppsStore.getState()).map((r) => r.app.name),
    ).toEqual(["Curl", "Firefox"]);

    // Freeze via paused flag
    store.setPaused(true);
    store.pushTick(
      makeTick(2_000, [
        makeApp({ appId: "/usr/bin/curl", name: "Curl", rxBytesPerSec: 100 }),
        makeApp({
          appId: "/usr/bin/firefox",
          name: "Firefox",
          rxBytesPerSec: 9_000,
        }),
      ]),
      2_000,
    );

    // Order stays Curl -> Firefox even though Firefox is now much faster
    let rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual(["Curl", "Firefox"]);
    expect(rows[1].rxBytesPerSec).toBe(9_000);

    // Unpausing immediately applies current sort order
    store.setPaused(false);
    rows = selectTableRows(useAppsStore.getState());
    expect(rows.map((r) => r.app.name)).toEqual(["Firefox", "Curl"]);

    // Freeze via hover
    store.setHoveringTable(true);
    store.pushTick(
      makeTick(3_000, [
        makeApp({
          appId: "/usr/bin/curl",
          name: "Curl",
          rxBytesPerSec: 20_000,
        }),
        makeApp({
          appId: "/usr/bin/firefox",
          name: "Firefox",
          rxBytesPerSec: 50,
        }),
      ]),
      3_000,
    );
    expect(
      selectTableRows(useAppsStore.getState()).map((r) => r.app.name),
    ).toEqual(["Firefox", "Curl"]);
  });

  it("computes 3-sample smoothed display rates without mutating raw stored values", () => {
    const store = useAppsStore.getState();
    const rates = [100, 200, 300, 600];

    rates.forEach((rx, idx) => {
      store.pushTick(
        makeTick(1_000 * (idx + 1), [
          makeApp({
            appId: "/usr/bin/curl",
            name: "Curl",
            rxBytesPerSec: rx,
            txBytesPerSec: rx / 2,
          }),
        ]),
        1_000 * (idx + 1),
      );
    });

    // Raw mode reports latest sample (600, 300)
    let state = useAppsStore.getState();
    let app = state.latestTick!.apps[0];
    expect(getDisplayedRates(app, state.sparklines, false)).toEqual({
      rxBytesPerSec: 600,
      txBytesPerSec: 300,
    });

    // Smooth mode averages last 3 samples: (200+300+600)/3 = 366.666..., (100+150+300)/3 = 183.333...
    store.setSmooth(true);
    state = useAppsStore.getState();
    app = state.latestTick!.apps[0];
    const smoothed = getDisplayedRates(app, state.sparklines, true);
    expect(smoothed.rxBytesPerSec).toBeCloseTo(1_100 / 3, 5);
    expect(smoothed.txBytesPerSec).toBeCloseTo(550 / 3, 5);

    // Raw stored tick remains untouched
    expect(state.latestTick!.apps[0].rxBytesPerSec).toBe(600);
  });

  it("initializes scope from Live selection, switches independently, and resets charts on scope change", () => {
    const store = useAppsStore.getState();

    // First initialization copies Live interface when non-default
    store.initScopeFromLive("eth0");
    expect(useAppsStore.getState().selectedInterface).toBe("eth0");
    expect(useAppsStore.getState().scopeInitialized).toBe(true);
    expect(mockSetAppsScope).toHaveBeenCalledWith("eth0");

    // Subsequent initScopeFromLive calls do not overwrite independent selection
    store.initScopeFromLive("wlan0");
    expect(useAppsStore.getState().selectedInterface).toBe("eth0");
    expect(mockSetAppsScope).toHaveBeenCalledTimes(1);

    // Accumulate samples under eth0
    store.pushTick(
      makeTick(
        1_000,
        [makeApp({ appId: "/usr/bin/curl", rxBytesPerSec: 500 })],
        { rxBytesPerSec: 20, txBytesPerSec: 5 },
        "eth0",
      ),
      1_000,
    );
    expect(useAppsStore.getState().chartHistory).toHaveLength(1);
    expect(
      useAppsStore.getState().sparklines["/usr/bin/curl"].samples,
    ).toHaveLength(1);

    // Incoming tick for a different interface resets chart/sparkline history
    store.pushTick(
      makeTick(
        2_000,
        [makeApp({ appId: "/usr/bin/curl", rxBytesPerSec: 200 })],
        { rxBytesPerSec: 10, txBytesPerSec: 0 },
        "wlan0",
      ),
      2_000,
    );
    expect(useAppsStore.getState().lastTickInterface).toBe("wlan0");
    expect(useAppsStore.getState().chartHistory).toHaveLength(1);
    expect(useAppsStore.getState().sparklines["/usr/bin/curl"].samples).toEqual(
      [{ rx: 200, tx: 0 }],
    );

    // Switching back to "all" resets chart state and notifies backend with null
    store.setSelectedInterface("all");
    expect(useAppsStore.getState().selectedInterface).toBe("all");
    expect(useAppsStore.getState().chartHistory).toEqual([]);
    expect(useAppsStore.getState().sparklines).toEqual({});
    expect(mockSetAppsScope).toHaveBeenLastCalledWith(null);
  });
});
