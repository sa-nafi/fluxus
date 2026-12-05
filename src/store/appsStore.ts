import { create } from "zustand";
import { setAppsScope } from "@/lib/tauri";
import { ALL_INTERFACES_KEY, STALE_THRESHOLD_MS } from "@/store/networkStore";
import { useSettingsStore } from "@/store/settingsStore";
import type { AppSample } from "@/types/generated/AppSample";
import type { AppsTick } from "@/types/generated/AppsTick";

export const MAX_SPARKLINE_SAMPLES = 60;
export const SPARKLINE_EVICT_MS = 5 * 60 * 1_000;
export const MAX_CHART_SAMPLES = 120;
export const IDLE_SESSION_THRESHOLD_BYTES = 100 * 1024;
export const TOP_CHART_APP_COUNT = 5;

export type AppsStatus = "connecting" | "live" | "stale" | "unavailable";
export type AppSortColumn =
  | "app"
  | "rxRate"
  | "txRate"
  | "totalRate"
  | "sessionRx"
  | "sessionTx"
  | "connections";
export type SortDirection = "asc" | "desc";

export interface RatePoint {
  rx: number;
  tx: number;
}

export interface AppSparklineHistory {
  samples: RatePoint[];
  lastSeenAtMs: number;
}

export interface AppsChartSample {
  timestampSec: number;
  otherRate: number;
  byApp: Record<string, number>;
}

export interface DisplayedAppRow {
  app: AppSample;
  rxBytesPerSec: number;
  txBytesPerSec: number;
  sparkline: number[];
}

export interface StackedSeriesMeta {
  key: string;
  label: string;
  isOther: boolean;
  currentRate: number;
}

export interface StackedChartData {
  /** `[timestamps, slot0, slot1, slot2, slot3, slot4, everythingElse]` (cumulative values). */
  data: [number[], number[], number[], number[], number[], number[], number[]];
  series: StackedSeriesMeta[];
}

export interface AppsState {
  latestTick: AppsTick | null;
  lastTickInterface: string | null;
  selectedInterface: string;
  scopeInitialized: boolean;
  status: AppsStatus;
  lastTickAtMs: number | null;
  sparklines: Record<string, AppSparklineHistory>;
  chartHistory: AppsChartSample[];
  search: string;
  sortColumn: AppSortColumn;
  sortDirection: SortDirection;
  hideIdle: boolean;
  smooth: boolean;
  paused: boolean;
  isHoveringTable: boolean;
  expandedAppIds: Record<string, boolean>;
  frozenOrder: string[] | null;
  pushTick: (tick: AppsTick, receivedAtMs?: number) => void;
  initScopeFromLive: (liveInterface: string) => void;
  setSelectedInterface: (iface: string) => void;
  setSort: (column: AppSortColumn, direction?: SortDirection) => void;
  setSearch: (search: string) => void;
  setHideIdle: (hideIdle: boolean) => void;
  setSmooth: (smooth: boolean) => void;
  setPaused: (paused: boolean) => void;
  setHoveringTable: (hovering: boolean) => void;
  toggleExpanded: (appId: string) => void;
  markUnavailable: () => void;
  markStaleIfNeeded: (nowMs?: number) => void;
  reset: () => void;
}

/** Computes displayed rx/tx rates (raw or trailing 3-sample average). */
export function getDisplayedRates(
  app: AppSample,
  sparklines: Record<string, AppSparklineHistory>,
  smooth: boolean,
): { rxBytesPerSec: number; txBytesPerSec: number } {
  if (!smooth) {
    return {
      rxBytesPerSec: app.rxBytesPerSec,
      txBytesPerSec: app.txBytesPerSec,
    };
  }
  const samples = sparklines[app.appId]?.samples;
  if (!samples || samples.length === 0) {
    return {
      rxBytesPerSec: app.rxBytesPerSec,
      txBytesPerSec: app.txBytesPerSec,
    };
  }
  const window = samples.slice(-3);
  let rxSum = 0;
  let txSum = 0;
  for (const pt of window) {
    rxSum += pt.rx;
    txSum += pt.tx;
  }
  return {
    rxBytesPerSec: rxSum / window.length,
    txBytesPerSec: txSum / window.length,
  };
}

