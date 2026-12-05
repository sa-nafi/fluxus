import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AlertToaster } from "@/components/AlertToaster";
import { AlertsPopover } from "@/components/AlertsPopover";
import { useAlertsStore } from "@/store/alertsStore";

const mockClearAlerts = vi.fn().mockResolvedValue(1);

vi.mock("@/lib/tauri", () => ({
  getCapStatus: vi.fn().mockResolvedValue([]),
  getAlerts: vi.fn().mockResolvedValue([]),
  clearAlerts: () => mockClearAlerts(),
  onCapsUpdate: vi.fn().mockResolvedValue(() => {}),
  onAlert: vi.fn().mockResolvedValue(() => {}),
}));

describe("AlertsPopover and AlertToaster", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useAlertsStore.getState().reset();
  });

  it("displays fired alerts as toasts and clears history from popover", async () => {
    useAlertsStore.getState().pushAlert({
      id: "cap-1",
      kind: "cap",
      title: "Data cap at 80%: Home",
      message: "Home reached 80%.",
      firedAtMs: 1_768_500_000_000,
    });

    render(
      <>
        <AlertsPopover />
        <AlertToaster />
      </>,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Data cap at 80%: Home",
    );

    fireEvent.click(screen.getByRole("button", { name: "Dismiss alert" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Alert history" }));
    expect(
      await screen.findByText("Data cap at 80%: Home"),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    await waitFor(() => {
      expect(mockClearAlerts).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByText("No alerts have fired yet.")).toBeInTheDocument();
  });
});
