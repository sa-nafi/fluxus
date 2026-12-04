import { WifiOff } from "lucide-react";
import { BandwidthChart } from "@/components/BandwidthChart";
import { InterfaceSelect } from "@/components/InterfaceSelect";
import { SpeedCards } from "@/components/SpeedCards";
import { StatusBadge } from "@/components/StatusBadge";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { useNetworkStore } from "@/store/networkStore";

function LoadingSkeleton() {
  return (
    <div className="space-y-4" aria-label="Loading network metrics">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Card>
          <CardHeader className="pb-2">
            <Skeleton className="h-4 w-24" />
          </CardHeader>
          <CardContent className="space-y-2">
            <Skeleton className="h-8 w-36" />
            <Skeleton className="h-3 w-28" />
          </CardContent>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <Skeleton className="h-4 w-24" />
          </CardHeader>
          <CardContent className="space-y-2">
            <Skeleton className="h-8 w-36" />
            <Skeleton className="h-3 w-28" />
          </CardContent>
        </Card>
      </div>
      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-44" />
        </CardHeader>
        <CardContent>
          <Skeleton className="h-[280px] w-full" />
        </CardContent>
      </Card>
    </div>
  );
}

/** Main live network activity dashboard layout. */
export function Dashboard() {
  const status = useNetworkStore((state) => state.status);
  const hasTick = useNetworkStore((state) => state.latestTick !== null);
  const interfaceCount = useNetworkStore(
    (state) => state.latestTick?.interfaces.length ?? 0,
  );

  return (
    <div className="flex min-h-screen flex-col bg-background text-foreground">
      <header className="border-b border-border px-6 py-4">
        <div className="mx-auto flex w-full max-w-6xl flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <h1 className="text-xl font-semibold tracking-tight">Fluxus</h1>
            <StatusBadge />
          </div>
          <InterfaceSelect />
        </div>
      </header>

      <main className="mx-auto flex w-full max-w-6xl flex-1 flex-col gap-4 p-6">
        {!hasTick && status === "connecting" ? (
          <LoadingSkeleton />
        ) : hasTick && interfaceCount === 0 ? (
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2 text-base">
                <WifiOff
                  aria-hidden="true"
                  className="size-4 text-muted-foreground"
                />
                No network interfaces found
              </CardTitle>
            </CardHeader>
            <CardContent>
              <p className="text-sm text-muted-foreground">
                Fluxus did not detect any active or reporting network interfaces
                in /proc/net/dev.
              </p>
            </CardContent>
          </Card>
        ) : (
          <>
            <SpeedCards />
            <BandwidthChart />
          </>
        )}
      </main>
    </div>
  );
}
