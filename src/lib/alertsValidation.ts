import { formatBytes } from "@/lib/format";
import type { AlertRule } from "@/types/generated/AlertRule";
import type { CapPeriod } from "@/types/generated/CapPeriod";
import type { CapStatus } from "@/types/generated/CapStatus";
import type { DataCap } from "@/types/generated/DataCap";
import type { TrafficDirection } from "@/types/generated/TrafficDirection";

export type SizeUnit = "MB" | "GB";
export type RateUnit = "KB/s" | "MB/s";

const BYTES_PER_MB = 1_000 * 1_000;
const BYTES_PER_GB = 1_000 * 1_000 * 1_000;
const BYTES_PER_KBS = 1_000;
const BYTES_PER_MBS = 1_000 * 1_000;

export interface CapFormValues {
  id: string;
  name: string;
  enabled: boolean;
  scopeKind: "total" | "interface" | "app";
  scopeTarget: string;
  direction: TrafficDirection;
  period: CapPeriod;
  limitValue: string;
  limitUnit: SizeUnit;
  thresholdsText: string;
}

export interface RateRuleFormValues {
  id: string;
  name: string;
  enabled: boolean;
  scopeKind: "total" | "app";
  scopeTarget: string;
  direction: TrafficDirection;
  thresholdValue: string;
  thresholdUnit: RateUnit;
  durationSecs: string;
  cooldownSecs: string;
}

export type ValidationErrors<K extends string> = Partial<Record<K, string>>;

/** Converts a numeric limit + unit (`MB` or `GB`) into integer bytes. */
export function sizeUnitToBytes(value: number, unit: SizeUnit): number {
  const multiplier = unit === "GB" ? BYTES_PER_GB : BYTES_PER_MB;
  return Math.round(value * multiplier);
}

/** Converts byte count to a clean `(value, unit)` pair for editing. */
export function bytesToSizeInput(bytes: number): {
  value: string;
  unit: SizeUnit;
} {
  if (bytes >= BYTES_PER_GB) {
    return {
      value: String(Number((bytes / BYTES_PER_GB).toFixed(2))),
      unit: "GB",
    };
  }
  return {
    value: String(Number((bytes / BYTES_PER_MB).toFixed(2))),
    unit: "MB",
  };
}

/** Converts a numeric rate + unit (`KB/s` or `MB/s`) into bytes/sec. */
export function rateUnitToBytesPerSec(value: number, unit: RateUnit): number {
  const multiplier = unit === "MB/s" ? BYTES_PER_MBS : BYTES_PER_KBS;
  return Math.round(value * multiplier);
}

/** Converts bytes/sec into a clean `(value, unit)` pair for editing. */
export function bytesPerSecToRateInput(bps: number): {
  value: string;
  unit: RateUnit;
} {
  if (bps >= BYTES_PER_MBS) {
    return {
      value: String(Number((bps / BYTES_PER_MBS).toFixed(2))),
      unit: "MB/s",
    };
  }
  return {
    value: String(Number((bps / BYTES_PER_KBS).toFixed(2))),
    unit: "KB/s",
  };
}

/** Parses comma-separated percentage thresholds (`1..=1000`), returning `null` if invalid. */
export function parseThresholdsInput(raw: string): number[] | null {
  const parts = raw
    .split(",")
    .map((p) => p.trim())
    .filter((p) => p.length > 0);
  if (parts.length === 0) {
    return null;
  }
  const parsed: number[] = [];
  for (const part of parts) {
    if (!/^\d+$/.test(part)) {
      return null;
    }
    const num = Number(part);
    if (!Number.isInteger(num) || num < 1 || num > 1000) {
      return null;
    }
    parsed.push(num);
  }
  return Array.from(new Set(parsed)).sort((a, b) => a - b);
}

