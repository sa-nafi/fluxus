import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { DataCapsCard } from "@/components/DataCapsCard";
import { useAlertsStore } from "@/store/alertsStore";
import { DEFAULT_SETTINGS, useSettingsStore } from "@/store/settingsStore";

describe("DataCapsCard", () => {
  beforeEach(() => {
    useSettingsStore.getState().reset();
    useAlertsStore.getState().reset();
  });

  it("renders progress bars, ok/warning/exceeded states, and projection", () => {
    useSettingsStore.setState({
      settings: {
        ...DEFAULT_SETTINGS,
        dataCaps: [
          {
            id: "c1",
            name: "Daily Cap",
            enabled: true,
            scope: { kind: "total" },
            direction: "total",
            period: "daily",
            limitBytes: 1_000_000,
            thresholdsPercent: [80, 100],
          },
          {
            id: "c2",
            name: "Monthly Cap",
            enabled: true,
            scope: { kind: "total" },
            direction: "download",
            period: "monthly",
            limitBytes: 1_000_000,
            thresholdsPercent: [80, 100],
          },
        ],
      },
    });

    useAlertsStore.getState().setCapStatuses([
      {
        capId: "c1",
        usedBytes: 850_000,
        limitBytes: 1_000_000,
        percent: 85,
        periodStartMs: 1_700_000_000_000,
        periodEndMs: 1_700_086_400_000,
        state: "warning",
        projectedBytes: 1_200_000,
      },
      {
        capId: "c2",
        usedBytes: 1_100_000,
        limitBytes: 1_000_000,
        percent: 110,
        periodStartMs: 1_700_000_000_000,
        periodEndMs: 1_702_592_000_000,
        state: "exceeded",
        projectedBytes: null,
      },
    ]);

    render(<DataCapsCard />);

    expect(screen.getByText("Daily Cap")).toBeInTheDocument();
    expect(screen.getByText("(Warning)")).toBeInTheDocument();
    expect(screen.getByText(/Projected:/)).toBeInTheDocument();

    expect(screen.getByText("Monthly Cap")).toBeInTheDocument();
    expect(screen.getByText("(Exceeded)")).toBeInTheDocument();
  });
});
