import { RotateCcw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";
import type { ThemePreference } from "@/types/generated/ThemePreference";

const INTERVAL_OPTIONS = [
  { label: "0.5s", ms: 500 },
  { label: "1s", ms: 1_000 },
  { label: "2s", ms: 2_000 },
  { label: "5s", ms: 5_000 },
] as const;

const THEME_OPTIONS: { label: string; value: ThemePreference }[] = [
  { label: "System", value: "system" },
  { label: "Light", value: "light" },
  { label: "Dark", value: "dark" },
];

interface GeneralSettingsSectionProps {
  /** Whether a Linux StatusNotifier/AppIndicator tray host is available (`undefined` while loading). */
  trayAvailable?: boolean;
}

/** General preferences section (theme, sampling interval, loopback exclusion, tray, and autostart). */
export function GeneralSettingsSection({
  trayAvailable,
}: GeneralSettingsSectionProps = {}) {
  const {
    settings,
    updating,
    error,
    lastAdjusted,
    updateSettings,
    resetSettings,
  } = useSettingsStore(
    useShallow((state) => ({
      settings: state.settings,
      updating: state.updating,
      error: state.error,
      lastAdjusted: state.lastAdjusted,
      updateSettings: state.updateSettings,
      resetSettings: state.resetSettings,
    })),
  );

  function handlePatch(patch: Parameters<typeof updateSettings>[0]) {
    void updateSettings(patch).catch(() => {
      // Error state and rollback are handled inside settingsStore.
    });
  }

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3">
        <div>
          <CardTitle>General</CardTitle>
          <CardDescription>
            Configure appearance, sampling cadence, and traffic scope.
          </CardDescription>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={updating}
          onClick={() => void resetSettings().catch(() => {})}
        >
          <RotateCcw aria-hidden="true" className="size-3.5" />
          Reset preferences
        </Button>
      </CardHeader>

      <CardContent className="space-y-5">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="space-y-1">
            <p className="text-sm font-medium">Theme</p>
            <p className="text-xs text-muted-foreground">
              Choose how Fluxus renders charts, tables, and surfaces. Default:{" "}
              <span className="font-medium text-foreground">System</span>
            </p>
          </div>
          <div role="group" aria-label="Theme" className="inline-flex gap-1.5">
            {THEME_OPTIONS.map((opt) => (
              <Button
                key={opt.value}
                type="button"
                size="sm"
                disabled={updating}
                variant={settings.theme === opt.value ? "default" : "outline"}
                aria-pressed={settings.theme === opt.value}
                onClick={() => handlePatch({ theme: opt.value })}
              >
                {opt.label}
              </Button>
            ))}
          </div>
        </div>

        <Separator />

        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="space-y-1">
            <p className="text-sm font-medium">Sample interval</p>
            <p className="text-xs text-muted-foreground">
              How frequently Fluxus polls interface counters and TCP sockets
              (250 ms to 10 s). Default:{" "}
              <span className="font-medium text-foreground">1s</span>
            </p>
          </div>
          <div
            role="group"
            aria-label="Sample interval"
            className="inline-flex gap-1.5"
          >
            {INTERVAL_OPTIONS.map((opt) => (
              <Button
                key={opt.ms}
                type="button"
                size="sm"
                disabled={updating}
                variant={
                  settings.sampleIntervalMs === opt.ms ? "default" : "outline"
                }
                aria-pressed={settings.sampleIntervalMs === opt.ms}
                onClick={() => handlePatch({ sampleIntervalMs: opt.ms })}
              >
                {opt.label}
              </Button>
            ))}
          </div>
        </div>

        <Separator />

        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="space-y-1">
            <p className="text-sm font-medium">Exclude loopback traffic</p>
            <p className="text-xs text-muted-foreground">
              Skip local-only TCP sockets (127.0.0.0/8 and ::1) in per-app
              activity stats. Default:{" "}
              <span className="font-medium text-foreground">
                {DEFAULT_SETTINGS.excludeLoopback ? "On" : "Off"}
              </span>
            </p>
          </div>
          <div
            role="group"
            aria-label="Exclude loopback traffic"
            className="inline-flex gap-1.5"
          >
            <Button
              type="button"
              size="sm"
              disabled={updating}
              variant={settings.excludeLoopback ? "default" : "outline"}
              aria-pressed={settings.excludeLoopback}
              onClick={() => handlePatch({ excludeLoopback: true })}
            >
              On
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={updating}
              variant={!settings.excludeLoopback ? "default" : "outline"}
              aria-pressed={!settings.excludeLoopback}
              onClick={() => handlePatch({ excludeLoopback: false })}
            >
              Off
            </Button>
          </div>
        </div>

        <Separator />

        <div className="space-y-4">
          <div>
            <p className="text-sm font-medium">Desktop &amp; Background</p>
            <p className="text-xs text-muted-foreground">
              Control system tray behavior, startup visibility, and login
              autostart.
            </p>
          </div>

          {trayAvailable === false && (
            <div
              role="status"
              className="rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-foreground"
            >
              <span className="font-medium">
                Tray not available on this desktop.
              </span>{" "}
              <span className="text-muted-foreground">
                Close to tray and Start minimized require a StatusNotifier /
                AppIndicator host (see{" "}
                <code className="font-mono">docs/tray-and-gnome.md</code>).
              </span>
            </div>
          )}

          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-1">
              <p className="text-sm font-medium">Close to tray</p>
              <p className="text-xs text-muted-foreground">
                Hide Fluxus to the system tray instead of quitting when closing
                the window.
              </p>
            </div>
            <div
              role="group"
              aria-label="Close to tray"
              className="inline-flex gap-1.5"
            >
              <Button
                type="button"
                size="sm"
                disabled={updating || trayAvailable === false}
                variant={settings.closeToTray ? "default" : "outline"}
                aria-pressed={settings.closeToTray}
                onClick={() => handlePatch({ closeToTray: true })}
              >
                On
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={updating || trayAvailable === false}
                variant={!settings.closeToTray ? "default" : "outline"}
                aria-pressed={!settings.closeToTray}
                onClick={() => handlePatch({ closeToTray: false })}
              >
                Off
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-1">
              <p className="text-sm font-medium">Start minimized</p>
              <p className="text-xs text-muted-foreground">
                Launch hidden in the system tray (also triggered by{" "}
                <code className="font-mono">--minimized</code>).
              </p>
            </div>
            <div
              role="group"
              aria-label="Start minimized"
              className="inline-flex gap-1.5"
            >
              <Button
                type="button"
                size="sm"
                disabled={updating || trayAvailable === false}
                variant={settings.startMinimized ? "default" : "outline"}
                aria-pressed={settings.startMinimized}
                onClick={() => handlePatch({ startMinimized: true })}
              >
                On
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={updating || trayAvailable === false}
                variant={!settings.startMinimized ? "default" : "outline"}
                aria-pressed={!settings.startMinimized}
                onClick={() => handlePatch({ startMinimized: false })}
              >
                Off
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-1">
              <p className="text-sm font-medium">Launch at login</p>
              <p className="text-xs text-muted-foreground">
                Create a desktop autostart entry in{" "}
                <code className="font-mono">~/.config/autostart</code>.
              </p>
            </div>
            <div
              role="group"
              aria-label="Launch at login"
              className="inline-flex gap-1.5"
            >
              <Button
                type="button"
                size="sm"
                disabled={updating}
                variant={settings.autostart ? "default" : "outline"}
                aria-pressed={settings.autostart}
                onClick={() => handlePatch({ autostart: true })}
              >
                On
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={updating}
                variant={!settings.autostart ? "default" : "outline"}
                aria-pressed={!settings.autostart}
                onClick={() => handlePatch({ autostart: false })}
              >
                Off
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-1">
              <p className="text-sm font-medium">Reverse DNS lookups</p>
              <p className="text-xs text-muted-foreground">
                Resolve remote IP addresses to hostnames in the Connections tab.
                Enabling this makes Fluxus send DNS queries to your system
                resolver; hostnames are never saved or exported.
              </p>
            </div>
            <div
              role="group"
              aria-label="Reverse DNS lookups"
              className="inline-flex gap-1.5"
            >
              <Button
                type="button"
                size="sm"
                disabled={updating}
                variant={settings.reverseDnsEnabled ? "default" : "outline"}
                aria-pressed={settings.reverseDnsEnabled}
                onClick={() => handlePatch({ reverseDnsEnabled: true })}
              >
                On
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={updating}
                variant={!settings.reverseDnsEnabled ? "default" : "outline"}
                aria-pressed={!settings.reverseDnsEnabled}
                onClick={() => handlePatch({ reverseDnsEnabled: false })}
              >
                Off
              </Button>
            </div>
          </div>
        </div>

        {lastAdjusted.length > 0 && (
          <div
            role="status"
            className="rounded-md border border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground"
          >
            Adjusted fields:{" "}
            {lastAdjusted.map((a) => `${a.field} (${a.reason})`).join("; ")}
          </div>
        )}

        {error && (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
