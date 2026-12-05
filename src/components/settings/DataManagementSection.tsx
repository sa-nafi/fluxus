import { useState } from "react";
import {
  AlertTriangle,
  Archive,
  Eraser,
  FolderUp,
  HardDrive,
  Sparkles,
  Trash2,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { formatBytes } from "@/lib/format";
import {
  backupDatabase,
  openRestoreDialog,
  pruneNow,
  resetUsageData,
  restoreDatabase,
  saveBackupDialog,
  vacuumDb,
} from "@/lib/tauri";
import { useHistoryStore } from "@/store/historyStore";
import { useSettingsStore } from "@/store/settingsStore";
import type { DbInfo } from "@/types/generated/DbInfo";
import type { RestoreResult } from "@/types/generated/RestoreResult";

const RETENTION_OPTIONS = [
  { value: "forever", label: "Keep forever" },
  { value: "7", label: "7 days" },
  { value: "30", label: "30 days" },
  { value: "90", label: "90 days" },
  { value: "365", label: "365 days" },
] as const;

function formatBucketRange(
  oldestMs: number | null,
  newestMs: number | null,
): string {
  if (oldestMs === null || newestMs === null) {
    return "No recorded history yet";
  }
  const fmt = new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
  });
  const start = fmt.format(new Date(oldestMs));
  const end = fmt.format(new Date(newestMs));
  return start === end ? start : `${start} – ${end}`;
}

function defaultBackupFilename(): string {
  const d = new Date();
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `fluxus-backup-${yyyy}-${mm}-${dd}.db`;
}

interface DataManagementSectionProps {
  dbInfo: DbInfo | null;
  dbError: string | null;
  onRefreshDbInfo: () => Promise<void>;
}

