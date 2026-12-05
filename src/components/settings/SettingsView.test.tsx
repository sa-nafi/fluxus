import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SettingsView } from "@/components/settings/SettingsView";
import { useHistoryStore } from "@/store/historyStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";

const mockGetDbInfo = vi.fn();
const mockGetDiagnostics = vi.fn();
const mockUpdateSettings = vi.fn();
const mockResetSettings = vi.fn();
const mockPruneNow = vi.fn();
const mockVacuumDb = vi.fn();
const mockSaveBackupDialog = vi.fn();
const mockBackupDatabase = vi.fn();
const mockOpenRestoreDialog = vi.fn();
const mockRestoreDatabase = vi.fn();
const mockResetUsageData = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getDbInfo: () => mockGetDbInfo(),
  getDiagnostics: () => mockGetDiagnostics(),
  updateSettings: (patch: unknown) => mockUpdateSettings(patch),
  resetSettings: () => mockResetSettings(),
  pruneNow: () => mockPruneNow(),
  vacuumDb: () => mockVacuumDb(),
  saveBackupDialog: (name: string) => mockSaveBackupDialog(name),
  backupDatabase: (dest: string) => mockBackupDatabase(dest),
  openRestoreDialog: () => mockOpenRestoreDialog(),
  restoreDatabase: (src: string) => mockRestoreDatabase(src),
  resetUsageData: (token: string) => mockResetUsageData(token),
}));

const SAMPLE_DB_INFO = {
  path: "/home/user/.local/share/com.fluxus.app/fluxus.db",
  sizeBytes: 65_536,
  walSizeBytes: 4_096,
  rowCounts: {
    usageHourly: 42,
    apps: 7,
    appUsageIfaceHourly: 19,
    capEvents: 2,
    alerts: 3,
    meta: 1,
  },
  oldestBucketMs: 1_768_500_000_000,
  newestBucketMs: 1_768_590_000_000,
  schemaVersion: 4,
};

const SAMPLE_DIAGNOSTICS = {
  appVersion: "0.1.0",
  tauriVersion: "2.13.0",
  webviewVersion: "2.46.0",
  kernel: "6.8.0-generic",
  distro: "Ubuntu 24.04 LTS",
  sockDiagAvailable: true,
  perAppStatus: "active" as const,
  dbPath: "~/.local/share/com.fluxus.app/fluxus.db",
  settingsPath: "~/.config/com.fluxus.app/settings.json",
  samplerRunning: true,
  trayAvailable: true,
  uptimeSecs: 125,
};

describe("SettingsView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSettingsStore.getState().reset();
    vi.stubGlobal(
      "matchMedia",
      vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    );
    mockGetDbInfo.mockResolvedValue(SAMPLE_DB_INFO);
    mockGetDiagnostics.mockResolvedValue(SAMPLE_DIAGNOSTICS);
    vi.spyOn(useHistoryStore.getState(), "refresh").mockResolvedValue();
  });

  it("renders General, Data, Privacy live row counts, and About diagnostics with defaults", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

    render(<SettingsView isActive />);

    await waitFor(() => {
      expect(mockGetDbInfo).toHaveBeenCalledTimes(1);
      expect(mockGetDiagnostics).toHaveBeenCalledTimes(1);
    });

    expect(screen.getByText("General")).toBeInTheDocument();
    expect(screen.getByText("Data")).toBeInTheDocument();
    expect(
      screen.getByText(/Privacy & What Fluxus Stores/i),
    ).toBeInTheDocument();
    expect(screen.getByText(/About Fluxus/i)).toBeInTheDocument();

    // Live Privacy row counts and no-IPs statement
    expect(screen.getByText("42 rows")).toBeInTheDocument();
    expect(screen.getByText("7 rows")).toBeInTheDocument();
    expect(screen.getByText("19 rows")).toBeInTheDocument();
    expect(
      screen.getByText(/no remote IP addresses, hostnames/i),
    ).toBeInTheDocument();

    // Copy diagnostics copies JSON
    fireEvent.click(screen.getByRole("button", { name: /Copy diagnostics/i }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(
        JSON.stringify(SAMPLE_DIAGNOSTICS, null, 2),
      );
    });
  });

  it("requires confirmation dialog for Restore and exact RESET token for Reset", async () => {
    mockOpenRestoreDialog.mockResolvedValue("/tmp/backup.db");
    mockRestoreDatabase.mockResolvedValue({
      status: "restart required",
      restartRequired: true,
      safetyBackupPath: "/tmp/fluxus.db.pre-restore.bak",
    });
    mockResetUsageData.mockResolvedValue(undefined);
    mockUpdateSettings.mockResolvedValue({
      settings: { ...DEFAULT_SETTINGS, theme: "dark" },
      adjusted: [],
    });

    render(<SettingsView isActive />);
    await waitFor(() => expect(mockGetDbInfo).toHaveBeenCalled());

    // Restore flow with confirmation dialog
    fireEvent.click(screen.getByRole("button", { name: /^Restore$/i }));
    await waitFor(() => {
      expect(screen.getByText("Stage database restore?")).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole("button", { name: /Stage restore/i }));
    await waitFor(() => {
      expect(mockRestoreDatabase).toHaveBeenCalledWith("/tmp/backup.db");
      expect(
        screen.getByText(/Restart required to finish database restore/i),
      ).toBeInTheDocument();
    });

    // Reset flow requiring exact "RESET"
    fireEvent.click(
      screen.getByRole("button", { name: /Reset all usage data/i }),
    );
    const confirmBtn = screen.getByRole("button", { name: /Confirm reset/i });
    expect(confirmBtn).toBeDisabled();

    const tokenInput = screen.getByLabelText(/Confirmation token/i);
    fireEvent.change(tokenInput, { target: { value: "reset" } });
    expect(confirmBtn).toBeDisabled();

    fireEvent.change(tokenInput, { target: { value: "RESET" } });
    expect(confirmBtn).toBeEnabled();

    fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(mockResetUsageData).toHaveBeenCalledWith("RESET");
    });
  });

  it("disables tray toggles and shows notice when tray is unavailable", async () => {
    mockGetDiagnostics.mockResolvedValue({
      ...SAMPLE_DIAGNOSTICS,
      trayAvailable: false,
    });

    render(<SettingsView isActive />);

    await waitFor(() => {
      expect(
        screen.getByText(/Tray not available on this desktop/i),
      ).toBeInTheDocument();
    });

    const closeGroup = screen.getByRole("group", { name: "Close to tray" });
    for (const btn of closeGroup.querySelectorAll("button")) {
      expect(btn).toBeDisabled();
    }

    const startMinGroup = screen.getByRole("group", {
      name: "Start minimized",
    });
    for (const btn of startMinGroup.querySelectorAll("button")) {
      expect(btn).toBeDisabled();
    }

    const autostartGroup = screen.getByRole("group", {
      name: "Launch at login",
    });
    for (const btn of autostartGroup.querySelectorAll("button")) {
      expect(btn).not.toBeDisabled();
    }
  });
});
