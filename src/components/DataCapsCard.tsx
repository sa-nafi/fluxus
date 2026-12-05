import { AlertTriangle, CheckCircle2, Gauge, OctagonAlert } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { formatBytes } from "@/lib/format";
import { useAlertsStore } from "@/store/alertsStore";
import { useSettingsStore } from "@/store/settingsStore";
import type { CapState } from "@/types/generated/CapState";

function getStateMeta(state: CapState) {
  switch (state) {
    case "exceeded":
      return {
        label: "Exceeded",
        icon: OctagonAlert,
        textClass: "text-destructive",
        indicatorClass: "bg-destructive",
      };
    case "warning":
      return {
        label: "Warning",
        icon: AlertTriangle,
        textClass: "text-amber-600 dark:text-amber-400",
        indicatorClass: "bg-amber-500",
      };
    default:
      return {
        label: "On track",
        icon: CheckCircle2,
        textClass: "text-emerald-600 dark:text-emerald-400",
        indicatorClass: "bg-emerald-500",
      };
  }
}

function formatPeriodEnd(periodEndMs: number): string {
  // periodEndMs is exclusive local midnight; show inclusive end date (-1s).
  return new Date(periodEndMs - 1_000).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
  });
}

/** Compact Live dashboard card displaying enabled data caps, progress bars, state icons, and projections. */
export function DataCapsCard() {
  const caps = useSettingsStore((state) => state.settings.dataCaps);
  const capStatuses = useAlertsStore(useShallow((state) => state.capStatuses));

  const enabledCaps = caps.filter((c) => c.enabled);
  if (enabledCaps.length === 0) {
    return null;
  }

  const statusByCapId = new Map(capStatuses.map((s) => [s.capId, s]));

  return (
    <Card>
      <CardHeader className="pb-2">
        <CardTitle className="flex items-center gap-2 text-sm font-medium">
          <Gauge aria-hidden="true" className="size-4 text-muted-foreground" />
          Data caps
        </CardTitle>
      </CardHeader>

      <CardContent className="space-y-3">
        {enabledCaps.map((cap) => {
          const status = statusByCapId.get(cap.id);
          const used = status?.usedBytes ?? 0;
          const limit = status?.limitBytes ?? cap.limitBytes;
          const percent = status?.percent ?? 0;
          const state = status?.state ?? "ok";
          const meta = getStateMeta(state);
          const StateIcon = meta.icon;

          return (
            <div key={cap.id} className="space-y-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex items-center gap-1.5 font-medium">
                  <StateIcon
                    aria-hidden="true"
                    className={`size-3.5 shrink-0 ${meta.textClass}`}
                  />
                  <span>{cap.name}</span>
                  <span className={`font-normal ${meta.textClass}`}>
                    ({meta.label})
                  </span>
                </div>
                <span className="tabular-nums text-muted-foreground">
                  {formatBytes(used)} / {formatBytes(limit)} (
                  {Math.round(percent)}%)
                </span>
              </div>

              <Progress
                value={percent}
                aria-label={`${cap.name} usage`}
                indicatorClassName={meta.indicatorClass}
              />

              <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span>
                  {status
                    ? `Resets after ${formatPeriodEnd(status.periodEndMs)}`
                    : "Evaluating..."}
                </span>
                {status?.projectedBytes !== null &&
                  status?.projectedBytes !== undefined && (
                    <span className="tabular-nums">
                      Projected: {formatBytes(status.projectedBytes)}
                    </span>
                  )}
              </div>
            </div>
          );
        })}
      </CardContent>
    </Card>
  );
}
