import { useMemo } from "react";
import {
  AlertCircle,
  BarChart3,
  ChevronRight,
  Info,
  Search,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { AppIcon } from "@/components/AppIcon";
import { InterfaceSelect } from "@/components/InterfaceSelect";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { formatBytes } from "@/lib/format";
import type { AppHistoryRange } from "@/lib/history";
import { TOP_APPS_PAGE_LIMIT, useHistoryStore } from "@/store/historyStore";
import { ALL_INTERFACES_KEY } from "@/store/networkStore";

const APP_RANGE_OPTIONS: { value: AppHistoryRange; label: string }[] = [
  { value: "today", label: "Today" },
  { value: "thisMonth", label: "This month" },
  { value: "7d", label: "7 days" },
  { value: "30d", label: "30 days" },
  { value: "12m", label: "12 months" },
];

function TopAppsSkeleton() {
  return (
    <div className="space-y-4" aria-label="Loading per-app usage history">
      <Card>
        <CardContent className="grid grid-cols-1 gap-4 py-4 sm:grid-cols-3">
          {[0, 1, 2].map((i) => (
            <div key={i} className="space-y-1.5">
              <Skeleton className="h-3.5 w-28" />
              <Skeleton className="h-6 w-24" />
            </div>
          ))}
        </CardContent>
      </Card>
      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-36" />
        </CardHeader>
        <CardContent className="space-y-3">
          {[0, 1, 2, 3, 4].map((i) => (
            <Skeleton key={i} className="h-11 w-full" />
          ))}
        </CardContent>
      </Card>
    </div>
  );
}

/**
 * Ranked per-application history list with range filter, search,
 * proportional usage bars, attributed-vs-interface summary, and Show All expansion.
 */
export function TopAppsList() {
  const {
    appRange,
    appInterface,
    appInterfaces,
    appSearch,
    showAllApps,
    appsLoading,
    appsError,
    appsHasLoaded,
    topApps,
    appsSummary,
    setAppRange,
    setAppInterface,
    setAppSearch,
    setShowAllApps,
    refreshApps,
    selectApp,
  } = useHistoryStore(
    useShallow((state) => ({
      appRange: state.appRange,
      appInterface: state.appInterface,
      appInterfaces: state.appInterfaces,
      appSearch: state.appSearch,
      showAllApps: state.showAllApps,
      appsLoading: state.appsLoading,
      appsError: state.appsError,
      appsHasLoaded: state.appsHasLoaded,
      topApps: state.topApps,
      appsSummary: state.appsSummary,
      setAppRange: state.setAppRange,
      setAppInterface: state.setAppInterface,
      setAppSearch: state.setAppSearch,
      setShowAllApps: state.setShowAllApps,
      refreshApps: state.refreshApps,
      selectApp: state.selectApp,
    })),
  );

  const visibleApps = useMemo(() => {
    const query = appSearch.trim().toLowerCase();
    if (!query) {
      return topApps;
    }
    return topApps.filter((app) => app.name.toLowerCase().includes(query));
  }, [appSearch, topApps]);

  const maxTotal = useMemo(() => {
    if (topApps.length === 0) {
      return 1;
    }
    let maxVal = 0;
    for (const app of topApps) {
      const total = app.rxBytes + app.txBytes;
      if (total > maxVal) {
        maxVal = total;
      }
    }
    return maxVal > 0 ? maxVal : 1;
  }, [topApps]);

  const canExpand = showAllApps || topApps.length >= TOP_APPS_PAGE_LIMIT;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div
          role="group"
          aria-label="Per-app history range"
          className="inline-flex flex-wrap items-center gap-1"
        >
          {APP_RANGE_OPTIONS.map((opt) => (
            <Button
              key={opt.value}
              type="button"
              size="sm"
              variant={appRange === opt.value ? "default" : "outline"}
              aria-pressed={appRange === opt.value}
              onClick={() => void setAppRange(opt.value)}
            >
              {opt.label}
            </Button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <InterfaceSelect
            value={appInterface}
            onValueChange={(iface) => void setAppInterface(iface)}
            extraInterfaces={appInterfaces}
            ariaLabel="Filter per-app history by interface"
            className="h-8 w-44 bg-background"
          />

          <div className="relative">
            <Search
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <input
              type="search"
              value={appSearch}
              onChange={(e) => setAppSearch(e.target.value)}
              placeholder="Search apps by name..."
              aria-label="Search historical apps by name"
              className="h-8 w-52 rounded-md border border-input bg-background pr-2.5 pl-8 text-xs placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none sm:w-60"
            />
          </div>
        </div>
      </div>

      {appInterface !== ALL_INTERFACES_KEY && (
        <div
          role="status"
          className="flex items-center gap-2 rounded-md border border-border/70 bg-muted/20 px-3.5 py-2 text-xs text-muted-foreground"
        >
          <Info aria-hidden="true" className="size-3.5 shrink-0" />
          <span>
            Showing usage attributed to{" "}
            <strong className="font-medium text-foreground">
              {appInterface}
            </strong>
            . Legacy per-app usage recorded prior to interface tracking (
            <code>*</code>) is excluded when filtering by interface.
          </span>
        </div>
      )}

      {appsLoading && !appsHasLoaded ? (
        <TopAppsSkeleton />
      ) : appsError && !appsHasLoaded ? (
        <Card role="alert">
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base text-destructive">
              <AlertCircle aria-hidden="true" className="size-4" />
              Failed to load per-app history
            </CardTitle>
          </CardHeader>
          <CardContent className="flex flex-wrap items-center justify-between gap-4">
            <p className="text-sm text-muted-foreground">{appsError}</p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void refreshApps()}
            >
              Retry
            </Button>
          </CardContent>
        </Card>
      ) : appsHasLoaded && topApps.length === 0 ? (
        <div className="space-y-4">
          {appsError && (
            <Card role="alert">
              <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
                <p className="text-xs text-destructive">{appsError}</p>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void refreshApps()}
                >
                  Retry
                </Button>
              </CardContent>
            </Card>
          )}
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2 text-base">
                <BarChart3
                  aria-hidden="true"
                  className="size-4 text-muted-foreground"
                />
                No per-app history yet
              </CardTitle>
            </CardHeader>
            <CardContent>
              <p className="text-sm text-muted-foreground">
                No per-app data yet. Keep Fluxus running.
              </p>
            </CardContent>
          </Card>
        </div>
      ) : (
        <>
          {appsError && (
            <Card role="alert">
              <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
                <p className="text-xs text-destructive">{appsError}</p>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void refreshApps()}
                >
                  Retry
                </Button>
              </CardContent>
            </Card>
          )}
          <Card data-testid="apps-history-summary">
            <CardContent className="grid grid-cols-1 gap-4 py-4 sm:grid-cols-3">
              <div>
                <p className="text-xs font-medium text-muted-foreground">
                  Attributed apps (range)
                </p>
                <p className="mt-0.5 text-lg font-semibold tabular-nums">
                  {formatBytes(appsSummary.attributedTotal)}
                </p>
                <p className="text-xs text-muted-foreground tabular-nums">
                  {formatBytes(appsSummary.attributedRx)} down ·{" "}
                  {formatBytes(appsSummary.attributedTx)} up
                </p>
              </div>
              <div>
                <p className="text-xs font-medium text-muted-foreground">
                  Total interface usage (range)
                </p>
                <p className="mt-0.5 text-lg font-semibold tabular-nums">
                  {formatBytes(appsSummary.interfaceTotal)}
                </p>
                <p className="text-xs text-muted-foreground tabular-nums">
                  {formatBytes(appsSummary.interfaceRx)} down ·{" "}
                  {formatBytes(appsSummary.interfaceTx)} up
                </p>
              </div>
              <div>
                <p className="flex items-center gap-1 text-xs font-medium text-muted-foreground">
                  <span>Other (UDP, overhead, missed)</span>
                  <span
                    title="Difference between total interface counters and tracked TCP sockets: includes UDP/QUIC (HTTP/3, DNS, VoIP), L2/L3/L4 packet headers, retransmissions, and short-lived connections."
                    aria-label="Other explanation: includes UDP/QUIC traffic, packet headers, retransmissions, and short-lived sockets."
                    className="inline-flex items-center"
                  >
                    <Info aria-hidden="true" className="size-3.5" />
                  </span>
                </p>
                <p className="mt-0.5 text-lg font-semibold tabular-nums">
                  {formatBytes(appsSummary.otherTotal)}
                </p>
                <p className="text-xs text-muted-foreground tabular-nums">
                  {formatBytes(appsSummary.otherRx)} down ·{" "}
                  {formatBytes(appsSummary.otherTx)} up
                </p>
              </div>
            </CardContent>
          </Card>

          <Card>
            <CardHeader className="flex flex-row items-center justify-between gap-2 pb-2">
              <CardTitle className="text-sm font-medium text-muted-foreground">
                Top Applications
              </CardTitle>
              {canExpand && (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => void setShowAllApps(!showAllApps)}
                  className="h-7 text-xs"
                >
                  {showAllApps ? "Show top 15" : "Show all"}
                </Button>
              )}
            </CardHeader>
            <CardContent className="p-0">
              {visibleApps.length === 0 ? (
                <p className="px-6 py-6 text-center text-sm text-muted-foreground">
                  No applications match &ldquo;{appSearch}&rdquo;.
                </p>
              ) : (
                <ul
                  aria-label="Top applications by historical usage"
                  className="divide-y divide-border/60"
                >
                  {visibleApps.map((app) => {
                    const total = app.rxBytes + app.txBytes;
                    const barWidthPct = Math.max(
                      2,
                      Math.round((total / maxTotal) * 100),
                    );
                    return (
                      <li key={app.appId}>
                        <button
                          type="button"
                          onClick={() => void selectApp(app)}
                          className="flex w-full items-center gap-3 px-6 py-3 text-left transition-colors hover:bg-muted/30 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                        >
                          <AppIcon
                            appId={app.appId}
                            name={app.name}
                            size={24}
                          />
                          <div className="min-w-0 flex-1 space-y-1.5">
                            <div className="flex items-baseline justify-between gap-3">
                              <span
                                className="truncate text-sm font-medium text-foreground"
                                title={app.exePath ?? app.appId}
                              >
                                {app.name}
                              </span>
                              <span className="shrink-0 text-sm font-semibold tabular-nums">
                                {formatBytes(total)}
                              </span>
                            </div>
                            <div className="flex items-center gap-3">
                              <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                                <div
                                  className="h-full rounded-full bg-sky-500/80 dark:bg-sky-400/80"
                                  style={{ width: `${barWidthPct}%` }}
                                />
                              </div>
                              <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                                {formatBytes(app.rxBytes)} down ·{" "}
                                {formatBytes(app.txBytes)} up
                              </span>
                            </div>
                          </div>
                          <ChevronRight
                            aria-hidden="true"
                            className="size-4 shrink-0 text-muted-foreground"
                          />
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </CardContent>
          </Card>
        </>
      )}
    </div>
  );
}
