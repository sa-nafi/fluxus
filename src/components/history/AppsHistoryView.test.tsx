import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ExportButton } from "@/components/history/ExportButton";
import { HistoryView } from "@/components/history/HistoryView";
import { useAppIconStore } from "@/store/appIconStore";
import { useHistoryStore } from "@/store/historyStore";
import type { AppUsage } from "@/types/generated/AppUsage";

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
const mockGetTopApps = vi.fn();
const mockGetAppsRangeTotal = vi.fn();
const mockGetAppUsageByDay = vi.fn();
const mockGetAppTotalUsage = vi.fn();
const mockGetAppIcon = vi.fn().mockResolvedValue(null);
const mockListInterfaces = vi.fn().mockResolvedValue(["eth0", "wlan0"]);
const mockSaveExportDialog = vi.fn();
const mockWriteExportFile = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getTotalUsage: () => mockGetTotalUsage(),
  getUsageByDay: (...args: unknown[]) => mockGetUsageByDay(...args),
  getUsageByMonth: (...args: unknown[]) => mockGetUsageByMonth(...args),
  getUsageByInterface: (...args: unknown[]) => mockGetUsageByInterface(...args),
  getTopApps: (...args: unknown[]) => mockGetTopApps(...args),
  getAppsRangeTotal: (...args: unknown[]) => mockGetAppsRangeTotal(...args),
  getAppUsageByDay: (...args: unknown[]) => mockGetAppUsageByDay(...args),
  getAppTotalUsage: (...args: unknown[]) => mockGetAppTotalUsage(...args),
  getAppIcon: (appId: string) => mockGetAppIcon(appId),
  listInterfaces: () => mockListInterfaces(),
  saveExportDialog: (...args: unknown[]) => mockSaveExportDialog(...args),
  writeExportFile: (...args: unknown[]) => mockWriteExportFile(...args),
}));

class MockResizeObserver {
  observe() {}
  disconnect() {}
  unobserve() {}
}

