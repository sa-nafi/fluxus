import { useEffect, useState } from "react";
import { Activity, AlertTriangle, Info, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { AppsTable } from "@/components/apps/AppsTable";
import { TopAppsChart } from "@/components/apps/TopAppsChart";
import { InterfaceSelect } from "@/components/InterfaceSelect";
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
import { useNetworkStore } from "@/store/networkStore";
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

interface AppsViewProps {
  /** Whether the Apps tab is currently visible (used to seed initial scope from Live tab). */
  isActive?: boolean;
  /** Optional callback to jump to Connections tab pre-filtered to `appId`. */
  onViewConnections?: (appId: string) => void;
}

/**
 * Live Per-App bandwidth tab displaying an interface scope selector, dismissible limitations banner,
 * top-5 stacked throughput chart, and interactive stable-order app table.
 */
export function AppsView({
  isActive = true,
  onViewConnections,
}: AppsViewProps) {
  const {
    status,
    latestTick,
    selectedInterface,
    scopeInitialized,
    initScopeFromLive,
    setSelectedInterface,
  } = useAppsStore(
    useShallow((state) => ({
      status: state.status,
      latestTick: state.latestTick,
      selectedInterface: state.selectedInterface,
      scopeInitialized: state.scopeInitialized,
      initScopeFromLive: state.initScopeFromLive,
      setSelectedInterface: state.setSelectedInterface,
    })),
  );
  const { dismissedBanners, dismissBanner } = useSettingsStore(
    useShallow((state) => ({
      dismissedBanners: state.settings.dismissedBanners,
      dismissBanner: state.dismissBanner,
    })),
  );
  const bannerDismissed = dismissedBanners.includes(APPS_LIMITATIONS_BANNER_ID);
  const [limitsOpen, setLimitsOpen] = useState(false);

  useEffect(() => {
    if (isActive && !scopeInitialized) {
      initScopeFromLive(useNetworkStore.getState().selectedInterface);
    }
  }, [initScopeFromLive, isActive, scopeInitialized]);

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
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border/70 bg-muted/20 px-4 py-2.5">
        <div className="flex items-center gap-2.5">
          <span className="text-xs font-medium text-foreground">
            Interface scope
          </span>
          <InterfaceSelect
            value={selectedInterface}
            onValueChange={setSelectedInterface}
            ariaLabel="Per-app interface"
            className="h-8 w-44 bg-background"
          />
        </div>
        <p className="text-xs text-muted-foreground">
          Matched by each socket&apos;s local IP address (approximate on
          VPN/tunnel or policy-routed hosts).
        </p>
      </div>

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
              {selectedInterface === "all"
                ? "No active TCP socket traffic has been observed yet. Keep Fluxus running or generate network activity to populate per-app stats."
                : `No active TCP socket traffic attributed to ${selectedInterface} yet.`}
            </p>
          </CardContent>
        </Card>
      )}

      {status !== "unavailable" && hasTick && hasTraffic && (
        <>
          <TopAppsChart />
          <AppsTable onViewConnections={onViewConnections} />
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
              <strong className="text-foreground">
                Local-address interface approximation:
              </strong>{" "}
              Interface attribution matches each socket&apos;s local IP address
              to an interface. VPN/tunnel sockets are attributed to the tunnel
              interface (not the physical NIC), policy routing can send packets
              via another NIC, and unmatched addresses appear under{" "}
              <code>unknown</code>.
            </li>
          </ul>
        </DialogContent>
      </Dialog>
    </div>
  );
}
