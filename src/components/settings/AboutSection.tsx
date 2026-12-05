import { useState } from "react";
import { Check, Copy } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import type { DiagnosticsInfo } from "@/types/generated/DiagnosticsInfo";

interface AboutSectionProps {
  diagnostics: DiagnosticsInfo | null;
  diagnosticsError: string | null;
}

function formatUptime(secs: number): string {
  if (secs < 60) {
    return `${secs}s`;
  }
  const mins = Math.floor(secs / 60);
  const remSecs = secs % 60;
  if (mins < 60) {
    return `${mins}m ${remSecs}s`;
  }
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return `${hours}h ${remMins}m`;
}

/** About & privacy-safe runtime diagnostics section with clipboard copy support. */
export function AboutSection({
  diagnostics,
  diagnosticsError,
}: AboutSectionProps) {
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState<string | null>(null);

  async function handleCopyDiagnostics() {
    if (!diagnostics) {
      return;
    }
    setCopyError(null);
    try {
      await navigator.clipboard.writeText(JSON.stringify(diagnostics, null, 2));
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_000);
    } catch (err: unknown) {
      setCopyError(
        err instanceof Error ? err.message : "Failed to copy diagnostics",
      );
    }
  }

  const rows = diagnostics
    ? [
        { label: "App version", value: diagnostics.appVersion },
        { label: "Tauri version", value: diagnostics.tauriVersion },
        { label: "WebView version", value: diagnostics.webviewVersion },
        { label: "Kernel", value: diagnostics.kernel },
        { label: "Distro", value: diagnostics.distro },
        {
          label: "NETLINK_SOCK_DIAG",
          value: diagnostics.sockDiagAvailable ? "Available" : "Unavailable",
        },
        { label: "Per-app collector", value: diagnostics.perAppStatus },
        {
          label: "Sampler status",
          value: diagnostics.samplerRunning ? "Running" : "Stopped",
        },
        {
          label: "System tray",
          value: diagnostics.trayAvailable ? "Available" : "Unavailable",
        },
        { label: "Uptime", value: formatUptime(diagnostics.uptimeSecs) },
        { label: "Database path", value: diagnostics.dbPath },
        { label: "Settings path", value: diagnostics.settingsPath },
      ]
    : [];

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3">
        <div>
          <CardTitle>About Fluxus</CardTitle>
          <CardDescription>
            {diagnostics
              ? `Version ${diagnostics.appVersion} · MIT License`
              : "MIT License"}
          </CardDescription>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!diagnostics}
          onClick={() => void handleCopyDiagnostics()}
        >
          {copied ? (
            <>
              <Check aria-hidden="true" className="size-3.5" />
              Copied
            </>
          ) : (
            <>
              <Copy aria-hidden="true" className="size-3.5" />
              Copy diagnostics
            </>
          )}
        </Button>
      </CardHeader>

      <CardContent className="space-y-3">
        {diagnosticsError ? (
          <p role="alert" className="text-xs text-destructive">
            {diagnosticsError}
          </p>
        ) : (
          <dl className="grid grid-cols-1 gap-x-6 gap-y-2 text-xs sm:grid-cols-2">
            {rows.map((row) => (
              <div
                key={row.label}
                className="flex items-baseline justify-between gap-2 border-b border-border/60 py-1.5"
              >
                <dt className="text-muted-foreground">{row.label}</dt>
                <dd className="truncate font-mono text-foreground">
                  {row.value}
                </dd>
              </div>
            ))}
          </dl>
        )}

        {copyError && (
          <p role="alert" className="text-xs text-destructive">
            {copyError}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
