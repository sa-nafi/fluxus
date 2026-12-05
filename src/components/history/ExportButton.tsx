import { useState } from "react";
import { ChevronDown, Download } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { defaultExportFilename } from "@/lib/history";
import { saveExportDialog, writeExportFile } from "@/lib/tauri";
import { useHistoryStore } from "@/store/historyStore";
import { ALL_INTERFACES_KEY } from "@/store/networkStore";
import type { ExportFormat } from "@/types/generated/ExportFormat";
import type { ExportScope } from "@/types/generated/ExportScope";

/** Dropdown action to export persisted interface or per-app usage history as CSV or JSON. */
export function ExportButton() {
  const [exporting, setExporting] = useState(false);
  const [feedback, setFeedback] = useState<{
    kind: "success" | "error";
    message: string;
  } | null>(null);

  async function handleExport(
    format: ExportFormat,
    scope: ExportScope = "interfaces",
  ) {
    setExporting(true);
    setFeedback(null);

    try {
      const path = await saveExportDialog(
        format,
        defaultExportFilename(format, new Date(), scope),
      );
      if (!path) {
        return;
      }
      const appInterface = useHistoryStore.getState().appInterface;
      const ifaceFilter =
        scope === "apps" && appInterface !== ALL_INTERFACES_KEY
          ? appInterface
          : null;
      await writeExportFile(path, format, scope, ifaceFilter);
      setFeedback({
        kind: "success",
        message: `Exported ${scope === "apps" ? "per-app " : ""}${format.toUpperCase()}`,
      });
    } catch (err: unknown) {
      setFeedback({
        kind: "error",
        message: err instanceof Error ? err.message : "Export failed",
      });
    } finally {
      setExporting(false);
    }
  }

  return (
    <div className="flex items-center gap-3">
      {feedback && (
        <span
          aria-live="polite"
          className={
            feedback.kind === "error"
              ? "text-xs text-destructive"
              : "text-xs text-muted-foreground"
          }
        >
          {feedback.message}
        </span>
      )}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={exporting}
            aria-label="Export usage history"
          >
            <Download aria-hidden="true" className="size-3.5" />
            <span>{exporting ? "Exporting..." : "Export"}</span>
            <ChevronDown aria-hidden="true" className="size-3.5" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem
            onSelect={() => void handleExport("csv", "interfaces")}
          >
            Export CSV
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => void handleExport("json", "interfaces")}
          >
            Export JSON
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void handleExport("csv", "apps")}>
            Per-app usage (CSV)
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void handleExport("json", "apps")}>
            Per-app usage (JSON)
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}
