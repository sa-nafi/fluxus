import { describe, expect, it } from "vitest";
import {
  buildAppDetailBuckets,
  buildAppRangeQuery,
  buildRangeQuery,
  computeAppHistorySummary,
  defaultExportFilename,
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

describe("per-app history helpers", () => {
  it("converts today and thisMonth app ranges into continuous day keys", () => {
    const now = new Date(2026, 11, 5, 16, 45, 0, 0); // Dec 5, 2026

    const today = buildAppRangeQuery("today", now);
    expect(today.fromMs).toBe(new Date(2026, 11, 5, 0, 0, 0, 0).getTime());
    expect(today.toMs).toBe(now.getTime());
    expect(today.dailyKeys).toEqual(["2026-12-05"]);

    const thisMonth = buildAppRangeQuery("thisMonth", now);
    expect(thisMonth.fromMs).toBe(new Date(2026, 11, 1, 0, 0, 0, 0).getTime());
    expect(thisMonth.dailyKeys).toEqual([
      "2026-12-01",
      "2026-12-02",
      "2026-12-03",
      "2026-12-04",
      "2026-12-05",
    ]);

    expect(defaultExportFilename("csv", now, "apps")).toBe(
      "fluxus-apps-2026-12-05.csv",
    );
  });

  it("zero-fills AppDetail daily buckets and clamps summary difference >= 0", () => {
    const detailBuckets = buildAppDetailBuckets(
      [{ date: "2026-12-02", rxBytes: 2_000, txBytes: 500 }],
      ["2026-12-01", "2026-12-02", "2026-12-03"],
    );
    expect(detailBuckets).toHaveLength(3);
    expect(detailBuckets[0]).toMatchObject({
      key: "2026-12-01",
      rxBytes: 0,
      txBytes: 0,
    });
    expect(detailBuckets[1]).toMatchObject({
      key: "2026-12-02",
      rxBytes: 2_000,
      txBytes: 500,
    });
    expect(detailBuckets[2]).toMatchObject({
      key: "2026-12-03",
      rxBytes: 0,
      txBytes: 0,
    });

    const positiveSummary = computeAppHistorySummary(
      { rxBytes: 6_000, txBytes: 1_000 },
      [
        { interface: "eth0", rxBytes: 5_000, txBytes: 1_000 },
        { interface: "wlan0", rxBytes: 3_000, txBytes: 500 },
      ],
    );
    expect(positiveSummary).toEqual({
      attributedRx: 6_000,
      attributedTx: 1_000,
      attributedTotal: 7_000,
      interfaceRx: 8_000,
      interfaceTx: 1_500,
      interfaceTotal: 9_500,
      otherRx: 2_000,
      otherTx: 500,
      otherTotal: 2_500,
    });

    // Attributed exceeding interface must never yield negative residual
    const clampedSummary = computeAppHistorySummary(
      { rxBytes: 10_000, txBytes: 5_000 },
      [{ interface: "eth0", rxBytes: 4_000, txBytes: 1_000 }],
    );
    expect(clampedSummary.otherRx).toBe(0);
    expect(clampedSummary.otherTx).toBe(0);
    expect(clampedSummary.otherTotal).toBe(0);
  });
});
