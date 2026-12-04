import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { HistoryView } from "@/components/history/HistoryView";
import { useHistoryStore } from "@/store/historyStore";

vi.mock("uplot", () => {
  const MockUPlot = vi.fn().mockImplementation(function (this: unknown) {
    return {
      setData: vi.fn(),
      setSize: vi.fn(),
      redraw: vi.fn(),
      destroy: vi.fn(),
    };
  });
  (MockUPlot as unknown as { paths: { bars: () => () => null } }).paths = {
    bars: () => () => null,
  };
  return { default: MockUPlot };
});

const mockGetTotalUsage = vi.fn();
const mockGetUsageByDay = vi.fn();
const mockGetUsageByMonth = vi.fn();
const mockGetUsageByInterface = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getTotalUsage: (...args: unknown[]) => mockGetTotalUsage(...args),
  getUsageByDay: (...args: unknown[]) => mockGetUsageByDay(...args),
  getUsageByMonth: (...args: unknown[]) => mockGetUsageByMonth(...args),
  getUsageByInterface: (...args: unknown[]) => mockGetUsageByInterface(...args),
  saveExportDialog: vi.fn(),
  writeExportFile: vi.fn(),
}));

class MockResizeObserver {
  observe() {}
  disconnect() {}
  unobserve() {}
}

describe("HistoryView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useHistoryStore.getState().reset();
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
  });

  it("renders friendly empty state when no usage has been recorded", async () => {
    mockGetTotalUsage.mockResolvedValue({ rxBytes: 0, txBytes: 0 });
    mockGetUsageByDay.mockResolvedValue([]);
    mockGetUsageByMonth.mockResolvedValue([]);
    mockGetUsageByInterface.mockResolvedValue([]);

    render(<HistoryView isActive />);

    await waitFor(() => {
      expect(
        screen.getByText(
          "No usage recorded yet. Keep Fluxus running to start collecting data.",
        ),
      ).toBeInTheDocument();
    });
  });

  it("renders error state and recovers when Retry is clicked", async () => {
    mockGetTotalUsage.mockRejectedValueOnce(new Error("SQLite read failed"));
    mockGetUsageByDay.mockResolvedValue([]);
    mockGetUsageByMonth.mockResolvedValue([]);
    mockGetUsageByInterface.mockResolvedValue([]);

    render(<HistoryView isActive />);

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent("SQLite read failed");
    });

    mockGetTotalUsage.mockResolvedValue({ rxBytes: 2048, txBytes: 1024 });
    mockGetUsageByDay.mockResolvedValue([]);
    mockGetUsageByMonth.mockResolvedValue([]);
    mockGetUsageByInterface.mockResolvedValue([
      { interface: "wlp2s0", rxBytes: 2048, txBytes: 1024 },
    ]);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));

    await waitFor(() => {
      expect(screen.getByText("All-time total")).toBeInTheDocument();
      expect(screen.getByText("wlp2s0")).toBeInTheDocument();
      expect(screen.getAllByText("3.00 KiB").length).toBeGreaterThan(0);
    });
  });
});