/** Data management section: DB stats, retention policy, prune, vacuum, backup/restore, and reset. */
export function DataManagementSection({
  dbInfo,
  dbError,
  onRefreshDbInfo,
}: DataManagementSectionProps) {
  const { retentionDays, updating, updateSettings } = useSettingsStore(
    useShallow((state) => ({
      retentionDays: state.settings.retentionDays,
      updating: state.updating,
      updateSettings: state.updateSettings,
    })),
  );

  const [busyAction, setBusyAction] = useState<
    "prune" | "vacuum" | "backup" | "restore" | "reset" | null
  >(null);
  const [feedback, setFeedback] = useState<{
    kind: "info" | "error";
    message: string;
  } | null>(null);
  const [pendingRestorePath, setPendingRestorePath] = useState<string | null>(
    null,
  );
  const [stagedRestore, setStagedRestore] = useState<RestoreResult | null>(
    null,
  );
  const [resetDialogOpen, setResetDialogOpen] = useState(false);
  const [resetConfirmText, setResetConfirmText] = useState("");

  const retentionSelectValue =
    retentionDays === null ? "forever" : String(retentionDays);

  async function refreshHistoryStores() {
    await onRefreshDbInfo();
    await useHistoryStore.getState().refresh();
    if (useHistoryStore.getState().appsHasLoaded) {
      await useHistoryStore.getState().refreshApps();
    }
  }

  function handleRetentionChange(value: string) {
    const nextDays = value === "forever" ? null : Number.parseInt(value, 10);
    setFeedback(null);
    void updateSettings({
      retentionDays: Number.isFinite(nextDays) ? nextDays : null,
    }).catch(() => {});
  }

  async function handlePruneNow() {
    setBusyAction("prune");
    setFeedback(null);
    try {
      const deleted = await pruneNow();
      await refreshHistoryStores();
      setFeedback({
        kind: "info",
        message:
          deleted === 0
            ? "No expired usage rows matched the retention policy."
            : `Pruned ${deleted.toLocaleString()} expired hourly row(s).`,
      });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message: err instanceof Error ? err.message : "Prune failed",
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handleVacuum() {
    setBusyAction("vacuum");
    setFeedback(null);
    try {
      const result = await vacuumDb();
      await onRefreshDbInfo();
      setFeedback({
        kind: "info",
        message: `Vacuum complete (${formatBytes(result.sizeBeforeBytes)} → ${formatBytes(result.sizeAfterBytes)}).`,
      });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message: err instanceof Error ? err.message : "Vacuum failed",
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handleBackup() {
    setBusyAction("backup");
    setFeedback(null);
    try {
      const dest = await saveBackupDialog(defaultBackupFilename());
      if (!dest) {
        return;
      }
      await backupDatabase(dest);
      setFeedback({
        kind: "info",
        message: `Consistent database backup saved to ${dest}.`,
      });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message: err instanceof Error ? err.message : "Backup failed",
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handlePickRestoreFile() {
    setFeedback(null);
    try {
      const src = await openRestoreDialog();
      if (src) {
        setPendingRestorePath(src);
      }
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message:
          err instanceof Error
            ? err.message
            : "Could not open restore file picker",
      });
    }
  }

  async function handleConfirmRestore() {
    if (!pendingRestorePath) {
      return;
    }
    setBusyAction("restore");
    setFeedback(null);
    try {
      const result = await restoreDatabase(pendingRestorePath);
      setPendingRestorePath(null);
      setStagedRestore(result);
      setFeedback({
        kind: "info",
        message: `Restore staged (${result.status}). Safety backup saved to ${result.safetyBackupPath}.`,
      });
    } catch (err: unknown) {
      setPendingRestorePath(null);
      setFeedback({
        kind: "error",
        message:
          err instanceof Error ? err.message : "Restore validation failed",
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handleConfirmReset() {
    if (resetConfirmText !== "RESET") {
      return;
    }
    setBusyAction("reset");
    setFeedback(null);
    try {
      await resetUsageData(resetConfirmText);
      setResetDialogOpen(false);
      setResetConfirmText("");
      await refreshHistoryStores();
      setFeedback({
        kind: "info",
        message: "All persisted usage history has been cleared.",
      });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message:
          err instanceof Error ? err.message : "Failed to reset usage data",
      });
    } finally {
      setBusyAction(null);
    }
  }

  const totalRows = dbInfo
    ? dbInfo.rowCounts.usageHourly +
      dbInfo.rowCounts.apps +
      dbInfo.rowCounts.appUsageIfaceHourly
    : 0;

  return (
    <Card>
      <CardHeader>
        <CardTitle>Data</CardTitle>
        <CardDescription>
          Inspect SQLite usage storage, manage retention, create backups, or
          reset history.
        </CardDescription>
      </CardHeader>

      <CardContent className="space-y-5">
        {dbError ? (
          <div
            role="alert"
            className="rounded-lg border border-destructive/40 bg-destructive/5 px-3.5 py-2.5 text-xs text-destructive"
          >
            {dbError}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div className="rounded-lg border border-border bg-muted/20 p-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <HardDrive aria-hidden="true" className="size-3.5" />
                Database size
              </div>
              <p className="mt-1 text-base font-semibold tabular-nums">
                {dbInfo ? formatBytes(dbInfo.sizeBytes) : "—"}
              </p>
              <p className="text-xs text-muted-foreground tabular-nums">
                WAL: {dbInfo ? formatBytes(dbInfo.walSizeBytes) : "—"}
              </p>
            </div>

            <div className="rounded-lg border border-border bg-muted/20 p-3">
              <p className="text-xs text-muted-foreground">Usage rows</p>
              <p className="mt-1 text-base font-semibold tabular-nums">
                {dbInfo ? totalRows.toLocaleString() : "—"}
              </p>
              <p className="text-xs text-muted-foreground">
                Schema v{dbInfo?.schemaVersion ?? "—"}
              </p>
            </div>

            <div className="rounded-lg border border-border bg-muted/20 p-3">
              <p className="text-xs text-muted-foreground">Recorded span</p>
              <p className="mt-1 text-sm font-medium">
                {dbInfo
                  ? formatBucketRange(
                      dbInfo.oldestBucketMs,
                      dbInfo.newestBucketMs,
                    )
                  : "—"}
              </p>
              <p className="text-xs text-muted-foreground">
                {dbInfo
                  ? `${dbInfo.rowCounts.apps.toLocaleString()} tracked apps`
                  : ""}
              </p>
            </div>
          </div>
        )}

        <Separator />

        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="space-y-1">
            <label htmlFor="retention-select" className="text-sm font-medium">
              History retention
            </label>
            <p className="text-xs text-muted-foreground">
              Automatically prunes hourly buckets older than this window at
              startup and daily. Default:{" "}
              <span className="font-medium text-foreground">Keep forever</span>
            </p>
          </div>
          <Select
            value={retentionSelectValue}
            disabled={updating || busyAction !== null}
            onValueChange={handleRetentionChange}
          >
            <SelectTrigger
              id="retention-select"
              aria-label="History retention"
              className="w-44"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {RETENTION_OPTIONS.map((opt) => (
                <SelectItem key={opt.value} value={opt.value}>
                  {opt.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <Separator />

        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busyAction !== null || dbInfo === null}
            onClick={() => void handlePruneNow()}
          >
            <Eraser aria-hidden="true" className="size-3.5" />
            {busyAction === "prune" ? "Pruning..." : "Prune now"}
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busyAction !== null || dbInfo === null}
            onClick={() => void handleVacuum()}
          >
            <Sparkles aria-hidden="true" className="size-3.5" />
            {busyAction === "vacuum" ? "Vacuuming..." : "Vacuum"}
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busyAction !== null || dbInfo === null}
            onClick={() => void handleBackup()}
          >
            <Archive aria-hidden="true" className="size-3.5" />
            {busyAction === "backup" ? "Backing up..." : "Backup"}
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busyAction !== null || dbInfo === null}
            onClick={() => void handlePickRestoreFile()}
          >
            <FolderUp aria-hidden="true" className="size-3.5" />
            Restore
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={busyAction !== null || dbInfo === null}
            onClick={() => {
              setFeedback(null);
              setResetConfirmText("");
              setResetDialogOpen(true);
            }}
          >
            <Trash2 aria-hidden="true" className="size-3.5" />
            Reset all usage data
          </Button>
        </div>

        {stagedRestore && (
          <div
            role="status"
            className="flex items-start gap-2.5 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3.5 py-2.5 text-xs"
          >
            <AlertTriangle
              aria-hidden="true"
              className="mt-0.5 size-4 shrink-0 text-amber-500"
            />
            <div>
              <p className="font-medium text-foreground">
                Restart required to finish database restore
              </p>
              <p className="text-muted-foreground">
                Close and relaunch Fluxus to open the restored database.
                Pre-restore safety copy:{" "}
                <code>{stagedRestore.safetyBackupPath}</code>
              </p>
            </div>
          </div>
        )}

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
      </CardContent>

      {/* Restore confirmation dialog */}
      <Dialog
        open={pendingRestorePath !== null}
        onOpenChange={(open) => {
          if (!open && busyAction !== "restore") {
            setPendingRestorePath(null);
          }
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Stage database restore?</DialogTitle>
            <DialogDescription>
              Fluxus will validate the selected backup, save a safety copy of
              your current database, and stage the restored file to take effect
              on next launch.
            </DialogDescription>
          </DialogHeader>
          <p className="rounded-md bg-muted px-3 py-2 text-xs break-all text-foreground">
            {pendingRestorePath}
          </p>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={busyAction === "restore"}
              onClick={() => setPendingRestorePath(null)}
            >
              Cancel
            </Button>
            <Button
              type="button"
              variant="destructive"
              disabled={busyAction === "restore"}
              onClick={() => void handleConfirmRestore()}
            >
              {busyAction === "restore" ? "Validating..." : "Stage restore"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Reset confirmation dialog requiring RESET */}
      <Dialog
        open={resetDialogOpen}
        onOpenChange={(open) => {
          if (busyAction !== "reset") {
            setResetDialogOpen(open);
            if (!open) {
              setResetConfirmText("");
            }
          }
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Reset all usage data?</DialogTitle>
            <DialogDescription>
              This permanently deletes all recorded interface and per-app usage
              history. Type <strong>RESET</strong> below to confirm.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <label
              htmlFor="reset-confirmation-input"
              className="text-xs font-medium"
            >
              Confirmation token
            </label>
            <input
              id="reset-confirmation-input"
              type="text"
              value={resetConfirmText}
              onChange={(e) => setResetConfirmText(e.target.value)}
              placeholder="Type RESET"
              autoComplete="off"
              className="w-full rounded-md border border-input bg-background px-3 py-1.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50"
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={busyAction === "reset"}
              onClick={() => {
                setResetDialogOpen(false);
                setResetConfirmText("");
              }}
            >
              Cancel
            </Button>
            <Button
              type="button"
              variant="destructive"
              disabled={resetConfirmText !== "RESET" || busyAction === "reset"}
              onClick={() => void handleConfirmReset()}
            >
              {busyAction === "reset" ? "Resetting..." : "Confirm reset"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  );
}
