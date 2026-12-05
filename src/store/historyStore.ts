import { create } from "zustand";
import {
  buildAppDetailBuckets,
  buildAppRangeQuery,
  buildRangeQuery,
  buildThisMonthQuery,
  buildTodayQuery,
  computeAppHistorySummary,
  formatChartBucketLabel,
  zeroFillDays,
  zeroFillMonths,
  type AppHistoryRange,
  type AppHistorySummary,
  type HistoryRange,
  type UsageChartPoint,
} from "@/lib/history";
import {
  getAppTotalUsage,
  getAppUsageByDay,
  getAppsRangeTotal,
  getTopApps,
  getTotalUsage,
  getUsageByDay,
  getUsageByInterface,
  getUsageByMonth,
} from "@/lib/tauri";
import { ALL_INTERFACES_KEY } from "@/store/networkStore";
import type { AppUsage } from "@/types/generated/AppUsage";
import type { InterfaceUsage } from "@/types/generated/InterfaceUsage";
import type { TotalUsage } from "@/types/generated/TotalUsage";

const ZERO_USAGE: TotalUsage = { rxBytes: 0, txBytes: 0 };
const ZERO_SUMMARY: AppHistorySummary = {
  attributedRx: 0,
  attributedTx: 0,
  attributedTotal: 0,
  interfaceRx: 0,
  interfaceTx: 0,
  interfaceTotal: 0,
  otherRx: 0,
  otherTx: 0,
  otherTotal: 0,
};

export const TOP_APPS_PAGE_LIMIT = 15;
export const TOP_APPS_ALL_LIMIT = 1_000;
export type HistorySubTab = "interfaces" | "apps";

export interface HistoryState {
  activeSubTab: HistorySubTab;
  range: HistoryRange;
  loading: boolean;
  error: string | null;
  hasLoaded: boolean;
  totalUsage: TotalUsage;
  todayUsage: TotalUsage;
  monthUsage: TotalUsage;
  chartBuckets: UsageChartPoint[];
  interfaceBreakdown: InterfaceUsage[];
  appRange: AppHistoryRange;
  appInterface: string;
  appSearch: string;
  showAllApps: boolean;
  appsLoading: boolean;
  appsError: string | null;
  appsHasLoaded: boolean;
  appsRequestId: number;
  topApps: AppUsage[];
  appsSummary: AppHistorySummary;
  appInterfaces: string[];
  selectedApp: AppUsage | null;
  appDetailLoading: boolean;
  appDetailError: string | null;
  appDetailRequestId: number;
  appDetailBuckets: UsageChartPoint[];
  appDetailAllTime: TotalUsage | null;
  setActiveSubTab: (tab: HistorySubTab) => void;
  setRange: (range: HistoryRange) => Promise<void>;
  refresh: (options?: { background?: boolean }) => Promise<void>;
  setAppRange: (range: AppHistoryRange) => Promise<void>;
  setAppInterface: (iface: string) => Promise<void>;
  setAppSearch: (search: string) => void;
  setShowAllApps: (showAll: boolean) => Promise<void>;
  refreshApps: (options?: { background?: boolean }) => Promise<void>;
  selectApp: (app: AppUsage | null) => Promise<void>;
  reset: () => void;
}

const INITIAL_STATE = {
  activeSubTab: "interfaces" as HistorySubTab,
  range: "7d" as HistoryRange,
  loading: false,
  error: null as string | null,
  hasLoaded: false,
  totalUsage: ZERO_USAGE,
  todayUsage: ZERO_USAGE,
  monthUsage: ZERO_USAGE,
  chartBuckets: [] as UsageChartPoint[],
  interfaceBreakdown: [] as InterfaceUsage[],
  appRange: "7d" as AppHistoryRange,
  appInterface: ALL_INTERFACES_KEY,
  appSearch: "",
  showAllApps: false,
  appsLoading: false,
  appsError: null as string | null,
  appsHasLoaded: false,
  appsRequestId: 0,
  topApps: [] as AppUsage[],
  appsSummary: ZERO_SUMMARY,
  appInterfaces: [] as string[],
  selectedApp: null as AppUsage | null,
  appDetailLoading: false,
  appDetailError: null as string | null,
  appDetailRequestId: 0,
  appDetailBuckets: [] as UsageChartPoint[],
  appDetailAllTime: null as TotalUsage | null,
};