/** Validates and converts [`CapFormValues`] into a [`DataCap`] or returns field-level errors. */
export function validateCapForm(values: CapFormValues): {
  cap?: DataCap;
  errors: ValidationErrors<
    "name" | "scopeTarget" | "limitValue" | "thresholdsText"
  >;
} {
  const errors: ValidationErrors<
    "name" | "scopeTarget" | "limitValue" | "thresholdsText"
  > = {};

  const name = values.name.trim();
  if (!name) {
    errors.name = "Cap name is required.";
  }

  const target = values.scopeTarget.trim();
  if (values.scopeKind !== "total" && !target) {
    errors.scopeTarget =
      values.scopeKind === "interface"
        ? "Select or enter an interface name."
        : "Select or enter an application ID.";
  }

  const numericLimit = Number(values.limitValue);
  if (
    !values.limitValue.trim() ||
    !Number.isFinite(numericLimit) ||
    numericLimit <= 0
  ) {
    errors.limitValue = "Enter a positive limit greater than 0.";
  }

  const thresholds = parseThresholdsInput(values.thresholdsText);
  if (!thresholds) {
    errors.thresholdsText =
      "Enter comma-separated whole percentages (1–1000), e.g. 80, 100.";
  }

  if (Object.keys(errors).length > 0 || !thresholds) {
    return { errors };
  }

  const scope =
    values.scopeKind === "total"
      ? ({ kind: "total" } as const)
      : values.scopeKind === "interface"
        ? ({ kind: "interface", target } as const)
        : ({ kind: "app", target } as const);

  return {
    errors: {},
    cap: {
      id: values.id,
      name,
      enabled: values.enabled,
      scope,
      direction: values.direction,
      period: values.period,
      limitBytes: sizeUnitToBytes(numericLimit, values.limitUnit),
      thresholdsPercent: thresholds,
    },
  };
}

/** Validates and converts [`RateRuleFormValues`] into an [`AlertRule`] or returns field errors. */
export function validateRateRuleForm(values: RateRuleFormValues): {
  rule?: AlertRule;
  errors: ValidationErrors<
    "name" | "scopeTarget" | "thresholdValue" | "durationSecs" | "cooldownSecs"
  >;
} {
  const errors: ValidationErrors<
    "name" | "scopeTarget" | "thresholdValue" | "durationSecs" | "cooldownSecs"
  > = {};

  const name = values.name.trim();
  if (!name) {
    errors.name = "Rule name is required.";
  }

  const target = values.scopeTarget.trim();
  if (values.scopeKind === "app" && !target) {
    errors.scopeTarget = "Select or enter an application ID.";
  }

  const numericRate = Number(values.thresholdValue);
  if (
    !values.thresholdValue.trim() ||
    !Number.isFinite(numericRate) ||
    numericRate <= 0
  ) {
    errors.thresholdValue = "Enter a positive rate greater than 0.";
  }

  const duration = Number(values.durationSecs);
  if (
    !values.durationSecs.trim() ||
    !Number.isInteger(duration) ||
    duration < 1
  ) {
    errors.durationSecs = "Duration must be at least 1 second.";
  }

  const cooldown = Number(values.cooldownSecs);
  if (
    !values.cooldownSecs.trim() ||
    !Number.isInteger(cooldown) ||
    cooldown < 0
  ) {
    errors.cooldownSecs = "Cooldown must be 0 or more seconds.";
  }

  if (Object.keys(errors).length > 0) {
    return { errors };
  }

  const scope =
    values.scopeKind === "total"
      ? ({ kind: "total" } as const)
      : ({ kind: "app", target } as const);

  return {
    errors: {},
    rule: {
      id: values.id,
      name,
      enabled: values.enabled,
      scope,
      direction: values.direction,
      thresholdBytesPerSec: rateUnitToBytesPerSec(
        numericRate,
        values.thresholdUnit,
      ),
      durationSecs: duration,
      cooldownSecs: cooldown,
    },
  };
}

/** Formats a human-readable live preview string such as `"Currently 12.30 GiB of 50.00 GiB (25%)"`. */
export function formatCapPreview(
  cap: DataCap,
  status?: CapStatus,
): string | null {
  if (!cap.enabled || !status) {
    return null;
  }
  const pct = Math.round(status.percent);
  return `Currently ${formatBytes(status.usedBytes)} of ${formatBytes(cap.limitBytes)} (${pct}%)`;
}
