import { useEffect } from "react";
import { AlertCircle, BarChart3, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { ExportButton } from "@/components/history/ExportButton";
import { InterfaceBreakdown } from "@/components/history/InterfaceBreakdown";
import { UsageChart } from "@/components/history/UsageChart";
import { UsageSummary } from "@/components/history/UsageSummary";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { useHistoryStore } from "@/store/historyStore";

const TODAY_REFRESH_INTERVAL_MS = 30_000;

function HistorySkeleton() {
  return (
    <div className="space-y-4" aria-label="Loading usage history">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        {[0, 1, 2].map((idx) => (
          <Card key={idx}>
            <CardHeader className="pb-2">
              <Skeleton className="h-4 w-24" />
            </CardHeader>
            <CardContent className="space-y-2">
              <Skeleton className="h-7 w-28" />
              <Skeleton className="h-3 w-40" />
            </CardContent>
          </Card>
        ))}
      </div>
      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-36" />
        </CardHeader>
        <CardContent>
          <Skeleton className="h-[280px] w-full" />
        </CardContent>
      </Card>
      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-40" />
        </CardHeader>
        <CardContent className="space-y-2">
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-6 w-full" />
        </CardContent>
      </Card>
    </div>
  );
}

interface HistoryViewProps {
  /** Whether the History tab is currently active/visible. */
  isActive: boolean;
}

/** Persistent network usage history view with summary cards, bar chart, breakdown, and export. */
export function HistoryView({ isActive }: HistoryViewProps) {
  const { loading, error, hasLoaded, totalUsage, interfaceBreakdown, refresh } =
    useHistoryStore(
      useShallow((state) => ({
        loading: state.loading,
        error: state.error,
        hasLoaded: state.hasLoaded,
        totalUsage: state.totalUsage,
        interfaceBreakdown: state.interfaceBreakdown,
        refresh: state.refresh,
      })),
    );

  useEffect(() => {
    if (!isActive) {
      return;
    }

    void refresh();

    const intervalId = window.setInterval(() => {
      if (document.visibilityState === "visible") {
        void refresh({ background: true });
      }
    }, TODAY_REFRESH_INTERVAL_MS);

    const handleVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        void refresh({ background: true });
      }
    };
    document.addEventListener("visibilitychange", handleVisibilityChange);

    return () => {
      window.clearInterval(intervalId);
      document.removeEventListener("visibilitychange", handleVisibilityChange);
    };
  }, [isActive, refresh]);

  const isEmpty =
    hasLoaded &&
    totalUsage.rxBytes === 0 &&
    totalUsage.txBytes === 0 &&
    interfaceBreakdown.length === 0;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">
          Persisted bandwidth usage across reboots
        </p>
        <div className="flex items-center gap-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => void refresh()}
            aria-label="Refresh usage history"
          >
            <RefreshCw aria-hidden="true" className="size-3.5" />
            <span>Refresh</span>
          </Button>
          <ExportButton />
        </div>
      </div>

      {loading && !hasLoaded ? (
        <HistorySkeleton />
      ) : error && !hasLoaded ? (
        <Card role="alert">
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base text-destructive">
              <AlertCircle aria-hidden="true" className="size-4" />
              Failed to load usage history
            </CardTitle>
          </CardHeader>
          <CardContent className="flex flex-wrap items-center justify-between gap-4">
            <p className="text-sm text-muted-foreground">{error}</p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void refresh()}
            >
              Retry
            </Button>
          </CardContent>
        </Card>
      ) : isEmpty ? (
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <BarChart3
                aria-hidden="true"
                className="size-4 text-muted-foreground"
              />
              No usage data yet
            </CardTitle>
          </CardHeader>
          <CardContent>
            <p className="text-sm text-muted-foreground">
              No usage recorded yet. Keep Fluxus running to start collecting
              data.
            </p>
          </CardContent>
        </Card>
      ) : (
        <>
          {error && (
            <Card role="alert">
              <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
                <p className="text-xs text-destructive">{error}</p>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void refresh()}
                >
                  Retry
                </Button>
              </CardContent>
            </Card>
          )}
          <UsageSummary />
          <UsageChart />
          <InterfaceBreakdown />
        </>
      )}
    </div>
  );
}