export function isOrderFrozen(
  state: Pick<AppsState, "paused" | "isHoveringTable" | "expandedAppIds">,
): boolean {
  return (
    state.paused ||
    state.isHoveringTable ||
    Object.keys(state.expandedAppIds).length > 0
  );
}

function compareApps(
  a: AppSample,
  b: AppSample,
  sortColumn: AppSortColumn,
  sortDirection: SortDirection,
  sparklines: Record<string, AppSparklineHistory>,
  smooth: boolean,
): number {
  const dir = sortDirection === "asc" ? 1 : -1;
  const ratesA = getDisplayedRates(a, sparklines, smooth);
  const ratesB = getDisplayedRates(b, sparklines, smooth);

  let cmp = 0;
  switch (sortColumn) {
    case "app":
      cmp = a.name.localeCompare(b.name);
      break;
    case "rxRate":
      cmp = ratesA.rxBytesPerSec - ratesB.rxBytesPerSec;
      break;
    case "txRate":
      cmp = ratesA.txBytesPerSec - ratesB.txBytesPerSec;
      break;
    case "totalRate":
      cmp =
        ratesA.rxBytesPerSec +
        ratesA.txBytesPerSec -
        (ratesB.rxBytesPerSec + ratesB.txBytesPerSec);
      break;
    case "sessionRx":
      cmp = a.sessionRx - b.sessionRx;
      break;
    case "sessionTx":
      cmp = a.sessionTx - b.sessionTx;
      break;
    case "connections":
      cmp = a.connectionCount - b.connectionCount;
      break;
  }

  if (cmp !== 0) {
    return cmp * dir;
  }

  const totalRateDiff =
    ratesB.rxBytesPerSec +
    ratesB.txBytesPerSec -
    (ratesA.rxBytesPerSec + ratesA.txBytesPerSec);
  if (totalRateDiff !== 0) {
    return totalRateDiff;
  }

  const sessDiff = b.sessionRx + b.sessionTx - (a.sessionRx + a.sessionTx);
  if (sessDiff !== 0) {
    return sessDiff;
  }

  const nameDiff = a.name.localeCompare(b.name);
  if (nameDiff !== 0) {
    return nameDiff;
  }

  return a.appId.localeCompare(b.appId);
}

function computeSortedAppIds(
  state: Pick<
    AppsState,
    "latestTick" | "sortColumn" | "sortDirection" | "sparklines" | "smooth"
  >,
): string[] {
  if (!state.latestTick) {
    return [];
  }
  return [...state.latestTick.apps]
    .sort((a, b) =>
      compareApps(
        a,
        b,
        state.sortColumn,
        state.sortDirection,
        state.sparklines,
        state.smooth,
      ),
    )
    .map((app) => app.appId);
}

const INITIAL_STATE = {
  latestTick: null as AppsTick | null,
  lastTickInterface: null as string | null,
  selectedInterface: ALL_INTERFACES_KEY,
  scopeInitialized: false,
  status: "connecting" as AppsStatus,
  lastTickAtMs: null as number | null,
  sparklines: {} as Record<string, AppSparklineHistory>,
  chartHistory: [] as AppsChartSample[],
  search: "",
  sortColumn: "totalRate" as AppSortColumn,
  sortDirection: "desc" as SortDirection,
  hideIdle: false,
  smooth: false,
  paused: false,
  isHoveringTable: false,
  expandedAppIds: {} as Record<string, boolean>,
  frozenOrder: null as string[] | null,
};

