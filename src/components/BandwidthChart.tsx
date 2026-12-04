import { useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatAxisRate } from "@/lib/format";
import { selectSeries, useNetworkStore } from "@/store/networkStore";

const CHART_HEIGHT = 280;
const ROLLING_WINDOW_SECS = 120;

interface ChartThemeColors {
  axisText: string;
  grid: string;
  rxStroke: string;
  rxFill: string;
  txStroke: string;
  txFill: string;
}

function getThemeColors(): ChartThemeColors {
  const isDark = document.documentElement.classList.contains("dark");
  if (isDark) {
    return {
      axisText: "#a1a1aa",
      grid: "rgba(255, 255, 255, 0.08)",
      rxStroke: "#38bdf8",
      rxFill: "rgba(56, 189, 248, 0.18)",
      txStroke: "#a78bfa",
      txFill: "rgba(167, 139, 250, 0.16)",
    };
  }
  return {
    axisText: "#52525b",
    grid: "rgba(0, 0, 0, 0.08)",
    rxStroke: "#0ea5e9",
    rxFill: "rgba(14, 165, 233, 0.14)",
    txStroke: "#8b5cf6",
    txFill: "rgba(139, 92, 246, 0.12)",
  };
}

/**
 * Rolling 2-minute uPlot bandwidth chart. Instantiates uPlot once on mount
 * and pushes updates imperatively via `setData` without React re-renders.
 */
export function BandwidthChart() {
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) {
      return;
    }

    const initialState = useNetworkStore.getState();
    let prevSeries = selectSeries(initialState);
    let prevSelected = initialState.selectedInterface;

    const initialWidth = Math.max(container.clientWidth, 320);

    const opts: uPlot.Options = {
      width: initialWidth,
      height: CHART_HEIGHT,
      legend: { show: false },
      cursor: {
        drag: { x: false, y: false },
        points: { show: true },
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
          stroke: () => getThemeColors().axisText,
          grid: { stroke: () => getThemeColors().grid, width: 1 },
          ticks: { stroke: () => getThemeColors().grid, width: 1 },
          font: "11px sans-serif",
        },
        {
          size: 80,
          stroke: () => getThemeColors().axisText,
          grid: { stroke: () => getThemeColors().grid, width: 1 },
          ticks: { stroke: () => getThemeColors().grid, width: 1 },
          font: "11px sans-serif",
          values: (_u, vals) => vals.map((v) => formatAxisRate(v)),
        },
      ],
      series: [
        {},
        {
          label: "Download",
          width: 2,
          stroke: () => getThemeColors().rxStroke,
          fill: () => getThemeColors().rxFill,
          points: { show: false },
        },
        {
          label: "Upload",
          width: 2,
          stroke: () => getThemeColors().txStroke,
          fill: () => getThemeColors().txFill,
          points: { show: false },
        },
      ],
    };

    const chart = new uPlot(
      opts,
      [prevSeries.timestamps, prevSeries.rx, prevSeries.tx],
      container,
    );

    const unsubscribe = useNetworkStore.subscribe((state) => {
      const nextSeries = selectSeries(state);
      if (
        nextSeries !== prevSeries ||
        state.selectedInterface !== prevSelected
      ) {
        prevSeries = nextSeries;
        prevSelected = state.selectedInterface;
        chart.setData([nextSeries.timestamps, nextSeries.rx, nextSeries.tx]);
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

    const themeObserver = new MutationObserver(() => {
      chart.redraw(true, true);
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class"],
    });

    return () => {
      unsubscribe();
      resizeObserver.disconnect();
      themeObserver.disconnect();
      chart.destroy();
    };
  }, []);

  return (
    <Card>
      <CardHeader className="flex flex-row items-center justify-between gap-4 pb-2">
        <CardTitle className="text-sm font-medium text-muted-foreground">
          Bandwidth (Last 2 Minutes)
        </CardTitle>
        <div className="flex items-center gap-4 text-xs text-muted-foreground">
          <span className="inline-flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className="size-2.5 rounded-full bg-sky-500 dark:bg-sky-400"
            />
            Download
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className="size-2.5 rounded-full bg-violet-500 dark:bg-violet-400"
            />
            Upload
          </span>
        </div>
      </CardHeader>
      <CardContent>
        <div
          ref={containerRef}
          role="region"
          aria-label="Live bandwidth chart"
          className="min-h-[280px] w-full overflow-hidden"
        />
      </CardContent>
    </Card>
  );
}
