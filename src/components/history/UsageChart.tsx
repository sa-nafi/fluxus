import { useEffect, useRef, useState } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes } from "@/lib/format";
import type { HistoryRange, UsageChartPoint } from "@/lib/history";
import { useHistoryStore } from "@/store/historyStore";

const CHART_HEIGHT = 280;

const RANGE_OPTIONS: { value: HistoryRange; label: string }[] = [
  { value: "7d", label: "7 days" },
  { value: "30d", label: "30 days" },
  { value: "12m", label: "12 months" },
];

interface BarThemeColors {
  axisText: string;
  grid: string;
  rxStroke: string;
  rxFill: string;
  txStroke: string;
  txFill: string;
}

function getBarTheme(): BarThemeColors {
  const isDark = document.documentElement.classList.contains("dark");
  if (isDark) {
    return {
      axisText: "#a1a1aa",
      grid: "rgba(255, 255, 255, 0.08)",
      rxStroke: "#38bdf8",
      rxFill: "rgba(56, 189, 248, 0.78)",
      txStroke: "#a78bfa",
      txFill: "rgba(167, 139, 250, 0.35)",
    };
  }
  return {
    axisText: "#52525b",
    grid: "rgba(0, 0, 0, 0.08)",
    rxStroke: "#0284c7",
    rxFill: "rgba(14, 165, 233, 0.8)",
    txStroke: "#7c3aed",
    txFill: "rgba(139, 92, 246, 0.32)",
  };
}

function createHatchedFill(
  ctx: CanvasRenderingContext2D,
  strokeColor: string,
  baseFill: string,
  cache: Map<string, CanvasPattern>,
): CanvasPattern | string {
  const cacheKey = `${strokeColor}|${baseFill}`;
  const cached = cache.get(cacheKey);
  if (cached) {
    return cached;
  }

  const tile = document.createElement("canvas");
  tile.width = 8;
  tile.height = 8;
  const tileCtx = tile.getContext("2d");
  if (!tileCtx) {
    return baseFill;
  }

  tileCtx.fillStyle = baseFill;
  tileCtx.fillRect(0, 0, 8, 8);
  tileCtx.strokeStyle = strokeColor;
  tileCtx.lineWidth = 1.5;
  tileCtx.beginPath();
  tileCtx.moveTo(-2, 8);
  tileCtx.lineTo(8, -2);
  tileCtx.moveTo(0, 10);
  tileCtx.lineTo(10, 0);
  tileCtx.stroke();

  const pattern = ctx.createPattern(tile, "repeat");
  if (!pattern) {
    return baseFill;
  }

  cache.set(cacheKey, pattern);
  return pattern;
}

function toAlignedData(buckets: UsageChartPoint[]): uPlot.AlignedData {
  return [
    buckets.map((_, idx) => idx),
    buckets.map((b) => b.rxBytes),
    buckets.map((b) => b.txBytes),
  ];
}

interface HoveredBar {
  idx: number;
  left: number;
  top: number;
}

/**
 * Grouped download vs upload bar chart backed by uPlot with zero-filled buckets,
 * diagonal hatch pattern differentiation, and hover tooltips.
 */
