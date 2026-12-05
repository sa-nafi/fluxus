import { WifiOff } from "lucide-react";
import { BandwidthChart } from "@/components/BandwidthChart";
import { DataCapsCard } from "@/components/DataCapsCard";
import { SpeedCards } from "@/components/SpeedCards";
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

/** Live network activity dashboard panel. */
export function Dashboard() {
  const status = useNetworkStore((state) => state.status);
  const hasTick = useNetworkStore((state) => state.latestTick !== null);
  const interfaceCount = useNetworkStore(
    (state) => state.latestTick?.interfaces.length ?? 0,
  );

  if (!hasTick && status === "connecting") {
    return <LoadingSkeleton />;
  }

  if (hasTick && interfaceCount === 0) {
    return (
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
            Fluxus did not detect any active or reporting network interfaces in
            /proc/net/dev.
          </p>
        </CardContent>
      </Card>
    );
  }

  return (
    <div className="space-y-4">
      <SpeedCards />
      <DataCapsCard />
      <BandwidthChart />
    </div>
  );
}
