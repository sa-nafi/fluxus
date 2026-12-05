import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AppsView } from "@/components/apps/AppsView";
import { useAppIconStore } from "@/store/appIconStore";
import { useAppsStore } from "@/store/appsStore";
import { useNetworkStore } from "@/store/networkStore";
import {
  APPS_LIMITATIONS_BANNER_ID,
  DEFAULT_SETTINGS,
  useSettingsStore,
} from "@/store/settingsStore";
import type { AppSample } from "@/types/generated/AppSample";
import type { AppsTick } from "@/types/generated/AppsTick";

vi.mock("uplot", () => {
  const MockUPlot = vi.fn().mockImplementation(function (this: unknown) {
    return {
      setData: vi.fn(),
      setSize: vi.fn(),
      redraw: vi.fn(),
      destroy: vi.fn(),
    };
  });
  return { default: MockUPlot };
});

const mockGetAppIcon = vi.fn().mockResolvedValue(null);
const mockGetAppTotalUsage = vi.fn();
const mockUpdateSettings = vi.fn();
const mockListInterfaces = vi.fn().mockResolvedValue(["eth0", "wlan0"]);
const mockSetAppsScope = vi.fn().mockResolvedValue(undefined);

vi.mock("@/lib/tauri", () => ({
  getAppIcon: (appId: string) => mockGetAppIcon(appId),
  getAppTotalUsage: (appId: string) => mockGetAppTotalUsage(appId),
  listInterfaces: () => mockListInterfaces(),
  setAppsScope: (iface: string | null) => mockSetAppsScope(iface),
  updateSettings: (settings: unknown) => mockUpdateSettings(settings),
}));

class MockResizeObserver {
  observe() {}
  disconnect() {}
  unobserve() {}
}

function makeApp(overrides: Partial<AppSample> & { appId: string }): AppSample {
  return {
    name: overrides.appId.split("/").pop() ?? overrides.appId,
    exePath: overrides.appId,
    attributed: true,
    rxBytesPerSec: 0,
    txBytesPerSec: 0,
    sessionRx: 0,
    sessionTx: 0,
    connectionCount: 1,
    pids: [4242],
    ...overrides,
  };
}

function makeTick(
  timestampMs: number,
  apps: AppSample[],
  other = { rxBytesPerSec: 2_048, txBytesPerSec: 512 },
  iface: string | null = null,
): AppsTick {
  return {
    timestampMs,
    interface: iface,
    apps,
    other,
    stats: {
      socketsSeen: apps.length,
      socketsAttributed: apps.filter((a) => a.attributed).length,
      collectionMs: 12,
    },
  };
}