export function UsageChart() {
  const { range, chartBuckets, setRange } = useHistoryStore(
    useShallow((state) => ({
      range: state.range,
      chartBuckets: state.chartBuckets,
      setRange: state.setRange,
    })),
  );

  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<uPlot | null>(null);
  const bucketsRef = useRef<UsageChartPoint[]>(chartBuckets);
  const [hovered, setHovered] = useState<HoveredBar | null>(null);

  useEffect(() => {
    bucketsRef.current = chartBuckets;
    if (chartRef.current) {
      chartRef.current.setData(toAlignedData(chartBuckets));
    }
  }, [chartBuckets]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) {
      return;
    }

    const initialWidth = Math.max(container.clientWidth, 320);
    const patternCache = new Map<string, CanvasPattern>();

    const opts: uPlot.Options = {
      width: initialWidth,
      height: CHART_HEIGHT,
      legend: { show: false },
      cursor: {
        drag: { x: false, y: false },
        points: { show: false },
      },
      scales: {
        x: {
          time: false,
          range: (_u, min, max) => {
            if (Number.isFinite(min) && Number.isFinite(max)) {
              return [min - 0.5, max + 0.5];
            }
            return [-0.5, 6.5];
          },
        },
        y: {
          auto: true,
          range: {
            min: { pad: 0, soft: 0, mode: 1 },
            max: { pad: 0.15, soft: 1024, mode: 1 },
          },
        },
      },
      axes: [
        {
          stroke: () => getBarTheme().axisText,
          grid: { show: false },
          ticks: { stroke: () => getBarTheme().grid, width: 1 },
          font: "11px sans-serif",
          splits: () => bucketsRef.current.map((_, idx) => idx),
          filter: (_u, splits) => {
            if (splits.length <= 14) {
              return splits;
            }
            const step = Math.ceil(splits.length / 8);
            return splits.map((val, idx) =>
              idx % step === 0 || idx === splits.length - 1 ? val : null,
            );
          },
          values: (_u, splits) =>
            splits.map((idx) =>
              idx == null ? "" : (bucketsRef.current[idx]?.label ?? ""),
            ),
        },
        {
          size: 80,
          stroke: () => getBarTheme().axisText,
          grid: { stroke: () => getBarTheme().grid, width: 1 },
          ticks: { stroke: () => getBarTheme().grid, width: 1 },
          font: "11px sans-serif",
          values: (_u, vals) =>
            vals.map((v) => (v <= 0 ? "0" : formatBytes(v))),
        },
      ],
      series: [
        {},
        {
          label: "Download",
          width: 1,
          paths: uPlot.paths.bars?.({ size: [0.36, 28, 3], align: -1, gap: 2 }),
          stroke: () => getBarTheme().rxStroke,
          fill: () => getBarTheme().rxFill,
          points: { show: false },
        },
        {
          label: "Upload",
          width: 1,
          paths: uPlot.paths.bars?.({ size: [0.36, 28, 3], align: 1, gap: 2 }),
          stroke: () => getBarTheme().txStroke,
          fill: (u) => {
            const theme = getBarTheme();
            return createHatchedFill(
              u.ctx,
              theme.txStroke,
              theme.txFill,
              patternCache,
            );
          },
          points: { show: false },
        },
      ],
      hooks: {
        setCursor: [
          (u) => {
            const idx = u.cursor.idx;
            const left = u.cursor.left;
            const top = u.cursor.top;
            if (
              idx == null ||
              left == null ||
              top == null ||
              left < 0 ||
              top < 0 ||
              !bucketsRef.current[idx]
            ) {
              setHovered((prev) => (prev === null ? prev : null));
              return;
            }
            const nextLeft = Math.round(left);
            const nextTop = Math.round(top);
            setHovered((prev) => {
              if (
                prev &&
                prev.idx === idx &&
                prev.left === nextLeft &&
                prev.top === nextTop
              ) {
                return prev;
              }
              return { idx, left: nextLeft, top: nextTop };
            });
          },
        ],
      },
    };

    const chart = new uPlot(opts, toAlignedData(bucketsRef.current), container);
    chartRef.current = chart;

    let lastWidth = initialWidth;
    const resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) {
        return;
      }
      const nextWidth = Math.floor(entry.contentRect.width);
      if (nextWidth > 0 && nextWidth !== lastWidth) {
        lastWidth = nextWidth;
        chart.setSize({ width: nextWidth, height: CHART_HEIGHT });
      }
    });
    resizeObserver.observe(container);

    const themeObserver = new MutationObserver(() => {
      chart.redraw(true, true);
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class"],
    });

    return () => {
      resizeObserver.disconnect();
      themeObserver.disconnect();
      patternCache.clear();
      chart.destroy();
      chartRef.current = null;
    };
  }, []);

  const hoveredBucket = hovered ? chartBuckets[hovered.idx] : undefined;

  return (
    <Card>
      <CardHeader className="flex flex-wrap items-center justify-between gap-4 pb-2">
        <div className="flex flex-wrap items-center gap-4">
          <CardTitle className="text-sm font-medium text-muted-foreground">
            Usage History
          </CardTitle>
          <div className="flex items-center gap-4 text-xs text-muted-foreground">
            <span className="inline-flex items-center gap-1.5">
              <span
                aria-hidden="true"
                className="size-2.5 rounded-xs border border-sky-600 bg-sky-500/80 dark:border-sky-400 dark:bg-sky-400/80"
              />
              Download (solid)
            </span>
            <span className="inline-flex items-center gap-1.5">
              <span
                aria-hidden="true"
                className="size-2.5 rounded-xs border border-violet-600 dark:border-violet-400"
                style={{
                  backgroundImage:
                    "repeating-linear-gradient(-45deg, rgba(139,92,246,0.25), rgba(139,92,246,0.25) 2px, rgba(124,58,237,0.85) 2px, rgba(124,58,237,0.85) 3.5px)",
                }}
              />
              Upload (striped)
            </span>
          </div>
        </div>

        <div
          role="group"
          aria-label="Usage history range"
          className="inline-flex items-center gap-1"
        >
          {RANGE_OPTIONS.map((opt) => (
            <Button
              key={opt.value}
              type="button"
              size="sm"
              variant={range === opt.value ? "default" : "outline"}
              aria-pressed={range === opt.value}
              onClick={() => void setRange(opt.value)}
            >
              {opt.label}
            </Button>
          ))}
        </div>
      </CardHeader>
      <CardContent>
        <div className="relative min-h-[280px] w-full">
          <div
            ref={containerRef}
            role="region"
            aria-label="Historical bandwidth usage bar chart"
            className="min-h-[280px] w-full overflow-hidden"
          />
          {hovered && hoveredBucket && (
            <div
              role="status"
              className="pointer-events-none absolute z-10 min-w-44 rounded-md border border-border bg-popover px-3 py-2 text-xs text-popover-foreground shadow-md"
              style={{
                left: `min(calc(100% - 12rem), ${Math.max(0, hovered.left + 80)}px)`,
                top: `${Math.max(8, Math.min(CHART_HEIGHT - 88, hovered.top))}px`,
              }}
            >
              <p className="mb-1 font-semibold">
                {hoveredBucket.label} ({hoveredBucket.key})
              </p>
              <p className="flex justify-between gap-4 tabular-nums">
                <span className="text-muted-foreground">Download</span>
                <span className="font-medium">
                  {formatBytes(hoveredBucket.rxBytes)}
                </span>
              </p>
              <p className="flex justify-between gap-4 tabular-nums">
                <span className="text-muted-foreground">Upload</span>
                <span className="font-medium">
                  {formatBytes(hoveredBucket.txBytes)}
                </span>
              </p>
              <p className="mt-1 flex justify-between gap-4 border-t border-border pt-1 tabular-nums">
                <span className="text-muted-foreground">Combined</span>
                <span className="font-semibold">
                  {formatBytes(hoveredBucket.rxBytes + hoveredBucket.txBytes)}
                </span>
              </p>
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
