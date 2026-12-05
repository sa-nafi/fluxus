import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AlertsSection } from "@/components/settings/AlertsSection";
import { useAlertsStore } from "@/store/alertsStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";

const mockUpdateSettings = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getSettings: vi.fn(),
  onSettingsChanged: vi.fn(),
  resetSettings: vi.fn(),
  updateSettings: (patch: unknown) => mockUpdateSettings(patch),
  getCapStatus: vi.fn().mockResolvedValue([]),
  getAlerts: vi.fn().mockResolvedValue([]),
  clearAlerts: vi.fn().mockResolvedValue(0),
  onCapsUpdate: vi.fn().mockResolvedValue(() => {}),
  onAlert: vi.fn().mockResolvedValue(() => {}),
}));

describe("AlertsSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSettingsStore.getState().reset();
    useAlertsStore.getState().reset();
  });

  it("validates, creates, previews, and deletes a data cap", async () => {
    mockUpdateSettings.mockImplementation(async (patch) => ({
      settings: { ...DEFAULT_SETTINGS, ...patch },
      adjusted: [],
    }));

    render(<AlertsSection />);

    fireEvent.click(screen.getByRole("button", { name: "Add data cap" }));
    fireEvent.click(screen.getByRole("button", { name: "Create cap" }));

    expect(screen.getByText("Cap name is required.")).toBeInTheDocument();
    expect(mockUpdateSettings).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("Name"), {
      target: { value: "Monthly ISP" },
    });
    fireEvent.change(screen.getByLabelText("Limit"), {
      target: { value: "10" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create cap" }));

    await waitFor(() => {
      expect(mockUpdateSettings).toHaveBeenCalledWith({
        dataCaps: [
          expect.objectContaining({
            name: "Monthly ISP",
            limitBytes: 10_000_000_000,
            thresholdsPercent: [80, 100],
          }),
        ],
      });
    });

    const createdCap = useSettingsStore.getState().settings.dataCaps[0];
    useAlertsStore.getState().setCapStatuses([
      {
        capId: createdCap.id,
        usedBytes: 2_500_000_000,
        limitBytes: 10_000_000_000,
        percent: 25,
        periodStartMs: 0,
        periodEndMs: 1_000,
        state: "ok",
        projectedBytes: null,
      },
    ]);

    await waitFor(() => {
      expect(screen.getByText(/Currently .* \(25%\)/)).toBeInTheDocument();
    });

    const deleteBtn = screen.getByRole("button", {
      name: "Delete Monthly ISP",
    });
    await waitFor(() => {
      expect(deleteBtn).not.toBeDisabled();
    });
    fireEvent.click(deleteBtn);
    await waitFor(() => {
      expect(mockUpdateSettings).toHaveBeenLastCalledWith({ dataCaps: [] });
    });
  });
});
