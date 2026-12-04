import { describe, expect, it } from "vitest";
import { formatAxisRate, formatBytes, formatRate } from "@/lib/format";

describe("formatBytes", () => {
  it("handles zero, negative, and non-finite inputs", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(-42)).toBe("0 B");
    expect(formatBytes(Number.NaN)).toBe("0 B");
    expect(formatBytes(Number.POSITIVE_INFINITY)).toBe("0 B");
  });

  it("formats sub-KiB counts as integer bytes", () => {
    expect(formatBytes(1)).toBe("1 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1023)).toBe("1023 B");
  });

  it("formats KiB, MiB, GiB, and TiB with two decimals", () => {
    expect(formatBytes(1024)).toBe("1.00 KiB");
    expect(formatBytes(1536)).toBe("1.50 KiB");
    expect(formatBytes(1.23 * 1024 * 1024)).toBe("1.23 MiB");
    expect(formatBytes(2.5 * 1024 ** 3)).toBe("2.50 GiB");
    expect(formatBytes(3 * 1024 ** 4)).toBe("3.00 TiB");
  });
});

describe("formatRate", () => {
  it("appends /s consistently with formatBytes", () => {
    expect(formatRate(0)).toBe("0 B/s");
    expect(formatRate(500)).toBe("500 B/s");
    expect(formatRate(1536)).toBe("1.50 KiB/s");
    expect(formatRate(1.23 * 1024 * 1024)).toBe("1.23 MiB/s");
    expect(formatRate(2 * 1024 ** 3)).toBe("2.00 GiB/s");
  });
});

describe("formatAxisRate", () => {
  it("formats compact chart axis labels", () => {
    expect(formatAxisRate(0)).toBe("0");
    expect(formatAxisRate(512)).toBe("512 B/s");
    expect(formatAxisRate(1024)).toBe("1 KiB/s");
    expect(formatAxisRate(1.5 * 1024 * 1024)).toBe("1.5 MiB/s");
  });
});