export const useAppsStore = create<AppsState>()((set, get) => ({
  ...INITIAL_STATE,

  pushTick: (tick, receivedAtMs = Date.now()) => {
    // Ignore initial zeroed snapshots emitted before the first real sample completes.
    if (tick.timestampMs <= 0 && tick.apps.length === 0) {
      return;
    }

    set((state) => {
      if (state.status === "unavailable") {
        return state;
      }
      const scopeChanged =
        state.latestTick !== null && state.lastTickInterface !== tick.interface;
      if (state.latestTick?.timestampMs === tick.timestampMs && !scopeChanged) {
        return state;
      }

      const baseSparklines = scopeChanged ? {} : state.sparklines;
      const baseChartHistory = scopeChanged ? [] : state.chartHistory;

      const nextSparklines: Record<string, AppSparklineHistory> = {};
      for (const [id, entry] of Object.entries(baseSparklines)) {
        if (receivedAtMs - entry.lastSeenAtMs <= SPARKLINE_EVICT_MS) {
          nextSparklines[id] = entry;
        }
      }

      const byApp: Record<string, number> = {};

      for (const app of tick.apps) {
        const rate = app.rxBytesPerSec + app.txBytesPerSec;
        if (rate > 0) {
          byApp[app.appId] = rate;
        }

        const prev = nextSparklines[app.appId];
        const prevSamples = prev?.samples ?? [];
        const start =
          prevSamples.length >= MAX_SPARKLINE_SAMPLES
            ? prevSamples.length - MAX_SPARKLINE_SAMPLES + 1
            : 0;
        nextSparklines[app.appId] = {
          samples: [
            ...prevSamples.slice(start),
            { rx: app.rxBytesPerSec, tx: app.txBytesPerSec },
          ],
          lastSeenAtMs: receivedAtMs,
        };
      }

      const nextChartSample: AppsChartSample = {
        timestampSec: tick.timestampMs / 1000,
        otherRate: tick.other.rxBytesPerSec + tick.other.txBytesPerSec,
        byApp,
      };
      const chartStart =
        baseChartHistory.length >= MAX_CHART_SAMPLES
          ? baseChartHistory.length - MAX_CHART_SAMPLES + 1
          : 0;

      // Append any newly discovered apps to frozenOrder so existing rows stay put.
      let nextFrozenOrder = scopeChanged ? null : state.frozenOrder;
      if (nextFrozenOrder !== null) {
        const known = new Set(nextFrozenOrder);
        const newcomers = tick.apps
          .filter((a) => !known.has(a.appId))
          .map((a) => a.appId);
        if (newcomers.length > 0) {
          nextFrozenOrder = [...nextFrozenOrder, ...newcomers];
        }
      }

      return {
        latestTick: tick,
        lastTickInterface: tick.interface,
        status: "live",
        lastTickAtMs: receivedAtMs,
        sparklines: nextSparklines,
        chartHistory: [...baseChartHistory.slice(chartStart), nextChartSample],
        frozenOrder: nextFrozenOrder,
      };
    });
  },

  initScopeFromLive: (liveInterface) => {
    if (get().scopeInitialized) {
      return;
    }
    const normalized = liveInterface || ALL_INTERFACES_KEY;
    set({ selectedInterface: normalized, scopeInitialized: true });
    if (normalized !== ALL_INTERFACES_KEY) {
      void setAppsScope(normalized).catch((err: unknown) => {
        console.error("Failed to initialize apps scope:", err);
      });
    }
  },

  setSelectedInterface: (iface) => {
    const normalized = iface || ALL_INTERFACES_KEY;
    set({
      selectedInterface: normalized,
      scopeInitialized: true,
      sparklines: {},
      chartHistory: [],
      frozenOrder: null,
    });
    void setAppsScope(
      normalized === ALL_INTERFACES_KEY ? null : normalized,
    ).catch((err: unknown) => {
      console.error("Failed to set apps scope:", err);
    });
  },

  setSort: (column, direction) =>
    set((state) => {
      const nextDirection =
        direction ??
        (state.sortColumn === column
          ? state.sortDirection === "desc"
            ? "asc"
            : "desc"
          : column === "app"
            ? "asc"
            : "desc");

      const nextState = {
        ...state,
        sortColumn: column,
        sortDirection: nextDirection,
      };
      return {
        sortColumn: column,
        sortDirection: nextDirection,
        frozenOrder: isOrderFrozen(state)
          ? computeSortedAppIds(nextState)
          : null,
      };
    }),

  setSearch: (search) => set({ search }),

  setHideIdle: (hideIdle) => set({ hideIdle }),

  setSmooth: (smooth) => set({ smooth }),

  setPaused: (paused) =>
    set((state) => {
      const nextFrozen =
        paused ||
        state.isHoveringTable ||
        Object.keys(state.expandedAppIds).length > 0;
      return {
        paused,
        frozenOrder: nextFrozen
          ? (state.frozenOrder ?? computeSortedAppIds(state))
          : null,
      };
    }),

  setHoveringTable: (hovering) =>
    set((state) => {
      const nextFrozen =
        state.paused ||
        hovering ||
        Object.keys(state.expandedAppIds).length > 0;
      return {
        isHoveringTable: hovering,
        frozenOrder: nextFrozen
          ? (state.frozenOrder ?? computeSortedAppIds(state))
          : null,
      };
    }),

  toggleExpanded: (appId) =>
    set((state) => {
      const nextExpanded = { ...state.expandedAppIds };
      if (nextExpanded[appId]) {
        delete nextExpanded[appId];
      } else {
        nextExpanded[appId] = true;
      }
      const nextFrozen =
        state.paused ||
        state.isHoveringTable ||
        Object.keys(nextExpanded).length > 0;
      return {
        expandedAppIds: nextExpanded,
        frozenOrder: nextFrozen
          ? (state.frozenOrder ?? computeSortedAppIds(state))
          : null,
      };
    }),

  markUnavailable: () =>
    set({
      status: "unavailable",
    }),

  markStaleIfNeeded: (nowMs = Date.now()) =>
    set((state) => {
      if (state.status !== "live" || state.lastTickAtMs === null) {
        return state;
      }
      const sampleIntervalMs =
        useSettingsStore.getState().settings.sampleIntervalMs;
      const threshold = Math.max(STALE_THRESHOLD_MS, sampleIntervalMs * 2);
      if (nowMs - state.lastTickAtMs <= threshold) {
        return state;
      }
      return { status: "stale" };
    }),

  reset: () => set({ ...INITIAL_STATE }),
}));

