import { Badge } from "@/components/ui/badge";
import { useNetworkStore, type ConnectionStatus } from "@/store/networkStore";

const STATUS_META: Record<
  ConnectionStatus,
  { label: string; dotClass: string }
> = {
  connecting: {
    label: "Connecting",
    dotClass: "bg-muted-foreground animate-pulse",
  },
  live: {
    label: "Live",
    dotClass: "bg-emerald-500",
  },
  stale: {
    label: "Stale",
    dotClass: "bg-amber-500",
  },
};

/** Displays the live/stale/connecting state of the backend sampler feed. */
export function StatusBadge() {
  const status = useNetworkStore((state) => state.status);
  const meta = STATUS_META[status];

  return (
    <Badge
      variant="outline"
      aria-live="polite"
      aria-label={`Connection status: ${meta.label}`}
      className="gap-1.5 px-2.5 py-1 text-xs font-medium"
    >
      <span
        aria-hidden="true"
        className={`size-2 rounded-full ${meta.dotClass}`}
      />
      <span>{meta.label}</span>
    </Badge>
  );
}
