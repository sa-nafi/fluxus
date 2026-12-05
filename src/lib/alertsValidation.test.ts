import { describe, expect, it } from "vitest";
import {
  bytesPerSecToRateInput,
  bytesToSizeInput,
  formatCapPreview,
  parseThresholdsInput,
  validateCapForm,
  validateRateRuleForm,
} from "@/lib/alertsValidation";
import type { DataCap } from "@/types/generated/DataCap";

describe("alertsValidation", () => {
  it("converts human size and rate units round-trip", () => {
    expect(bytesToSizeInput(50_000_000_000)).toEqual({
      value: "50",
      unit: "GB",
    });
    expect(bytesToSizeInput(10_000_000)).toEqual({ value: "10", unit: "MB" });
    expect(bytesPerSecToRateInput(10_000_000)).toEqual({
      value: "10",
      unit: "MB/s",
    });
    expect(bytesPerSecToRateInput(500_000)).toEqual({
      value: "500",
      unit: "KB/s",
    });
  });

  it("parses and deduplicates threshold percentages", () => {
    expect(parseThresholdsInput("100, 80, 80")).toEqual([80, 100]);
    expect(parseThresholdsInput("0, 80")).toBeNull();
    expect(parseThresholdsInput("abc")).toBeNull();
    expect(parseThresholdsInput("")).toBeNull();
  });

  it("validates data cap and rate rule forms with field errors", () => {
    const invalidCap = validateCapForm({
      id: "c1",
      name: "  ",
      enabled: true,
      scopeKind: "interface",
      scopeTarget: "",
      direction: "total",
      period: "monthly",
      limitValue: "0",
      limitUnit: "GB",
      thresholdsText: "bad",
    });
    expect(invalidCap.cap).toBeUndefined();
    expect(invalidCap.errors.name).toBeDefined();
    expect(invalidCap.errors.scopeTarget).toBeDefined();
    expect(invalidCap.errors.limitValue).toBeDefined();
    expect(invalidCap.errors.thresholdsText).toBeDefined();

    const validCap = validateCapForm({
      id: "c1",
      name: "Monthly Cap",
      enabled: true,
      scopeKind: "total",
      scopeTarget: "",
      direction: "download",
      period: "billingCycle",
      limitValue: "50",
      limitUnit: "GB",
      thresholdsText: "80, 100",
    });
    expect(validCap.errors).toEqual({});
    expect(validCap.cap?.limitBytes).toBe(50_000_000_000);

    const invalidRule = validateRateRuleForm({
      id: "r1",
      name: "",
      enabled: true,
      scopeKind: "app",
      scopeTarget: "",
      direction: "total",
      thresholdValue: "-5",
      thresholdUnit: "MB/s",
      durationSecs: "0",
      cooldownSecs: "-1",
    });
    expect(invalidRule.rule).toBeUndefined();
    expect(invalidRule.errors.name).toBeDefined();
    expect(invalidRule.errors.scopeTarget).toBeDefined();
    expect(invalidRule.errors.thresholdValue).toBeDefined();
    expect(invalidRule.errors.durationSecs).toBeDefined();
    expect(invalidRule.errors.cooldownSecs).toBeDefined();
  });

  it("formats live cap preview text", () => {
    const cap: DataCap = {
      id: "c1",
      name: "Home",
      enabled: true,
      scope: { kind: "total" },
      direction: "total",
      period: "monthly",
      limitBytes: 1_000,
      thresholdsPercent: [80, 100],
    };
    expect(
      formatCapPreview(cap, {
        capId: "c1",
        usedBytes: 250,
        limitBytes: 1_000,
        percent: 25,
        periodStartMs: 0,
        periodEndMs: 1_000,
        state: "ok",
        projectedBytes: null,
      }),
    ).toBe("Currently 250 B of 1000 B (25%)");
  });
});