/** Filters, sorts (honoring frozen order while hovered/expanded/paused), and maps visible rows. */
export function selectTableRows(state: AppsState): DisplayedAppRow[] {
  if (!state.latestTick) {
    return [];
  }

  const query = state.search.trim().toLowerCase();
  const filtered = state.latestTick.apps.filter((app) => {
    if (query.length > 0) {
      const matchesName = app.name.toLowerCase().includes(query);
      const matchesPath = (app.exePath ?? "").toLowerCase().includes(query);
      if (!matchesName && !matchesPath) {
        return false;
      }
    }

    if (state.hideIdle) {
      const rates = getDisplayedRates(app, state.sparklines, state.smooth);
      const sessionTotal = app.sessionRx + app.sessionTx;
      if (
        rates.rxBytesPerSec === 0 &&
        rates.txBytesPerSec === 0 &&
        sessionTotal < IDLE_SESSION_THRESHOLD_BYTES
      ) {
        return false;
      }
    }

    return true;
  });

  const frozen = isOrderFrozen(state) ? state.frozenOrder : null;
  let ordered: AppSample[];
  if (frozen) {
    const rank = new Map<string, number>();
    frozen.forEach((id, idx) => rank.set(id, idx));
    ordered = [...filtered].sort((a, b) => {
      const rA = rank.get(a.appId);
      const rB = rank.get(b.appId);
      if (rA !== undefined && rB !== undefined) {
        return rA - rB;
      }
      if (rA !== undefined) {
        return -1;
      }
      if (rB !== undefined) {
        return 1;
      }
      return compareApps(
        a,
        b,
        state.sortColumn,
        state.sortDirection,
        state.sparklines,
        state.smooth,
      );
    });
  } else {
    ordered = [...filtered].sort((a, b) =>
      compareApps(
        a,
        b,
        state.sortColumn,
        state.sortDirection,
        state.sparklines,
        state.smooth,
      ),
    );
  }

  return ordered.map((app) => {
    const rates = getDisplayedRates(app, state.sparklines, state.smooth);
    const sparklineSamples = state.sparklines[app.appId]?.samples ?? [];
    return {
      app,
      rxBytesPerSec: rates.rxBytesPerSec,
      txBytesPerSec: rates.txBytesPerSec,
      sparkline: sparklineSamples.map((pt) => pt.rx + pt.tx),
    };
  });
}

