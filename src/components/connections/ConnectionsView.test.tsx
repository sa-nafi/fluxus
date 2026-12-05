import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ConnectionsView } from "@/components/connections/ConnectionsView";
import { useAppsStore } from "@/store/appsStore";
import { useConnectionsStore } from "@/store/connectionsStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";
import type { ConnectionPage } from "@/types/generated/ConnectionPage";

const mockGetConnections = vi.fn();

vi.mock("@/lib/tauri", () => ({
  getConnections: (filter: unknown) => mockGetConnections(filter),
}));

const SAMPLE_PAGE: ConnectionPage = {
  items: [
    {
      cookie: "0001",
      appId: "/usr/bin/curl",
      appName: "Curl",
      family: "ipv4",
      state: "ESTABLISHED",
      localAddr: "10.0.0.2",
      localPort: 50000,
      remoteAddr: "198.51.100.1",
      remotePort: 443,
      serviceName: "https",
      hostname: "cdn.example",
      rxBytesPerSec: 2_048,
      txBytesPerSec: 512,
      rxBytes: 20_480,
      txBytes: 4_096,
      ageSecs: 15,
    },
    {
      cookie: "0002",
      appId: "/usr/bin/ssh",
      appName: "SSH",
      family: "ipv4",
      state: "ESTABLISHED",
      localAddr: "10.0.0.2",
      localPort: 50002,
      remoteAddr: "198.51.100.2",
      remotePort: 22,
      serviceName: "ssh",
      hostname: null,
      rxBytesPerSec: 128,
      txBytesPerSec: 64,
      rxBytes: 1_024,
      txBytes: 512,
      ageSecs: 45,
    },
  ],
  total: 2,
  limit: 200,
  offset: 0,
  listening: [],
};

describe("ConnectionsView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useRealTimers();
    useConnectionsStore.getState().reset();
    useAppsStore.getState().reset();
    useSettingsStore.setState({
      settings: { ...DEFAULT_SETTINGS, reverseDnsEnabled: true },
    });
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    mockGetConnections.mockResolvedValue(SAMPLE_PAGE);
  });

  it("polls only when active and focused, freezes order on hover, and renders explainer", async () => {
    const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    vi.useFakeTimers();

    const { rerender } = render(<ConnectionsView isActive={false} />);
    expect(mockGetConnections).not.toHaveBeenCalled();

    rerender(<ConnectionsView isActive />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(mockGetConnections).toHaveBeenCalledTimes(1);

    // Advance 2s -> polls again while active & focused
    await act(async () => {
      vi.advanceTimersByTime(2_000);
      await Promise.resolve();
    });
    expect(mockGetConnections).toHaveBeenCalledTimes(2);

    // Blur window -> polling stops
    hasFocusSpy.mockReturnValue(false);
    fireEvent(window, new Event("blur"));
    await act(async () => {
      vi.advanceTimersByTime(4_000);
      await Promise.resolve();
    });
    expect(mockGetConnections).toHaveBeenCalledTimes(2);

    vi.useRealTimers();

    expect(
      screen.getByText(/Connection details are live only and are never saved/i),
    ).toBeInTheDocument();
    expect(screen.getByText("https")).toBeInTheDocument();
    expect(screen.getByText("cdn.example")).toBeInTheDocument();

    // Hovering freezes order even if SSH becomes faster on next refresh
    const tableWrapper = screen.getByRole("table", {
      name: "Live TCP connections",
    }).parentElement!;
    fireEvent.mouseEnter(tableWrapper);
    expect(screen.getByText("paused while hovering")).toBeInTheDocument();

    mockGetConnections.mockResolvedValueOnce({
      ...SAMPLE_PAGE,
      items: [SAMPLE_PAGE.items[1], SAMPLE_PAGE.items[0]],
    });
    await act(async () => {
      await useConnectionsStore.getState().refresh();
    });

    const bodyRows = Array.from(
      screen
        .getByRole("table", { name: "Live TCP connections" })
        .querySelectorAll("tbody tr"),
    );
    expect(bodyRows[0].textContent).toContain("Curl");
    expect(bodyRows[1].textContent).toContain("SSH");

    // Collapsible TCP states explainer
    fireEvent.click(
      screen.getByRole("button", { name: /TCP connection states reference/i }),
    );
    expect(
      screen.getByText(
        /Closed socket waiting briefly so delayed packets expire/i,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Remote peer closed; waiting for local app to close/i),
    ).toBeInTheDocument();

    // State filter triggers getConnections with selected state
    fireEvent.click(screen.getByRole("button", { name: "TIME_WAIT" }));
    await waitFor(() => {
      expect(mockGetConnections).toHaveBeenLastCalledWith(
        expect.objectContaining({ state: ["TIME_WAIT"] }),
      );
    });
  });
});