describe("AppsView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useAppsStore.getState().reset();
    useNetworkStore.getState().reset();
    useSettingsStore.getState().reset();
    useAppIconStore.getState().reset();
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
  });

  it("renders connecting skeleton, unavailable state, and empty state", () => {
    const { rerender } = render(<AppsView />);
    expect(
      screen.getByLabelText("Loading per-app metrics"),
    ).toBeInTheDocument();

    useAppsStore
      .getState()
      .pushTick(
        makeTick(1_000, [], { rxBytesPerSec: 0, txBytesPerSec: 0 }),
        1_000,
      );
    rerender(<AppsView />);
    expect(screen.getByText("No per-app traffic yet")).toBeInTheDocument();

    useAppsStore.getState().markUnavailable();
    rerender(<AppsView />);
    expect(
      screen.getByText("Per-app monitoring is unavailable"),
    ).toBeInTheDocument();
  });

  it("keeps Other / unattributed row last in tfoot regardless of sort or filter", () => {
    useAppsStore.getState().pushTick(
      makeTick(
        1_000,
        [
          makeApp({
            appId: "/usr/bin/curl",
            name: "Curl",
            rxBytesPerSec: 4_096,
            txBytesPerSec: 1_024,
            sessionRx: 10_000,
          }),
          makeApp({
            appId: "/usr/lib/firefox/firefox",
            name: "Firefox",
            rxBytesPerSec: 1_024,
            txBytesPerSec: 256,
            sessionRx: 5_000,
          }),
        ],
        { rxBytesPerSec: 3_072, txBytesPerSec: 512 },
      ),
      1_000,
    );

    render(<AppsView />);

    const footerRow = screen.getByTestId("other-footer-row");
    expect(
      within(footerRow).getByText("Other / unattributed"),
    ).toBeInTheDocument();
    expect(within(footerRow).getByText("3.00 KiB/s")).toBeInTheDocument();

    // Filter out every app in tbody; Other row must stay visible in tfoot
    fireEvent.change(
      screen.getByLabelText("Search apps by name or executable path"),
      { target: { value: "does-not-match-anything" } },
    );

    expect(
      screen.getByText("No apps match the current filter."),
    ).toBeInTheDocument();
    expect(screen.getByTestId("other-footer-row")).toBeInTheDocument();
  });

  it("freezes row order while hovered/paused and expands details with all-time total", async () => {
    mockGetAppTotalUsage.mockResolvedValue({
      rxBytes: 1_048_576,
      txBytes: 524_288,
    });
    mockUpdateSettings.mockResolvedValue({
      settings: {
        ...DEFAULT_SETTINGS,
        dismissedBanners: [APPS_LIMITATIONS_BANNER_ID],
      },
      adjusted: [],
    });

    useAppsStore.getState().pushTick(
      makeTick(1_000, [
        makeApp({
          appId: "/usr/bin/curl",
          name: "Curl",
          rxBytesPerSec: 5_000,
          pids: [111, 222],
        }),
        makeApp({
          appId: "/usr/lib/firefox/firefox",
          name: "Firefox",
          rxBytesPerSec: 1_000,
          pids: [333],
        }),
      ]),
      1_000,
    );

    render(<AppsView />);

    const getOrder = () => {
      const tbody = screen
        .getByRole("table", { name: "Per-application network activity" })
        .querySelector("tbody")!;
      return Array.from(tbody.querySelectorAll("tr")).map(
        (tr) => tr.textContent,
      );
    };

    expect(getOrder()[0]).toContain("Curl");
    expect(getOrder()[1]).toContain("Firefox");

    // Hovering freezes order even when Firefox becomes faster
    const tableScrollWrapper = screen.getByRole("table", {
      name: "Per-application network activity",
    }).parentElement!;
    fireEvent.mouseEnter(tableScrollWrapper);
    expect(screen.getByText("paused while hovering")).toBeInTheDocument();

    useAppsStore.getState().pushTick(
      makeTick(2_000, [
        makeApp({
          appId: "/usr/bin/curl",
          name: "Curl",
          rxBytesPerSec: 100,
          pids: [111, 222],
        }),
        makeApp({
          appId: "/usr/lib/firefox/firefox",
          name: "Firefox",
          rxBytesPerSec: 50_000,
          pids: [333],
        }),
      ]),
      2_000,
    );

    expect(getOrder()[0]).toContain("Curl");
    expect(getOrder()[1]).toContain("Firefox");

    // Expand Curl row via accessible button
    fireEvent.click(
      screen.getByRole("button", { name: "Expand details for Curl" }),
    );

    await waitFor(() => {
      expect(mockGetAppTotalUsage).toHaveBeenCalledWith("/usr/bin/curl");
      expect(screen.getByText("111, 222")).toBeInTheDocument();
      expect(
        screen.getByText("1.00 MiB down · 512.00 KiB up"),
      ).toBeInTheDocument();
    });

    // Dismiss banner persists dismissedBanners
    fireEvent.click(screen.getByRole("button", { name: "Dismiss notice" }));
    await waitFor(() => {
      expect(mockUpdateSettings).toHaveBeenCalledWith({
        dismissedBanners: [APPS_LIMITATIONS_BANNER_ID],
      });
    });
  });

  it("initializes interface scope from Live tab, switches scope independently, and shows accuracy note", async () => {
    useNetworkStore.getState().selectInterface("eth0");
    useAppsStore
      .getState()
      .pushTick(
        makeTick(
          1_000,
          [
            makeApp({
              appId: "/usr/bin/curl",
              name: "Curl",
              rxBytesPerSec: 500,
            }),
          ],
          { rxBytesPerSec: 0, txBytesPerSec: 0 },
          "eth0",
        ),
        1_000,
      );

    render(<AppsView isActive />);

    await waitFor(() => {
      expect(mockListInterfaces).toHaveBeenCalled();
      expect(mockSetAppsScope).toHaveBeenCalledWith("eth0");
    });

    expect(
      screen.getByText(/Matched by each socket's local IP address/i),
    ).toBeInTheDocument();

    const scopeSelect = screen.getByRole("combobox", {
      name: "Per-app interface",
    });
    expect(scopeSelect).toHaveTextContent("eth0");

    fireEvent.click(scopeSelect);
    fireEvent.click(await screen.findByRole("option", { name: "wlan0" }));

    await waitFor(() => {
      expect(mockSetAppsScope).toHaveBeenCalledWith("wlan0");
    });
    expect(useAppsStore.getState().selectedInterface).toBe("wlan0");
    expect(useNetworkStore.getState().selectedInterface).toBe("eth0");
  });
});
