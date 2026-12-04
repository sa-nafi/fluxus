import { useState } from "react";
import { Settings, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Separator } from "@/components/ui/separator";
import { resetUsageData, updateSettings } from "@/lib/tauri";
import { applyThemePreference } from "@/lib/theme";
import { useHistoryStore } from "@/store/historyStore";
import { useNetworkStore } from "@/store/networkStore";
import type { ThemePreference } from "@/types/generated/ThemePreference";

const INTERVAL_OPTIONS = [
  { label: "0.5s", ms: 500 },
  { label: "1s", ms: 1_000 },
  { label: "2s", ms: 2_000 },
] as const;

const THEME_OPTIONS: { label: string; value: ThemePreference }[] = [
  { label: "System", value: "system" },
  { label: "Light", value: "light" },
  { label: "Dark", value: "dark" },
];

/** Settings modal dialog for sample interval, theme preference, and usage data reset. */
export function SettingsDialog() {
  const { settings, setSettings } = useNetworkStore(
    useShallow((state) => ({
      settings: state.settings,
      setSettings: state.setSettings,
    })),
  );
  const [open, setOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [confirmReset, setConfirmReset] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [feedback, setFeedback] = useState<{
    kind: "info" | "error";
    message: string;
  } | null>(null);

  async function saveNextSettings(
    sampleIntervalMs: number,
    theme: ThemePreference,
  ) {
    setSaving(true);
    setFeedback(null);
    applyThemePreference(theme);

    try {
      const saved = await updateSettings({
        ...settings,
        sampleIntervalMs,
        theme,
      });
      setSettings(saved);
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message: err instanceof Error ? err.message : "Failed to save settings",
      });
    } finally {
      setSaving(false);
    }
  }

  async function handleConfirmReset() {
    setResetting(true);
    setFeedback(null);

    try {
      await resetUsageData();
      setConfirmReset(false);
      await useHistoryStore.getState().refresh();
      if (useHistoryStore.getState().appsHasLoaded) {
        await useHistoryStore.getState().refreshApps();
      }
      setFeedback({ kind: "info", message: "All usage history cleared." });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message:
          err instanceof Error ? err.message : "Failed to reset usage data",
      });
    } finally {
      setResetting(false);
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        setOpen(nextOpen);
        if (!nextOpen) {
          setConfirmReset(false);
          setFeedback(null);
        }
      }}
    >
      <DialogTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="icon"
          aria-label="Open settings"
        >
          <Settings aria-hidden="true" className="size-4" />
        </Button>
      </DialogTrigger>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Settings</DialogTitle>
          <DialogDescription>
            Configure sampling cadence, appearance, and stored history.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-5 py-2">
          <div className="space-y-2">
            <p className="text-sm font-medium">Sample interval</p>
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
                  disabled={saving}
                  variant={
                    settings.sampleIntervalMs === opt.ms ? "default" : "outline"
                  }
                  aria-pressed={settings.sampleIntervalMs === opt.ms}
                  onClick={() => void saveNextSettings(opt.ms, settings.theme)}
                >
                  {opt.label}
                </Button>
              ))}
            </div>
          </div>

          <div className="space-y-2">
            <p className="text-sm font-medium">Theme</p>
            <div
              role="group"
              aria-label="Theme"
              className="inline-flex gap-1.5"
            >
              {THEME_OPTIONS.map((opt) => (
                <Button
                  key={opt.value}
                  type="button"
                  size="sm"
                  disabled={saving}
                  variant={settings.theme === opt.value ? "default" : "outline"}
                  aria-pressed={settings.theme === opt.value}
                  onClick={() =>
                    void saveNextSettings(settings.sampleIntervalMs, opt.value)
                  }
                >
                  {opt.label}
                </Button>
              ))}
            </div>
          </div>

          <Separator />

          <div className="space-y-2.5">
            <p className="text-sm font-medium">Usage history</p>
            {!confirmReset ? (
              <Button
                type="button"
                variant="destructive"
                size="sm"
                onClick={() => {
                  setFeedback(null);
                  setConfirmReset(true);
                }}
              >
                <Trash2 aria-hidden="true" className="size-3.5" />
                Reset all usage data
              </Button>
            ) : (
              <div className="space-y-2 rounded-lg border border-destructive/40 bg-destructive/5 p-3">
                <p className="text-xs text-muted-foreground">
                  This permanently deletes all recorded usage history. Continue?
                </p>
                <div className="flex items-center gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={resetting}
                    onClick={() => setConfirmReset(false)}
                  >
                    Cancel
                  </Button>
                  <Button
                    type="button"
                    variant="destructive"
                    size="sm"
                    disabled={resetting}
                    onClick={() => void handleConfirmReset()}
                  >
                    {resetting ? "Resetting..." : "Confirm reset"}
                  </Button>
                </div>
              </div>
            )}
          </div>

          {feedback && (
            <p
              aria-live="polite"
              className={
                feedback.kind === "error"
                  ? "text-xs text-destructive"
                  : "text-xs text-muted-foreground"
              }
            >
              {feedback.message}
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
