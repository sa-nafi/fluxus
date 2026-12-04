import type { DayUsage } from "@/types/generated/DayUsage";
import type { ExportFormat } from "@/types/generated/ExportFormat";
import type { MonthUsage } from "@/types/generated/MonthUsage";

export type HistoryRange = "7d" | "30d" | "12m";

export interface HistoryQueryBounds {
  fromMs: number;
  toMs: number;
  tzOffsetMinutes: number;
  bucketKeys: string[];
}

export interface UsageChartPoint {
  key: string;
  label: string;
  rxBytes: number;
  txBytes: number;
}

const DAY_LABEL_FORMATTER = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
});

const MONTH_LABEL_FORMATTER = new Intl.DateTimeFormat("en-US", {
  month: "short",
  year: "2-digit",
});

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

/** Returns signed minutes east of UTC (negating JS `getTimezoneOffset`). */
export function getLocalTzOffsetMinutes(date: Date = new Date()): number {
  const offset = -date.getTimezoneOffset();
  return offset === 0 ? 0 : offset;
}

/** Formats a local Date as `YYYY-MM-DD`. */
export function formatLocalDate(date: Date): string {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

/** Formats a local Date as `YYYY-MM`. */
export function formatLocalMonth(date: Date): string {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}`;
}

/** Converts a range toggle (`7d` | `30d` | `12m`) into query timestamps and ordered bucket keys. */
export function buildRangeQuery(
  range: HistoryRange,
  now: Date = new Date(),
): HistoryQueryBounds {
  const tzOffsetMinutes = getLocalTzOffsetMinutes(now);
  const toMs = now.getTime();
  const y = now.getFullYear();
  const m = now.getMonth();
  const d = now.getDate();

  if (range === "12m") {
    const start = new Date(y, m - 11, 1, 0, 0, 0, 0);
    const bucketKeys: string[] = [];
    for (let offset = 11; offset >= 0; offset -= 1) {
      bucketKeys.push(formatLocalMonth(new Date(y, m - offset, 1)));
    }
    return {
      fromMs: start.getTime(),
      toMs,
      tzOffsetMinutes,
      bucketKeys,
    };
  }

  const days = range === "7d" ? 7 : 30;
  const start = new Date(y, m, d - (days - 1), 0, 0, 0, 0);
  const bucketKeys: string[] = [];
  for (let offset = days - 1; offset >= 0; offset -= 1) {
    bucketKeys.push(formatLocalDate(new Date(y, m, d - offset)));
  }

  return {
    fromMs: start.getTime(),
    toMs,
    tzOffsetMinutes,
    bucketKeys,
  };
}

/** Returns query bounds for the current local calendar day. */
export function buildTodayQuery(now: Date = new Date()): {
  fromMs: number;
  toMs: number;
  tzOffsetMinutes: number;
  dateKey: string;
} {
  const start = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
    0,
    0,
    0,
    0,
  );
  return {
    fromMs: start.getTime(),
    toMs: now.getTime(),
    tzOffsetMinutes: getLocalTzOffsetMinutes(now),
    dateKey: formatLocalDate(now),
  };
}

/** Returns query bounds for the current local calendar month. */
export function buildThisMonthQuery(now: Date = new Date()): {
  fromMs: number;
  toMs: number;
  tzOffsetMinutes: number;
  monthKey: string;
} {
  const start = new Date(now.getFullYear(), now.getMonth(), 1, 0, 0, 0, 0);
  return {
    fromMs: start.getTime(),
    toMs: now.getTime(),
    tzOffsetMinutes: getLocalTzOffsetMinutes(now),
    monthKey: formatLocalMonth(now),
  };
}

/** Fills missing day keys with zero rx/tx bytes so the chart axis stays continuous. */
export function zeroFillDays(
  rows: DayUsage[],
  expectedDates: string[],
): DayUsage[] {
  const byDate = new Map<string, DayUsage>();
  for (const row of rows) {
    byDate.set(row.date, row);
  }
  return expectedDates.map(
    (date) => byDate.get(date) ?? { date, rxBytes: 0, txBytes: 0 },
  );
}

/** Fills missing month keys with zero rx/tx bytes so the chart axis stays continuous. */
export function zeroFillMonths(
  rows: MonthUsage[],
  expectedMonths: string[],
): MonthUsage[] {
  const byMonth = new Map<string, MonthUsage>();
  for (const row of rows) {
    byMonth.set(row.month, row);
  }
  return expectedMonths.map(
    (month) => byMonth.get(month) ?? { month, rxBytes: 0, txBytes: 0 },
  );
}

/** Formats a `YYYY-MM-DD` or `YYYY-MM` bucket key for display in chart axes and tooltips. */
export function formatChartBucketLabel(
  key: string,
  range: HistoryRange,
): string {
  const parts = key.split("-").map(Number);
  if (range === "12m") {
    const [year, month] = parts;
    if (year && month) {
      return MONTH_LABEL_FORMATTER.format(new Date(year, month - 1, 1));
    }
    return key;
  }

  const [year, month, day] = parts;
  if (year && month && day) {
    return DAY_LABEL_FORMATTER.format(new Date(year, month - 1, day));
  }
  return key;
}

/** Builds a default filename for CSV or JSON export. */
export function defaultExportFilename(
  format: ExportFormat,
  now: Date = new Date(),
): string {
  return `fluxus-usage-${formatLocalDate(now)}.${format}`;
}
