import { Bell, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { useAlertsStore } from "@/store/alertsStore";

/** Header popover listing persisted cap and rate alerts with timestamps and a Clear action. */
export function AlertsPopover() {
  const { alerts, clearAlerts } = useAlertsStore(
    useShallow((state) => ({
      alerts: state.alerts,
      clearAlerts: state.clearAlerts,
    })),
  );

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          aria-label="Alert history"
          className="relative gap-1.5"
        >
          <Bell aria-hidden="true" className="size-3.5" />
          <span>Alerts</span>
          {alerts.length > 0 && (
            <Badge variant="secondary" className="h-4 px-1 text-[10px]">
              {alerts.length}
            </Badge>
          )}
        </Button>
      </PopoverTrigger>

      <PopoverContent className="w-88 p-0">
        <div className="flex items-center justify-between border-b border-border px-3.5 py-2.5">
          <span className="text-xs font-semibold">Recent alerts</span>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={alerts.length === 0}
            onClick={() => void clearAlerts().catch(() => {})}
          >
            <Trash2 aria-hidden="true" className="size-3" />
            Clear
          </Button>
        </div>

        {alerts.length === 0 ? (
          <p className="px-3.5 py-6 text-center text-xs text-muted-foreground">
            No alerts have fired yet.
          </p>
        ) : (
          <ul className="max-h-72 divide-y divide-border overflow-y-auto">
            {alerts.map((alert) => (
              <li key={alert.id} className="space-y-0.5 px-3.5 py-2.5 text-xs">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-foreground">
                    {alert.title}
                  </span>
                  <Badge variant="outline" className="text-[10px]">
                    {alert.kind === "cap" ? "Cap" : "Rate"}
                  </Badge>
                </div>
                <p className="text-muted-foreground">{alert.message}</p>
                <p className="text-[11px] text-muted-foreground/80">
                  {new Date(alert.firedAtMs).toLocaleString()}
                </p>
              </li>
            ))}
          </ul>
        )}
      </PopoverContent>
    </Popover>
  );
}
