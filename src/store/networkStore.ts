import { create } from "zustand";
import type { AppSettings } from "@/types/generated/AppSettings";
import type { InterfaceSample } from "@/types/generated/InterfaceSample";
import type { NetworkTick } from "@/types/generated/NetworkTick";
import type { WarningEvent } from "@/types/generated/WarningEvent";

/** Maximum number of 1 Hz samples retained per series (2 minutes). */
export const MAX_SAMPLES = 120;
/** Minimum elapsed time without a tick before connection status becomes `"stale"`. */
export const STALE_THRESHOLD_MS = 3_000;
/** Key representing the non-loopback aggregate series. */
export const ALL_INTERFACES_KEY = "all";
const MAX_WARNINGS = 10;

export type ConnectionStatus = "connecting" | "live" | "stale";

export interface SeriesBuffer {
  /** Unix timestamps in seconds (for uPlot time scale). */
  timestamps: number[];
  /** Receive throughput series in bytes/sec. */
  rx: number[];
  /** Transmit throughput series in bytes/sec. */
  tx: number[];
}

export interface SessionTotal {
  rx: number;
  tx: number;
}

export interface CurrentStats {
  rxBytesPerSec: number;
  txBytesPerSec: number;
  sessionRx: number;
  sessionTx: number;
}

interface CounterCheckpoint {
  rxTotal: number;
  txTotal: number;
}

export interface NetworkState {
  latestTick: NetworkTick | null;
  selectedInterface: string;
  seriesByKey: Record<string, SeriesBuffer>;
  sessionTotals: Record<string, SessionTotal>;
  previousTotals: Record<string, CounterCheckpoint>;
  status: ConnectionStatus;
  lastTickAtMs: number | null;
  settings: AppSettings;
  warnings: WarningEvent[];
  pushTick: (tick: NetworkTick, receivedAtMs?: number) => void;
  selectInterface: (name: string) => void;
  markStaleIfNeeded: (nowMs?: number) => void;
  setSettings: (settings: AppSettings) => void;
  addWarning: (warning: WarningEvent) => void;
  dismissWarning: (index: number) => void;
  reset: () => void;
}

const EMPTY_SERIES: SeriesBuffer = { timestamps: [], rx: [], tx: [] };
const ZERO_STATS: CurrentStats = {
  rxBytesPerSec: 0,
  txBytesPerSec: 0,
  sessionRx: 0,
  sessionTx: 0,
};
const DEFAULT_SETTINGS: AppSettings = {
  sampleIntervalMs: 1_000,
  theme: "system",
  appsBannerDismissed: false,
};

function appendSample(
  prev: SeriesBuffer | undefined,
  timestampSec: number,
  rx: number,
  tx: number,
): SeriesBuffer {
  const base = prev ?? EMPTY_SERIES;
  const start =
    base.timestamps.length >= MAX_SAMPLES
      ? base.timestamps.length - MAX_SAMPLES + 1
      : 0;

  return {
    timestamps: [...base.timestamps.slice(start), timestampSec],
    rx: [...base.rx.slice(start), rx],
    tx: [...base.tx.slice(start), tx],
  };
}

// Compute session totals by diffing cumulative kernel byte counters (`rxTotal` / `txTotal`)
// from the first real tick seen rather than integrating `rate * elapsed`:
// - Kernel byte counters are exact integer totals, avoiding floating-point integration drift
//   and timing jitter across delayed or skipped ticks.
// - Accumulating non-negative per-tick counter deltas equals `current - first` while monotonic,
//   and safely clamps to 0 delta if a NIC counter resets or wraps mid-session.
function updateSessionTotals(
  key: string,
  rxTotal: number,
  txTotal: number,
  prevCheckpoints: Record<string, CounterCheckpoint>,
  prevSessions: Record<string, SessionTotal>,
  nextCheckpoints: Record<string, CounterCheckpoint>,
  nextSessions: Record<string, SessionTotal>,
): void {
  const prev = prevCheckpoints[key];
  const accumulated = prevSessions[key] ?? { rx: 0, tx: 0 };

  if (!prev) {
    nextCheckpoints[key] = { rxTotal, txTotal };
    nextSessions[key] = accumulated;
    return;
  }

  const rxDelta = rxTotal >= prev.rxTotal ? rxTotal - prev.rxTotal : 0;
  const txDelta = txTotal >= prev.txTotal ? txTotal - prev.txTotal : 0;

  nextCheckpoints[key] = { rxTotal, txTotal };
  nextSessions[key] = {
    rx: accumulated.rx + rxDelta,
    tx: accumulated.tx + txDelta,
  };
}

