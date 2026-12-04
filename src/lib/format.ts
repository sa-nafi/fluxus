const BYTE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB"] as const;
const BINARY_BASE = 1024;

function scaleBinary(value: number): { scaled: number; unitIndex: number } {
  let unitIndex = Math.min(
    Math.floor(Math.log(value) / Math.log(BINARY_BASE)),
    BYTE_UNITS.length - 1,
  );
  let scaled = value / BINARY_BASE ** unitIndex;

  if (scaled >= BINARY_BASE - 0.005 && unitIndex < BYTE_UNITS.length - 1) {
    unitIndex += 1;
    scaled /= BINARY_BASE;
  }

  return { scaled, unitIndex };
}

/** Formats a byte count using binary (base-1024) IEC units. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  if (bytes < BINARY_BASE) {
    const rounded = Math.round(bytes);
    if (rounded < BINARY_BASE) {
      return `${rounded} B`;
    }
  }

  const { scaled, unitIndex } = scaleBinary(bytes);
  return `${scaled.toFixed(2)} ${BYTE_UNITS[unitIndex]}`;
}

/** Formats a byte-per-second throughput rate using binary (base-1024) IEC units. */
export function formatRate(bytesPerSec: number): string {
  return `${formatBytes(bytesPerSec)}/s`;
}

/** Formats compact y-axis throughput tick labels using binary (base-1024) IEC units. */
export function formatAxisRate(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return "0";
  }
  if (bytesPerSec < BINARY_BASE) {
    const rounded = Math.round(bytesPerSec);
    if (rounded < BINARY_BASE) {
      return `${rounded} B/s`;
    }
  }

  const { scaled, unitIndex } = scaleBinary(bytesPerSec);
  const compact = Number(scaled.toFixed(1)).toString();
  return `${compact} ${BYTE_UNITS[unitIndex]}/s`;
}