export const useHistoryStore = create<HistoryState>()((set, get) => ({
  ...INITIAL_STATE,

  setActiveSubTab: (activeSubTab) => set({ activeSubTab }),

  setRange: async (range) => {
    set({ range });
    await get().refresh();
  },

  setAppRange: async (appRange) => {
    set({ appRange });
    await get().refreshApps();
    const { selectedApp } = get();
    if (selectedApp) {
      await get().selectApp(selectedApp);
    }
  },

  setAppInterface: async (appInterface) => {
    set({ appInterface: appInterface || ALL_INTERFACES_KEY });
    await get().refreshApps();
    const { selectedApp } = get();
    if (selectedApp) {
      await get().selectApp(selectedApp);
    }
  },

  setAppSearch: (appSearch) => set({ appSearch }),

  setShowAllApps: async (showAllApps) => {
    set({ showAllApps });
    await get().refreshApps();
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

  refreshApps: async (options) => {
    const { appRange, appInterface, showAllApps, appsHasLoaded } = get();
    const requestId = get().appsRequestId + 1;
    const background = Boolean(options?.background);
    set({
      appsRequestId: requestId,
      appsLoading: background ? get().appsLoading : !appsHasLoaded,
      appsError: background ? get().appsError : null,
    });

    const query = buildAppRangeQuery(appRange, new Date());
    const limit = showAllApps ? TOP_APPS_ALL_LIMIT : TOP_APPS_PAGE_LIMIT;
    const ifaceFilter =
      appInterface === ALL_INTERFACES_KEY ? null : appInterface;

    try {
      const [topApps, attributedTotal, interfaces] = await Promise.all([
        getTopApps(query.fromMs, query.toMs, limit, ifaceFilter),
        getAppsRangeTotal(query.fromMs, query.toMs, ifaceFilter),
        getUsageByInterface(query.fromMs, query.toMs),
      ]);

      // Ignore stale responses that settled after a newer request was issued.
      if (get().appsRequestId !== requestId) {
        return;
      }

      const scopedInterfaces =
        ifaceFilter === null
          ? interfaces
          : interfaces.filter((i) => i.interface === ifaceFilter);

      set({
        topApps,
        appsSummary: computeAppHistorySummary(
          attributedTotal,
          scopedInterfaces,
        ),
        appInterfaces: interfaces.map((i) => i.interface),
        appsHasLoaded: true,
        appsLoading: false,
        appsError: null,
      });
    } catch (err: unknown) {
      if (get().appsRequestId !== requestId) {
        return;
      }
      set({
        appsLoading: false,
        appsError:
          err instanceof Error
            ? err.message
            : "Failed to load per-app usage history",
      });
    }
  },

  selectApp: async (app) => {
    if (app === null) {
      set((state) => ({
        selectedApp: null,
        appDetailLoading: false,
        appDetailError: null,
        appDetailBuckets: [],
        appDetailAllTime: null,
        appDetailRequestId: state.appDetailRequestId + 1,
      }));
      return;
    }

    const requestId = get().appDetailRequestId + 1;
    set({
      selectedApp: app,
      appDetailLoading: true,
      appDetailError: null,
      appDetailBuckets: [],
      appDetailAllTime: null,
      appDetailRequestId: requestId,
    });

    const query = buildAppRangeQuery(get().appRange, new Date());
    const ifaceFilter =
      get().appInterface === ALL_INTERFACES_KEY ? null : get().appInterface;

    try {
      const [dayRows, allTime] = await Promise.all([
        getAppUsageByDay(
          app.appId,
          query.fromMs,
          query.toMs,
          query.tzOffsetMinutes,
          ifaceFilter,
        ),
        getAppTotalUsage(app.appId, ifaceFilter),
      ]);

      if (get().appDetailRequestId !== requestId) {
        return;
      }

      set({
        appDetailBuckets: buildAppDetailBuckets(dayRows, query.dailyKeys),
        appDetailAllTime: allTime,
        appDetailLoading: false,
        appDetailError: null,
      });
    } catch (err: unknown) {
      if (get().appDetailRequestId !== requestId) {
        return;
      }
      set({
        appDetailLoading: false,
        appDetailError:
          err instanceof Error
            ? err.message
            : "Failed to load application details",
      });
    }
  },

  reset: () => set({ ...INITIAL_STATE }),
}));