const INITIAL_STATE = {
  latestTick: null as NetworkTick | null,
  selectedInterface: ALL_INTERFACES_KEY,
  seriesByKey: {} as Record<string, SeriesBuffer>,
  sessionTotals: {} as Record<string, SessionTotal>,
  previousTotals: {} as Record<string, CounterCheckpoint>,
  status: "connecting" as ConnectionStatus,
  lastTickAtMs: null as number | null,
  settings: DEFAULT_SETTINGS,
  warnings: [] as WarningEvent[],
};

export const useNetworkStore = create<NetworkState>()((set) => ({
  ...INITIAL_STATE,

  pushTick: (tick, receivedAtMs = Date.now()) => {
    // Ignore empty zeroed snapshots emitted before the first real sample completes.
    if (tick.timestampMs <= 0 && tick.interfaces.length === 0) {
      return;
    }

    set((state) => {
      // Avoid duplicate timestamps if snapshot hydration and the first event collide.
      if (state.latestTick?.timestampMs === tick.timestampMs) {
        return state;
      }

      const timestampSec = tick.timestampMs / 1000;
      const nextSeries: Record<string, SeriesBuffer> = {
        ...state.seriesByKey,
        [ALL_INTERFACES_KEY]: appendSample(
          state.seriesByKey[ALL_INTERFACES_KEY],
          timestampSec,
          tick.total.rxBytesPerSec,
          tick.total.txBytesPerSec,
        ),
      };

      const nextCheckpoints: Record<string, CounterCheckpoint> = {
        ...state.previousTotals,
      };
      const nextSessions: Record<string, SessionTotal> = {
        ...state.sessionTotals,
      };

      updateSessionTotals(
        ALL_INTERFACES_KEY,
        tick.total.rxTotal,
        tick.total.txTotal,
        state.previousTotals,
        state.sessionTotals,
        nextCheckpoints,
        nextSessions,
      );

      for (const iface of tick.interfaces) {
        nextSeries[iface.name] = appendSample(
          state.seriesByKey[iface.name],
          timestampSec,
          iface.rxBytesPerSec,
          iface.txBytesPerSec,
        );
        updateSessionTotals(
          iface.name,
          iface.rxTotal,
          iface.txTotal,
          state.previousTotals,
          state.sessionTotals,
          nextCheckpoints,
          nextSessions,
        );
      }

      return {
        latestTick: tick,
        seriesByKey: nextSeries,
        previousTotals: nextCheckpoints,
        sessionTotals: nextSessions,
        status: "live",
        lastTickAtMs: receivedAtMs,
      };
    });
  },

  selectInterface: (name) => set({ selectedInterface: name }),

  markStaleIfNeeded: (nowMs = Date.now()) =>
    set((state) => {
      const threshold = Math.max(
        STALE_THRESHOLD_MS,
        state.settings.sampleIntervalMs * 2,
      );
      if (
        state.status !== "live" ||
        state.lastTickAtMs === null ||
        nowMs - state.lastTickAtMs <= threshold
      ) {
        return state;
      }
      return { status: "stale" };
    }),

  setSettings: (settings) => set({ settings }),

  addWarning: (warning) =>
    set((state) => {
      const exists = state.warnings.some(
        (w) => w.code === warning.code && w.message === warning.message,
      );
      if (exists) {
        return state;
      }
      const next = [...state.warnings, warning];
      return {
        warnings:
          next.length > MAX_WARNINGS
            ? next.slice(next.length - MAX_WARNINGS)
            : next,
      };
    }),

  dismissWarning: (index) =>
    set((state) => ({
      warnings: state.warnings.filter((_, i) => i !== index),
    })),

  reset: () => set({ ...INITIAL_STATE }),
}));

/** Returns the rolling 2-minute chart series for the currently selected interface. */
export function selectSeries(state: NetworkState): SeriesBuffer {
  return state.seriesByKey[state.selectedInterface] ?? EMPTY_SERIES;
}

/** Returns current throughput rates and session totals for the selected interface. */
export function selectCurrentStats(state: NetworkState): CurrentStats {
  if (!state.latestTick) {
    return ZERO_STATS;
  }

  const session = state.sessionTotals[state.selectedInterface] ?? {
    rx: 0,
    tx: 0,
  };

  if (state.selectedInterface === ALL_INTERFACES_KEY) {
    return {
      rxBytesPerSec: state.latestTick.total.rxBytesPerSec,
      txBytesPerSec: state.latestTick.total.txBytesPerSec,
      sessionRx: session.rx,
      sessionTx: session.tx,
    };
  }

  const iface: InterfaceSample | undefined = state.latestTick.interfaces.find(
    (item) => item.name === state.selectedInterface,
  );

  return {
    rxBytesPerSec: iface?.rxBytesPerSec ?? 0,
    txBytesPerSec: iface?.txBytesPerSec ?? 0,
    sessionRx: session.rx,
    sessionTx: session.tx,
  };
}
