import { create } from "zustand";
import {
  buildRangeQuery,
  buildThisMonthQuery,
  buildTodayQuery,
  formatChartBucketLabel,
  zeroFillDays,
  zeroFillMonths,
  type HistoryRange,
  type UsageChartPoint,
} from "@/lib/history";
import {
  getTotalUsage,
  getUsageByDay,
  getUsageByInterface,
  getUsageByMonth,
} from "@/lib/tauri";
import type { InterfaceUsage } from "@/types/generated/InterfaceUsage";
import type { TotalUsage } from "@/types/generated/TotalUsage";

const ZERO_USAGE: TotalUsage = { rxBytes: 0, txBytes: 0 };

export interface HistoryState {
  range: HistoryRange;
  loading: boolean;
  error: string | null;
  hasLoaded: boolean;
  totalUsage: TotalUsage;
  todayUsage: TotalUsage;
  monthUsage: TotalUsage;
  chartBuckets: UsageChartPoint[];
  interfaceBreakdown: InterfaceUsage[];
  setRange: (range: HistoryRange) => Promise<void>;
  refresh: (options?: { background?: boolean }) => Promise<void>;
  reset: () => void;
}

const INITIAL_STATE = {
  range: "7d" as HistoryRange,
  loading: false,
  error: null as string | null,
  hasLoaded: false,
  totalUsage: ZERO_USAGE,
  todayUsage: ZERO_USAGE,
  monthUsage: ZERO_USAGE,
  chartBuckets: [] as UsageChartPoint[],
  interfaceBreakdown: [] as InterfaceUsage[],
};

export const useHistoryStore = create<HistoryState>()((set, get) => ({
  ...INITIAL_STATE,

  setRange: async (range) => {
    set({ range });
    await get().refresh();
  },

  refresh: async (options) => {
    const { range, hasLoaded } = get();
    const background = Boolean(options?.background);
    if (!background) {
      set({ loading: !hasLoaded, error: null });
    }

    const now = new Date();
    const rangeQuery = buildRangeQuery(range, now);
    const todayQuery = buildTodayQuery(now);
    const monthQuery = buildThisMonthQuery(now);

    try {
      const [totalUsage, todayRows, monthRows, interfaceBreakdown] =
        await Promise.all([
          getTotalUsage(),
          getUsageByDay(
            todayQuery.fromMs,
            todayQuery.toMs,
            todayQuery.tzOffsetMinutes,
          ),
          getUsageByMonth(
            monthQuery.fromMs,
            monthQuery.toMs,
            monthQuery.tzOffsetMinutes,
          ),
          getUsageByInterface(rangeQuery.fromMs, rangeQuery.toMs),
        ]);

      let chartBuckets: UsageChartPoint[];
      if (range === "12m") {
        const rows = await getUsageByMonth(
          rangeQuery.fromMs,
          rangeQuery.toMs,
          rangeQuery.tzOffsetMinutes,
        );
        chartBuckets = zeroFillMonths(rows, rangeQuery.bucketKeys).map(
          (row) => ({
            key: row.month,
            label: formatChartBucketLabel(row.month, range),
            rxBytes: row.rxBytes,
            txBytes: row.txBytes,
          }),
        );
      } else {
        const rows = await getUsageByDay(
          rangeQuery.fromMs,
          rangeQuery.toMs,
          rangeQuery.tzOffsetMinutes,
        );
        chartBuckets = zeroFillDays(rows, rangeQuery.bucketKeys).map((row) => ({
          key: row.date,
          label: formatChartBucketLabel(row.date, range),
          rxBytes: row.rxBytes,
          txBytes: row.txBytes,
        }));
      }

      const todayRow = todayRows.find((r) => r.date === todayQuery.dateKey);
      const monthRow = monthRows.find((r) => r.month === monthQuery.monthKey);

      set({
        totalUsage,
        todayUsage: todayRow
          ? { rxBytes: todayRow.rxBytes, txBytes: todayRow.txBytes }
          : ZERO_USAGE,
        monthUsage: monthRow
          ? { rxBytes: monthRow.rxBytes, txBytes: monthRow.txBytes }
          : ZERO_USAGE,
        chartBuckets,
        interfaceBreakdown,
        hasLoaded: true,
        loading: false,
        error: null,
      });
    } catch (err: unknown) {
      set({
        loading: false,
        error:
          err instanceof Error ? err.message : "Failed to load usage history",
      });
    }
  },

  reset: () => set({ ...INITIAL_STATE }),
}));
