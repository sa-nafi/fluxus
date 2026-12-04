import { describe, expect, it } from "vitest";
import {
  buildRangeQuery,
  formatLocalDate,
  formatLocalMonth,
  zeroFillDays,
  zeroFillMonths,
} from "@/lib/history";

describe("buildRangeQuery", () => {
  it("builds 7-day local calendar range and bucket keys", () => {
    const now = new Date(2026, 11, 5, 14, 30, 0, 0); // Dec 5, 2026 14:30 local
    const query = buildRangeQuery("7d", now);

    expect(query.toMs).toBe(now.getTime());
    expect(query.fromMs).toBe(new Date(2026, 10, 29, 0, 0, 0, 0).getTime());
    expect(query.bucketKeys).toEqual([
      "2026-11-29",
      "2026-11-30",
      "2026-12-01",
      "2026-12-02",
      "2026-12-03",
      "2026-12-04",
      "2026-12-05",
    ]);
  });

  it("builds 30-day local calendar range and bucket keys", () => {
    const now = new Date(2026, 2, 15, 9, 15, 0, 0); // Mar 15, 2026 local
    const query = buildRangeQuery("30d", now);

    expect(query.fromMs).toBe(new Date(2026, 1, 14, 0, 0, 0, 0).getTime());
    expect(query.toMs).toBe(now.getTime());
    expect(query.bucketKeys).toHaveLength(30);
    expect(query.bucketKeys[0]).toBe("2026-02-14");
    expect(query.bucketKeys[29]).toBe("2026-03-15");
  });

  it("builds 12-month local calendar range and bucket keys across year boundary", () => {
    const now = new Date(2026, 1, 20, 12, 0, 0, 0); // Feb 20, 2026 local
    const query = buildRangeQuery("12m", now);

    expect(query.fromMs).toBe(new Date(2025, 2, 1, 0, 0, 0, 0).getTime());
    expect(query.toMs).toBe(now.getTime());
    expect(query.bucketKeys).toHaveLength(12);
    expect(query.bucketKeys[0]).toBe("2025-03");
    expect(query.bucketKeys[11]).toBe("2026-02");
  });

  it("formats local dates and months cleanly", () => {
    const d = new Date(2026, 0, 5, 8, 0, 0, 0);
    expect(formatLocalDate(d)).toBe("2026-01-05");
    expect(formatLocalMonth(d)).toBe("2026-01");
  });
});

describe("zero-filling", () => {
  it("fills missing days with zero rx/tx bytes in continuous order", () => {
    const filled = zeroFillDays(
      [
        { date: "2026-12-01", rxBytes: 1_000, txBytes: 250 },
        { date: "2026-12-03", rxBytes: 3_000, txBytes: 500 },
      ],
      ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04"],
    );

    expect(filled).toEqual([
      { date: "2026-12-01", rxBytes: 1_000, txBytes: 250 },
      { date: "2026-12-02", rxBytes: 0, txBytes: 0 },
      { date: "2026-12-03", rxBytes: 3_000, txBytes: 500 },
      { date: "2026-12-04", rxBytes: 0, txBytes: 0 },
    ]);
  });

  it("fills missing months with zero rx/tx bytes", () => {
    const filled = zeroFillMonths(
      [{ month: "2026-11", rxBytes: 5_000, txBytes: 1_000 }],
      ["2026-10", "2026-11", "2026-12"],
    );

    expect(filled).toEqual([
      { month: "2026-10", rxBytes: 0, txBytes: 0 },
      { month: "2026-11", rxBytes: 5_000, txBytes: 1_000 },
      { month: "2026-12", rxBytes: 0, txBytes: 0 },
    ]);
  });
});
