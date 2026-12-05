import { BellRing, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import { useAlertsStore } from "@/store/alertsStore";

/** Dismissible in-app toast stack for `"fluxus://alert"` events. */
export function AlertToaster() {
  const { toasts, dismissToast } = useAlertsStore(
    useShallow((state) => ({
      toasts: state.toasts,
      dismissToast: state.dismissToast,
    })),
  );

  if (toasts.length === 0) {
    return null;
  }

  return (
    <aside
      aria-label="Fired alerts"
      className="fixed bottom-4 left-4 z-50 flex w-full max-w-sm flex-col gap-2"
    >
      {toasts.map((alert) => (
        <div
          key={alert.id}
          role="alert"
          className="flex items-start gap-2.5 rounded-lg border border-primary/40 bg-card p-3 text-xs text-card-foreground shadow-lg"
        >
          <BellRing
            aria-hidden="true"
            className="mt-0.5 size-4 shrink-0 text-primary"
          />
          <div className="min-w-0 flex-1 space-y-0.5">
            <p className="font-medium text-foreground">{alert.title}</p>
            <p className="break-words text-muted-foreground">{alert.message}</p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Dismiss alert"
            onClick={() => dismissToast(alert.id)}
          >
            <X aria-hidden="true" className="size-3.5" />
          </Button>
        </div>
      ))}
    </aside>
  );
}
