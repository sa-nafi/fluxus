import { ArrowDown, ArrowUp } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes } from "@/lib/format";
import { useHistoryStore } from "@/store/historyStore";
import type { TotalUsage } from "@/types/generated/TotalUsage";

interface SummaryCardProps {
  title: string;
  usage: TotalUsage;
}

function SummaryCard({ title, usage }: SummaryCardProps) {
  const combined = usage.rxBytes + usage.txBytes;

  return (
    <Card>
      <CardHeader className="pb-1">
        <CardTitle className="text-sm font-medium text-muted-foreground">
          {title}
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-2">
        <p className="text-2xl font-semibold tracking-tight tabular-nums">
          {formatBytes(combined)}
        </p>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
          <span className="inline-flex items-center gap-1 tabular-nums">
            <ArrowDown
              aria-hidden="true"
              className="size-3.5 text-sky-500 dark:text-sky-400"
            />
            <span>Download:</span>
            <span className="font-medium text-foreground">
              {formatBytes(usage.rxBytes)}
            </span>
          </span>
          <span className="inline-flex items-center gap-1 tabular-nums">
            <ArrowUp
              aria-hidden="true"
              className="size-3.5 text-violet-500 dark:text-violet-400"
            />
            <span>Upload:</span>
            <span className="font-medium text-foreground">
              {formatBytes(usage.txBytes)}
            </span>
          </span>
        </div>
      </CardContent>
    </Card>
  );
}

/** Three summary cards showing All-time, Today, and This month download/upload/combined totals. */
export function UsageSummary() {
  const { totalUsage, todayUsage, monthUsage } = useHistoryStore(
    useShallow((state) => ({
      totalUsage: state.totalUsage,
      todayUsage: state.todayUsage,
      monthUsage: state.monthUsage,
    })),
  );

  return (
    <section
      aria-label="Usage summary totals"
      className="grid grid-cols-1 gap-4 sm:grid-cols-3"
    >
      <SummaryCard title="All-time total" usage={totalUsage} />
      <SummaryCard title="Today" usage={todayUsage} />
      <SummaryCard title="This month" usage={monthUsage} />
    </section>
  );
}
