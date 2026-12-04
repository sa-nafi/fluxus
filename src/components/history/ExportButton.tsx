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
import type { ExportFormat } from "@/types/generated/ExportFormat";

/** Dropdown action to export persisted usage history as CSV or JSON. */
export function ExportButton() {
  const [exporting, setExporting] = useState(false);
  const [feedback, setFeedback] = useState<{
    kind: "success" | "error";
    message: string;
  } | null>(null);

  async function handleExport(format: ExportFormat) {
    setExporting(true);
    setFeedback(null);

    try {
      const path = await saveExportDialog(
        format,
        defaultExportFilename(format),
      );
      if (!path) {
        return;
      }
      await writeExportFile(path, format);
      setFeedback({
        kind: "success",
        message: `Exported ${format.toUpperCase()}`,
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
          <DropdownMenuItem onSelect={() => void handleExport("csv")}>
            Export CSV
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void handleExport("json")}>
            Export JSON
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}
