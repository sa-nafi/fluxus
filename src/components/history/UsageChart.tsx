import { useShallow } from "zustand/react/shallow";
import {
  UsageBarChart,
  UsageBarLegend,
} from "@/components/history/UsageBarChart";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import type { HistoryRange } from "@/lib/history";
import { useHistoryStore } from "@/store/historyStore";

const RANGE_OPTIONS: { value: HistoryRange; label: string }[] = [
  { value: "7d", label: "7 days" },
  { value: "30d", label: "30 days" },
  { value: "12m", label: "12 months" },
];

/**
 * Grouped download vs upload bar chart card for overall interface usage history.
 */
export function UsageChart() {
  const { range, chartBuckets, setRange } = useHistoryStore(
    useShallow((state) => ({
      range: state.range,
      chartBuckets: state.chartBuckets,
      setRange: state.setRange,
    })),
  );

  return (
    <Card>
      <CardHeader className="flex flex-wrap items-center justify-between gap-4 pb-2">
        <div className="flex flex-wrap items-center gap-4">
          <CardTitle className="text-sm font-medium text-muted-foreground">
            Usage History
          </CardTitle>
          <UsageBarLegend />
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
        <UsageBarChart
          buckets={chartBuckets}
          ariaLabel="Historical bandwidth usage bar chart"
        />
      </CardContent>
    </Card>
  );
}
