import { ArrowDown, ArrowUp } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes, formatRate } from "@/lib/format";
import { selectCurrentStats, useNetworkStore } from "@/store/networkStore";

/** Displays current download and upload rates along with session totals. */
export function SpeedCards() {
  const { rxBytesPerSec, txBytesPerSec, sessionRx, sessionTx } =
    useNetworkStore(useShallow(selectCurrentStats));

  return (
    <section
      aria-label="Current bandwidth speeds"
      className="grid grid-cols-1 gap-4 sm:grid-cols-2"
    >
      <Card>
        <CardHeader className="flex flex-row items-center justify-between pb-1">
          <CardTitle className="text-sm font-medium text-muted-foreground">
            Download
          </CardTitle>
          <ArrowDown
            aria-hidden="true"
            className="size-4 text-sky-500 dark:text-sky-400"
          />
        </CardHeader>
        <CardContent className="space-y-1">
          <p className="text-3xl font-semibold tracking-tight tabular-nums">
            {formatRate(rxBytesPerSec)}
          </p>
          <p className="text-xs text-muted-foreground tabular-nums">
            Session: {formatBytes(sessionRx)}
          </p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="flex flex-row items-center justify-between pb-1">
          <CardTitle className="text-sm font-medium text-muted-foreground">
            Upload
          </CardTitle>
          <ArrowUp
            aria-hidden="true"
            className="size-4 text-violet-500 dark:text-violet-400"
          />
        </CardHeader>
        <CardContent className="space-y-1">
          <p className="text-3xl font-semibold tracking-tight tabular-nums">
            {formatRate(txBytesPerSec)}
          </p>
          <p className="text-xs text-muted-foreground tabular-nums">
            Session: {formatBytes(sessionTx)}
          </p>
        </CardContent>
      </Card>
    </section>
  );
}
