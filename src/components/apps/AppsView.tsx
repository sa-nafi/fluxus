import { useState } from "react";
import { Activity, AlertTriangle, Info, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { AppsTable } from "@/components/apps/AppsTable";
import { TopAppsChart } from "@/components/apps/TopAppsChart";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { useAppsStore } from "@/store/appsStore";
import { ALL_INTERFACES_KEY, useNetworkStore } from "@/store/networkStore";
import {
  APPS_LIMITATIONS_BANNER_ID,
  useSettingsStore,
} from "@/store/settingsStore";

function AppsLoadingSkeleton() {
  return (
    <div className="space-y-4" aria-label="Loading per-app metrics">
      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-56" />
        </CardHeader>
        <CardContent>
          <Skeleton className="h-[220px] w-full" />
        </CardContent>
      </Card>
      <Card>
        <CardHeader className="pb-3">
          <Skeleton className="h-4 w-40" />
        </CardHeader>
        <CardContent className="space-y-2.5">
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
        </CardContent>
      </Card>
    </div>
  );
}

/**
 * Live Per-App bandwidth tab displaying a dismissible limitations banner,
 * top-5 stacked throughput chart, and interactive stable-order app table.
 */
export function AppsView() {
  const { status, latestTick } = useAppsStore(
    useShallow((state) => ({
      status: state.status,
      latestTick: state.latestTick,
    })),
  );
  const selectedInterface = useNetworkStore((state) => state.selectedInterface);
  const { dismissedBanners, dismissBanner } = useSettingsStore(
    useShallow((state) => ({
      dismissedBanners: state.settings.dismissedBanners,
      dismissBanner: state.dismissBanner,
    })),
  );
  const bannerDismissed = dismissedBanners.includes(APPS_LIMITATIONS_BANNER_ID);
  const [limitsOpen, setLimitsOpen] = useState(false);

  async function handleDismissBanner() {
    try {
      await dismissBanner(APPS_LIMITATIONS_BANNER_ID);
    } catch {
      // Non-fatal: surface cleanly without disrupting the Apps view.
    }
  }

  const hasTick = latestTick !== null;
  const hasTraffic =
    latestTick !== null &&
    (latestTick.apps.length > 0 ||
      latestTick.other.rxBytesPerSec > 0 ||
      latestTick.other.txBytesPerSec > 0);

  return (
    <div className="space-y-4">
      {!bannerDismissed && (
        <div
          role="note"
          className="flex items-start justify-between gap-3 rounded-lg border border-border bg-muted/40 px-4 py-3 text-sm"
        >
          <div className="flex items-start gap-2.5">
            <Info
              aria-hidden="true"
              className="mt-0.5 size-4 shrink-0 text-muted-foreground"
            />
            <p className="text-muted-foreground">
              Per-app stats cover TCP traffic. UDP-based traffic (such as
              QUIC/HTTP-3, DNS, VoIP) appears under Other. Traffic from other
              users&apos; processes is grouped by user.{" "}
              <button
                type="button"
                onClick={() => setLimitsOpen(true)}
                className="font-medium text-foreground underline underline-offset-4 hover:text-primary focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              >
                Known limits
              </button>
            </p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => void handleDismissBanner()}
            aria-label="Dismiss notice"
            className="size-7 shrink-0 p-0 text-muted-foreground hover:text-foreground"
          >
            <X aria-hidden="true" className="size-4" />
          </Button>
        </div>
      )}

      {selectedInterface !== ALL_INTERFACES_KEY && (
        <div
          role="status"
          className="flex items-center gap-2 rounded-md border border-border/70 bg-muted/20 px-3.5 py-2 text-xs text-muted-foreground"
        >
          <Info aria-hidden="true" className="size-3.5 shrink-0" />
          <span>
            Per-app stats are host-wide across non-loopback interfaces (the Live
            tab is currently filtered to{" "}
            <strong className="font-medium text-foreground">
              {selectedInterface}
            </strong>
            ).
          </span>
        </div>
      )}

      {status === "unavailable" && (
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <AlertTriangle
                aria-hidden="true"
                className="size-4 text-amber-500"
              />
              Per-app monitoring is unavailable
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-2 text-sm text-muted-foreground">
            <p>
              Fluxus could not access kernel TCP socket diagnostics (
              <code>NETLINK_SOCK_DIAG</code>) on this system. Your kernel may
              lack <code>inet_diag</code> / <code>tcp_diag</code> support or
              permissions may restrict Netlink socket queries.
            </p>
            <p>
              Interface-level monitoring in the Live and History tabs continues
              working normally.
            </p>
          </CardContent>
        </Card>
      )}

      {status === "connecting" && !hasTick && <AppsLoadingSkeleton />}

      {status !== "unavailable" && hasTick && !hasTraffic && (
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <Activity
                aria-hidden="true"
                className="size-4 text-muted-foreground"
              />
              No per-app traffic yet
            </CardTitle>
          </CardHeader>
          <CardContent>
            <p className="text-sm text-muted-foreground">
              No active TCP socket traffic has been observed yet. Keep Fluxus
              running or generate network activity to populate per-app stats.
            </p>
          </CardContent>
        </Card>
      )}

      {status !== "unavailable" && hasTick && hasTraffic && (
        <>
          <TopAppsChart />
          <AppsTable />
        </>
      )}

      <Dialog open={limitsOpen} onOpenChange={setLimitsOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Per-App Monitoring Known Limits</DialogTitle>
            <DialogDescription>
              How Fluxus attributes Linux traffic without root privileges.
            </DialogDescription>
          </DialogHeader>
          <ul className="list-disc space-y-2 pl-5 text-sm text-muted-foreground">
            <li>
              <strong className="text-foreground">TCP payload only:</strong>{" "}
              Socket diagnostics report acknowledged TCP payload bytes. UDP/QUIC
              traffic (HTTP/3, DNS, video calls, gaming), protocol headers, and
              retransmissions appear under <em>Other / unattributed</em>.
            </li>
            <li>
              <strong className="text-foreground">
                Unprivileged /proc access:
              </strong>{" "}
              Processes owned by other users cannot be inspected via{" "}
              <code>/proc/&lt;pid&gt;/fd</code> and are grouped by user/system
              UID.
            </li>
            <li>
              <strong className="text-foreground">Short-lived sockets:</strong>{" "}
              Connections that open and close completely between 1-second polls
              disappear before the next dump and roll into <em>Other</em>.
            </li>
            <li>
              <strong className="text-foreground">Host-wide scope:</strong>{" "}
              Per-app statistics always aggregate non-loopback traffic across
              all active interfaces regardless of the Live tab&apos;s interface
              filter.
            </li>
          </ul>
        </DialogContent>
      </Dialog>
    </div>
  );
}
