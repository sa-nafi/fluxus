import { useCallback, useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { AboutSection } from "@/components/settings/AboutSection";
import { AlertsSection } from "@/components/settings/AlertsSection";
import { DataManagementSection } from "@/components/settings/DataManagementSection";
import { GeneralSettingsSection } from "@/components/settings/GeneralSettingsSection";
import { PrivacySection } from "@/components/settings/PrivacySection";
import { Button } from "@/components/ui/button";
import { getDbInfo, getDiagnostics } from "@/lib/tauri";
import type { DbInfo } from "@/types/generated/DbInfo";
import type { DiagnosticsInfo } from "@/types/generated/DiagnosticsInfo";

interface SettingsViewProps {
  /** Whether the Settings tab is currently active. */
  isActive: boolean;
}

/** Full-page Settings tab with General, Data management, Privacy, and About sections. */
export function SettingsView({ isActive }: SettingsViewProps) {
  const [dbInfo, setDbInfo] = useState<DbInfo | null>(null);
  const [dbError, setDbError] = useState<string | null>(null);
  const [diagnostics, setDiagnostics] = useState<DiagnosticsInfo | null>(null);
  const [diagnosticsError, setDiagnosticsError] = useState<string | null>(null);

  const refreshDbInfo = useCallback(async () => {
    try {
      const info = await getDbInfo();
      setDbInfo(info);
      setDbError(null);
    } catch (err: unknown) {
      setDbInfo(null);
      setDbError(
        err instanceof Error ? err.message : "Database info unavailable",
      );
    }
  }, []);

  const refreshDiagnostics = useCallback(async () => {
    try {
      const diag = await getDiagnostics();
      setDiagnostics(diag);
      setDiagnosticsError(null);
    } catch (err: unknown) {
      setDiagnostics(null);
      setDiagnosticsError(
        err instanceof Error ? err.message : "Diagnostics unavailable",
      );
    }
  }, []);

  useEffect(() => {
    if (!isActive) {
      return;
    }

    let cancelled = false;

    void getDbInfo()
      .then((info) => {
        if (!cancelled) {
          setDbInfo(info);
          setDbError(null);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setDbInfo(null);
          setDbError(
            err instanceof Error ? err.message : "Database info unavailable",
          );
        }
      });

    void getDiagnostics()
      .then((diag) => {
        if (!cancelled) {
          setDiagnostics(diag);
          setDiagnosticsError(null);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setDiagnostics(null);
          setDiagnosticsError(
            err instanceof Error ? err.message : "Diagnostics unavailable",
          );
        }
      });

    return () => {
      cancelled = true;
    };
  }, [isActive]);

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">Settings</h2>
          <p className="text-sm text-muted-foreground">
            Manage sampling preferences, database retention, backups, and
            diagnostics.
          </p>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          onClick={() => {
            void refreshDbInfo();
            void refreshDiagnostics();
          }}
        >
          <RefreshCw aria-hidden="true" className="size-3.5" />
          Refresh status
        </Button>
      </div>

      <GeneralSettingsSection trayAvailable={diagnostics?.trayAvailable} />
      <AlertsSection />
      <DataManagementSection
        dbInfo={dbInfo}
        dbError={dbError}
        onRefreshDbInfo={refreshDbInfo}
      />
      <PrivacySection dbInfo={dbInfo} />
      <AboutSection
        diagnostics={diagnostics}
        diagnosticsError={diagnosticsError}
      />
    </div>
  );
}
