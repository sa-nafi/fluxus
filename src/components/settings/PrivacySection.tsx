import { ShieldCheck } from "lucide-react";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import type { DbInfo } from "@/types/generated/DbInfo";

interface PrivacySectionProps {
  dbInfo: DbInfo | null;
}

/** Plain-language summary of local persistence and privacy guarantees with live table row counts. */
export function PrivacySection({ dbInfo }: PrivacySectionProps) {
  const counts = dbInfo?.rowCounts;

  const storedItems = [
    {
      label: "Hourly interface totals",
      table: "usage_hourly",
      count: counts ? counts.usageHourly.toLocaleString() : "—",
      detail: "UTC hour-aligned received and transmitted byte deltas per NIC.",
    },
    {
      label: "Application metadata",
      table: "apps",
      count: counts ? counts.apps.toLocaleString() : "—",
      detail:
        "Resolved app display names, executable/script IDs, and first/last seen timestamps.",
    },
    {
      label: "Hourly per-application totals",
      table: "app_usage_iface_hourly",
      count: counts ? counts.appUsageIfaceHourly.toLocaleString() : "—",
      detail:
        "UTC hour-aligned acknowledged TCP payload byte deltas per application and interface.",
    },
    {
      label: "Data cap threshold events",
      table: "cap_events",
      count: counts ? counts.capEvents.toLocaleString() : "—",
      detail:
        "Deduplicated threshold crossings per cap period so restarts do not re-fire.",
    },
    {
      label: "Fired alert history",
      table: "alerts",
      count: counts ? counts.alerts.toLocaleString() : "—",
      detail:
        "Up to 200 recent cap and rate alert titles, messages, and times.",
    },
    {
      label: "Database schema metadata",
      table: "meta",
      count: counts ? counts.meta.toLocaleString() : "—",
      detail: "Schema version number for non-destructive upgrades.",
    },
  ];

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <ShieldCheck aria-hidden="true" className="size-4 text-emerald-500" />
          Privacy &amp; What Fluxus Stores
        </CardTitle>
        <CardDescription>
          Fluxus aggregates all counters locally before storage and sends no
          telemetry.
        </CardDescription>
      </CardHeader>

      <CardContent className="space-y-4">
        <div className="rounded-lg border border-border bg-muted/30 px-3.5 py-2.5 text-xs text-muted-foreground">
          <strong className="text-foreground">Never stored or exported:</strong>{" "}
          Fluxus stores no remote IP addresses, hostnames, remote peer ports,
          URLs, DNS queries, or packet payloads, and makes no outbound network
          connections.
        </div>

        <ul className="divide-y divide-border rounded-lg border border-border">
          {storedItems.map((item) => (
            <li
              key={item.table}
              className="flex flex-col gap-1 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between"
            >
              <div>
                <p className="text-sm font-medium">
                  {item.label}{" "}
                  <code className="text-xs text-muted-foreground">
                    ({item.table})
                  </code>
                </p>
                <p className="text-xs text-muted-foreground">{item.detail}</p>
              </div>
              <span className="shrink-0 text-xs font-medium text-foreground tabular-nums">
                {item.count} rows
              </span>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