/** Builds cumulative 7-column uPlot data for the top 5 apps by current total rate + "Everything else". */
export function selectStackedChartData(state: AppsState): StackedChartData {
  const apps = state.latestTick?.apps ?? [];
  const topApps = [...apps]
    .sort((a, b) => {
      const diff =
        b.rxBytesPerSec + b.txBytesPerSec - (a.rxBytesPerSec + a.txBytesPerSec);
      if (diff !== 0) {
        return diff;
      }
      const sessDiff = b.sessionRx + b.sessionTx - (a.sessionRx + a.sessionTx);
      if (sessDiff !== 0) {
        return sessDiff;
      }
      return a.appId.localeCompare(b.appId);
    })
    .slice(0, TOP_CHART_APP_COUNT);

  const topIds = topApps.map((a) => a.appId);
  const topIdSet = new Set(topIds);

  const timestamps: number[] = [];
  const s0: number[] = [];
  const s1: number[] = [];
  const s2: number[] = [];
  const s3: number[] = [];
  const s4: number[] = [];
  const sOther: number[] = [];
  const slots = [s0, s1, s2, s3, s4];

  for (const sample of state.chartHistory) {
    timestamps.push(sample.timestampSec);

    let running = 0;
    for (let i = 0; i < TOP_CHART_APP_COUNT; i += 1) {
      const appId = topIds[i];
      const val = appId !== undefined ? (sample.byApp[appId] ?? 0) : 0;
      running += val;
      slots[i].push(running);
    }

    let otherAppsRate = 0;
    for (const [id, rate] of Object.entries(sample.byApp)) {
      if (!topIdSet.has(id)) {
        otherAppsRate += rate;
      }
    }
    sOther.push(running + sample.otherRate + otherAppsRate);
  }

  const series: StackedSeriesMeta[] = [];
  for (let i = 0; i < TOP_CHART_APP_COUNT; i += 1) {
    const app = topApps[i];
    if (app) {
      series.push({
        key: app.appId,
        label: app.name,
        isOther: false,
        currentRate: app.rxBytesPerSec + app.txBytesPerSec,
      });
    } else {
      series.push({
        key: `empty-${i}`,
        label: "",
        isOther: false,
        currentRate: 0,
      });
    }
  }

  const latestOtherTotal = state.latestTick
    ? state.latestTick.other.rxBytesPerSec +
      state.latestTick.other.txBytesPerSec +
      apps
        .filter((a) => !topIdSet.has(a.appId))
        .reduce((acc, a) => acc + a.rxBytesPerSec + a.txBytesPerSec, 0)
    : 0;

  series.push({
    key: "__everything_else__",
    label: "Everything else",
    isOther: true,
    currentRate: latestOtherTotal,
  });

  return {
    data: [timestamps, s0, s1, s2, s3, s4, sOther],
    series,
  };
}
