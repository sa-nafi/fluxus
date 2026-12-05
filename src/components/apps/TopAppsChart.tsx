import { useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatAxisRate, formatRate } from "@/lib/format";
import { selectStackedChartData, useAppsStore } from "@/store/appsStore";
import { useSettingsStore } from "@/store/settingsStore";

const CHART_HEIGHT = 220;
const ROLLING_WINDOW_SECS = 120;

interface PaletteEntry {
  stroke: string;
  fill: string;
}

const LIGHT_PALETTE: PaletteEntry[] = [
  { stroke: "#0ea5e9", fill: "rgba(14, 165, 233, 0.35)" },
  { stroke: "#8b5cf6", fill: "rgba(139, 92, 246, 0.32)" },
  { stroke: "#10b981", fill: "rgba(16, 185, 129, 0.30)" },
  { stroke: "#f59e0b", fill: "rgba(245, 158, 11, 0.30)" },
  { stroke: "#ec4899", fill: "rgba(236, 72, 153, 0.28)" },
  { stroke: "#64748b", fill: "rgba(100, 116, 139, 0.22)" },
];

const DARK_PALETTE: PaletteEntry[] = [
  { stroke: "#38bdf8", fill: "rgba(56, 189, 248, 0.35)" },
  { stroke: "#a78bfa", fill: "rgba(167, 139, 250, 0.32)" },
  { stroke: "#34d399", fill: "rgba(52, 211, 153, 0.30)" },
  { stroke: "#fbbf24", fill: "rgba(251, 191, 36, 0.30)" },
  { stroke: "#f472b6", fill: "rgba(244, 114, 182, 0.28)" },
  { stroke: "#94a3b8", fill: "rgba(148, 163, 184, 0.24)" },
];

function getChartPalette(): {
  axisText: string;
  grid: string;
  series: PaletteEntry[];
} {
  const isDark = document.documentElement.classList.contains("dark");
  return isDark
    ? {
        axisText: "#a1a1aa",
        grid: "rgba(255, 255, 255, 0.08)",
        series: DARK_PALETTE,
      }
    : {
        axisText: "#52525b",
        grid: "rgba(0, 0, 0, 0.08)",
        series: LIGHT_PALETTE,
      };
}

/**
 * Stacked 2-minute area chart for the top 5 applications by current total rate
 * plus "Everything else". Instantiates uPlot once and pushes updates via `setData`.
 */
export function TopAppsChart() {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<uPlot | null>(null);

  const chartHistory = useAppsStore((state) => state.chartHistory);
  const latestTick = useAppsStore((state) => state.latestTick);
  const theme = useSettingsStore((state) => state.settings.theme);

  const stacked = selectStackedChartData({
    latestTick,
    chartHistory,
  } as Parameters<typeof selectStackedChartData>[0]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) {
      return;
    }

    const initialState = useAppsStore.getState();
    let prevHistory = initialState.chartHistory;
    const initial = selectStackedChartData(initialState);
    const initialWidth = Math.max(container.clientWidth, 320);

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
          time: true,
          range: (_u, _min, max) => {
            if (Number.isFinite(max) && max > 0) {
              return [max - ROLLING_WINDOW_SECS, max];
            }
            const nowSec = Math.floor(Date.now() / 1000);
            return [nowSec - ROLLING_WINDOW_SECS, nowSec];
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
          stroke: () => getChartPalette().axisText,
          grid: { stroke: () => getChartPalette().grid, width: 1 },
          ticks: { stroke: () => getChartPalette().grid, width: 1 },
          font: "11px sans-serif",
        },
        {
          size: 80,
          stroke: () => getChartPalette().axisText,
          grid: { stroke: () => getChartPalette().grid, width: 1 },
          ticks: { stroke: () => getChartPalette().grid, width: 1 },
          font: "11px sans-serif",
          values: (_u, vals) => vals.map((v) => formatAxisRate(v)),
        },
      ],
      bands: [
        { series: [2, 1], fill: () => getChartPalette().series[1].fill },
        { series: [3, 2], fill: () => getChartPalette().series[2].fill },
        { series: [4, 3], fill: () => getChartPalette().series[3].fill },
        { series: [5, 4], fill: () => getChartPalette().series[4].fill },
        { series: [6, 5], fill: () => getChartPalette().series[5].fill },
      ],
      series: [
        {},
        {
          label: "App 1",
          width: 1.5,
          stroke: () => getChartPalette().series[0].stroke,
          fill: () => getChartPalette().series[0].fill,
          points: { show: false },
        },
        {
          label: "App 2",
          width: 1.5,
          stroke: () => getChartPalette().series[1].stroke,
          points: { show: false },
        },
        {
          label: "App 3",
          width: 1.5,
          stroke: () => getChartPalette().series[2].stroke,
          points: { show: false },
        },
        {
          label: "App 4",
          width: 1.5,
          stroke: () => getChartPalette().series[3].stroke,
          points: { show: false },
        },
        {
          label: "App 5",
          width: 1.5,
          stroke: () => getChartPalette().series[4].stroke,
          points: { show: false },
        },
        {
          label: "Everything else",
          width: 1.5,
          stroke: () => getChartPalette().series[5].stroke,
          points: { show: false },
        },
      ],
    };

    const chart = new uPlot(opts, initial.data, container);
    chartRef.current = chart;

    const unsubscribe = useAppsStore.subscribe((state) => {
      if (state.chartHistory !== prevHistory) {
        prevHistory = state.chartHistory;
        const next = selectStackedChartData(state);
        chart.setData(next.data);
      }
    });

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

    return () => {
      resizeObserver.disconnect();
      unsubscribe();
      chartRef.current = null;
      chart.destroy();
    };
  }, []);

  useEffect(() => {
    chartRef.current?.redraw(false);
  }, [theme]);

  const palette =
    typeof document !== "undefined" &&
    document.documentElement.classList.contains("dark")
      ? DARK_PALETTE
      : LIGHT_PALETTE;

  const visibleLegend = stacked.series.filter(
    (item) => item.isOther || item.label.length > 0,
  );

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 pb-2">
        <CardTitle className="text-sm font-medium text-muted-foreground">
          Top Apps Throughput (Last 2 Minutes)
        </CardTitle>
        <div
          className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs"
          aria-label="Top apps chart legend"
        >
          {visibleLegend.map((item) => {
            const idx = stacked.series.indexOf(item);
            const swatch = palette[idx]?.stroke ?? palette[5].stroke;
            return (
              <span key={item.key} className="inline-flex items-center gap-1.5">
                <span
                  aria-hidden="true"
                  className="inline-block size-2.5 rounded-full"
                  style={{ backgroundColor: swatch }}
                />
                <span className="max-w-36 truncate font-medium text-foreground">
                  {item.label}
                </span>
                <span className="text-muted-foreground tabular-nums">
                  {formatRate(item.currentRate)}
                </span>
              </span>
            );
          })}
        </div>
      </CardHeader>
      <CardContent>
        <div
          ref={containerRef}
          className="w-full overflow-hidden"
          aria-label="Stacked live throughput chart for top 5 apps and remaining traffic"
        />
      </CardContent>
    </Card>
  );
}
