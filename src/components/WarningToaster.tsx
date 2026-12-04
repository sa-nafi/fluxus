import { AlertTriangle, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import { useNetworkStore } from "@/store/networkStore";

/** Non-intrusive dismissible toast/alert stack for non-fatal backend warnings. */
export function WarningToaster() {
  const { warnings, dismissWarning } = useNetworkStore(
    useShallow((state) => ({
      warnings: state.warnings,
      dismissWarning: state.dismissWarning,
    })),
  );

  if (warnings.length === 0) {
    return null;
  }

  return (
    <aside
      aria-label="Backend warnings"
      className="fixed right-4 bottom-4 z-50 flex w-full max-w-sm flex-col gap-2"
    >
      {warnings.map((warning, index) => (
        <div
          key={`${warning.code}-${warning.timestampMs}-${index}`}
          role="alert"
          className="flex items-start gap-2.5 rounded-lg border border-amber-500/40 bg-card p-3 text-xs text-card-foreground shadow-lg"
        >
          <AlertTriangle
            aria-hidden="true"
            className="mt-0.5 size-4 shrink-0 text-amber-500"
          />
          <div className="min-w-0 flex-1 space-y-0.5">
            <p className="font-medium text-foreground">Warning</p>
            <p className="break-words text-muted-foreground">
              {warning.message}
            </p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Dismiss warning"
            onClick={() => dismissWarning(index)}
          >
            <X aria-hidden="true" className="size-3.5" />
          </Button>
        </div>
      ))}
    </aside>
  );
}