function deferred<T>() {
  let resolve!: (val: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("Per-app history (Apps sub-tab)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useHistoryStore.getState().reset();
    useAppIconStore.getState().reset();
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    mockGetTotalUsage.mockResolvedValue({ rxBytes: 0, txBytes: 0 });
    mockGetUsageByDay.mockResolvedValue([]);
    mockGetUsageByMonth.mockResolvedValue([]);
    mockGetUsageByInterface.mockResolvedValue([]);
  });

  it("ignores stale responses when range B finishes before slow range A", async () => {
    const slowA = deferred<AppUsage[]>();
    const fastB = deferred<AppUsage[]>();

    mockGetTopApps
      .mockReturnValueOnce(slowA.promise)
      .mockReturnValueOnce(fastB.promise);
    mockGetAppsRangeTotal
      .mockResolvedValueOnce({ rxBytes: 100, txBytes: 50 })
      .mockResolvedValueOnce({ rxBytes: 5_000, txBytes: 1_000 });
    mockGetUsageByInterface
      .mockResolvedValueOnce([
        { interface: "eth0", rxBytes: 200, txBytes: 100 },
      ])
      .mockResolvedValueOnce([
        { interface: "eth0", rxBytes: 6_000, txBytes: 1_500 },
      ]);

    const firstCall = useHistoryStore.getState().setAppRange("7d");
    const secondCall = useHistoryStore.getState().setAppRange("30d");

    // Range B settles first
    await act(async () => {
      fastB.resolve([
        {
          appId: "/usr/bin/curl",
          name: "Curl 30d",
          exePath: "/usr/bin/curl",
          rxBytes: 5_000,
          txBytes: 1_000,
          firstSeen: 1_700_000_000,
          lastSeen: 1_700_010_000,
        },
      ]);
      await secondCall;
    });

    expect(useHistoryStore.getState().topApps[0].name).toBe("Curl 30d");

    // Slow range A settles later -> MUST be ignored
    await act(async () => {
      slowA.resolve([
        {
          appId: "/usr/bin/old",
          name: "Stale 7d",
          exePath: "/usr/bin/old",
          rxBytes: 100,
          txBytes: 50,
          firstSeen: 1_700_000_000,
          lastSeen: 1_700_000_100,
        },
      ]);
      await firstCall;
    });

    const state = useHistoryStore.getState();
    expect(state.appRange).toBe("30d");
    expect(state.topApps).toHaveLength(1);
    expect(state.topApps[0].name).toBe("Curl 30d");
    expect(state.appsSummary.attributedTotal).toBe(6_000);
  });

  it("renders empty state, error recovery with Retry, and opens AppDetail", async () => {
    useHistoryStore.getState().setActiveSubTab("apps");
    mockGetTopApps.mockResolvedValueOnce([]);
    mockGetAppsRangeTotal.mockResolvedValueOnce({ rxBytes: 0, txBytes: 0 });
    mockGetUsageByInterface.mockResolvedValueOnce([]);

    render(<HistoryView isActive />);

    await waitFor(() => {
      expect(
        screen.getByText("No per-app data yet. Keep Fluxus running."),
      ).toBeInTheDocument();
    });

    // Switch to 30d and simulate error, then recover via Retry
    mockGetTopApps.mockRejectedValueOnce(new Error("DB busy"));
    mockGetAppsRangeTotal.mockRejectedValueOnce(new Error("DB busy"));
    mockGetUsageByInterface.mockResolvedValueOnce([]);

    fireEvent.click(screen.getByRole("button", { name: "30 days" }));
    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent("DB busy");
    });

    mockGetTopApps.mockResolvedValueOnce([
      {
        appId: "/usr/lib/firefox/firefox",
        name: "Firefox",
        exePath: "/usr/lib/firefox/firefox",
        rxBytes: 8_192,
        txBytes: 2_048,
        firstSeen: 1_768_500_000,
        lastSeen: 1_768_510_000,
      },
    ]);
    mockGetAppsRangeTotal.mockResolvedValueOnce({
      rxBytes: 8_192,
      txBytes: 2_048,
    });
    mockGetUsageByInterface.mockResolvedValueOnce([
      { interface: "eth0", rxBytes: 10_240, txBytes: 3_072 },
    ]);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));

    await waitFor(() => {
      expect(screen.getByText("Firefox")).toBeInTheDocument();
    });

    const summary = screen.getByTestId("apps-history-summary");
    expect(within(summary).getByText("10.00 KiB")).toBeInTheDocument();
    expect(within(summary).getByText("13.00 KiB")).toBeInTheDocument();
    expect(within(summary).getByText("3.00 KiB")).toBeInTheDocument();

    // Select Firefox row -> opens AppDetail dialog with zero-filled days & all-time usage
    mockGetAppUsageByDay.mockResolvedValueOnce([
      { date: "2026-12-05", rxBytes: 4_096, txBytes: 1_024 },
    ]);
    mockGetAppTotalUsage.mockResolvedValueOnce({
      rxBytes: 20_480,
      txBytes: 4_096,
    });

    fireEvent.click(screen.getByRole("button", { name: /Firefox/i }));

    await waitFor(() => {
      expect(mockGetAppUsageByDay).toHaveBeenCalledTimes(1);
      expect(mockGetAppTotalUsage).toHaveBeenCalledWith(
        "/usr/lib/firefox/firefox",
        null,
      );
      expect(screen.getByText("All-time total")).toBeInTheDocument();
      expect(screen.getByText("24.00 KiB")).toBeInTheDocument();
    });
  });

  it("filters per-app history by interface and displays legacy row exclusion notice", async () => {
    mockGetTopApps.mockResolvedValue([
      {
        appId: "/usr/bin/curl",
        name: "Curl",
        exePath: "/usr/bin/curl",
        rxBytes: 4_096,
        txBytes: 1_024,
        firstSeen: 1_768_500_000,
        lastSeen: 1_768_510_000,
      },
    ]);
    mockGetAppsRangeTotal.mockResolvedValue({
      rxBytes: 4_096,
      txBytes: 1_024,
    });
    mockGetUsageByInterface.mockResolvedValue([
      { interface: "eth0", rxBytes: 8_192, txBytes: 2_048 },
      { interface: "wlan0", rxBytes: 2_048, txBytes: 512 },
    ]);

    useHistoryStore.getState().setActiveSubTab("apps");
    render(<HistoryView isActive />);

    await waitFor(() => {
      expect(screen.getByText("Curl")).toBeInTheDocument();
    });

    const ifaceSelect = screen.getByRole("combobox", {
      name: "Filter per-app history by interface",
    });
    fireEvent.click(ifaceSelect);
    fireEvent.click(await screen.findByRole("option", { name: "wlan0" }));

    await waitFor(() => {
      expect(mockGetTopApps).toHaveBeenLastCalledWith(
        expect.any(Number),
        expect.any(Number),
        15,
        "wlan0",
      );
      expect(mockGetAppsRangeTotal).toHaveBeenLastCalledWith(
        expect.any(Number),
        expect.any(Number),
        "wlan0",
      );
    });

    expect(screen.getByRole("status")).toHaveTextContent(
      /Legacy per-app usage recorded prior to interface tracking \(\*\) is excluded/i,
    );

    mockGetAppUsageByDay.mockResolvedValueOnce([]);
    mockGetAppTotalUsage.mockResolvedValueOnce({ rxBytes: 512, txBytes: 128 });
    fireEvent.click(screen.getByRole("button", { name: /Curl/i }));

    await waitFor(() => {
      expect(mockGetAppUsageByDay).toHaveBeenLastCalledWith(
        "/usr/bin/curl",
        expect.any(Number),
        expect.any(Number),
        expect.any(Number),
        "wlan0",
      );
      expect(mockGetAppTotalUsage).toHaveBeenLastCalledWith(
        "/usr/bin/curl",
        "wlan0",
      );
    });
  });

  it("exports per-app usage CSV using scope 'apps'", async () => {
    mockSaveExportDialog.mockResolvedValueOnce("/tmp/fluxus-apps.csv");
    mockWriteExportFile.mockResolvedValueOnce(undefined);

    render(<ExportButton />);

    fireEvent.click(
      screen.getByRole("button", { name: "Export usage history" }),
    );
    // Trigger Radix dropdown item cleanly via key/click fallback or pointerDown
    fireEvent.keyDown(
      screen.getByRole("button", { name: "Export usage history" }),
      { key: "Enter" },
    );

    const perAppCsvItem = await screen.findByText("Per-app usage (CSV)");
    fireEvent.click(perAppCsvItem);

    await waitFor(() => {
      expect(mockWriteExportFile).toHaveBeenCalledWith(
        "/tmp/fluxus-apps.csv",
        "csv",
        "apps",
        null,
      );
    });
  });
});
