import { AlertCircle } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { AppIcon } from "@/components/AppIcon";
import {
  UsageBarChart,
  UsageBarLegend,
} from "@/components/history/UsageBarChart";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { formatBytes } from "@/lib/format";
import { formatEpochSeconds } from "@/lib/history";
import { useHistoryStore } from "@/store/historyStore";

/** Modal detail view showing a selected application's metadata and daily usage bar chart. */
export function AppDetail() {
  const {
    selectedApp,
    appDetailLoading,
    appDetailError,
    appDetailBuckets,
    appDetailAllTime,
    selectApp,
  } = useHistoryStore(
    useShallow((state) => ({
      selectedApp: state.selectedApp,
      appDetailLoading: state.appDetailLoading,
      appDetailError: state.appDetailError,
      appDetailBuckets: state.appDetailBuckets,
      appDetailAllTime: state.appDetailAllTime,
      selectApp: state.selectApp,
    })),
  );

  const allTimeCombined = appDetailAllTime
    ? appDetailAllTime.rxBytes + appDetailAllTime.txBytes
    : 0;

  return (
    <Dialog
      open={selectedApp !== null}
      onOpenChange={(open) => {
        if (!open) {
          void selectApp(null);
        }
      }}
    >
      <DialogContent className="max-w-2xl">
        {selectedApp && (
          <>
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2.5">
                <AppIcon
                  appId={selectedApp.appId}
                  name={selectedApp.name}
                  size={24}
                />
                <span>{selectedApp.name}</span>
              </DialogTitle>
              <DialogDescription className="truncate font-mono text-xs">
                {selectedApp.exePath ?? selectedApp.appId}
              </DialogDescription>
            </DialogHeader>

            <div className="grid grid-cols-1 gap-3 rounded-lg border border-border bg-muted/30 p-3 text-xs sm:grid-cols-3">
              <div>
                <div className="font-medium text-muted-foreground">
                  All-time total
                </div>
                <div className="mt-0.5 text-sm font-semibold text-foreground tabular-nums">
                  {appDetailAllTime ? formatBytes(allTimeCombined) : "—"}
                </div>
                {appDetailAllTime && (
                  <div className="text-muted-foreground tabular-nums">
                    {formatBytes(appDetailAllTime.rxBytes)} down ·{" "}
                    {formatBytes(appDetailAllTime.txBytes)} up
                  </div>
                )}
              </div>
              <div>
                <div className="font-medium text-muted-foreground">
                  First seen
                </div>
                <div className="mt-0.5 text-foreground">
                  {formatEpochSeconds(selectedApp.firstSeen)}
                </div>
              </div>
              <div>
                <div className="font-medium text-muted-foreground">
                  Last seen
                </div>
                <div className="mt-0.5 text-foreground">
                  {formatEpochSeconds(selectedApp.lastSeen)}
                </div>
              </div>
            </div>

            <div className="space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-xs font-medium text-muted-foreground">
                  Daily Download vs Upload
                </h3>
                <UsageBarLegend />
              </div>

              {appDetailLoading ? (
                <Skeleton className="h-[220px] w-full" />
              ) : appDetailError ? (
                <div
                  role="alert"
                  className="flex items-center justify-between gap-3 rounded-md border border-destructive/40 bg-destructive/5 p-3 text-xs"
                >
                  <span className="flex items-center gap-1.5 text-destructive">
                    <AlertCircle aria-hidden="true" className="size-4" />
                    {appDetailError}
                  </span>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => void selectApp(selectedApp)}
                  >
                    Retry
                  </Button>
                </div>
              ) : (
                <UsageBarChart
                  buckets={appDetailBuckets}
                  height={220}
                  ariaLabel={`Daily bandwidth history for ${selectedApp.name}`}
                />
              )}
            </div>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
