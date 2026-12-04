import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AppIcon } from "@/components/AppIcon";
import { useAppIconStore } from "@/store/appIconStore";

const mockGetAppIcon = vi.fn<(appId: string) => Promise<string | null>>();

vi.mock("@/lib/tauri", () => ({
  getAppIcon: (appId: string) => mockGetAppIcon(appId),
}));

describe("AppIcon", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useAppIconStore.getState().reset();
  });

  it("shows fallback while loading and replaces it once the icon resolves", async () => {
    let resolveIcon!: (value: string | null) => void;
    mockGetAppIcon.mockReturnValue(
      new Promise<string | null>((resolve) => {
        resolveIcon = resolve;
      }),
    );

    render(<AppIcon appId="/usr/lib/firefox/firefox" name="Firefox" />);

    expect(screen.getByTestId("app-icon-fallback")).toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();

    const dataUri = "data:image/png;base64,iVBORw0KGgo=";
    await act(async () => {
      resolveIcon(dataUri);
    });

    await waitFor(() => {
      const img = screen.getByRole("img", { name: "Firefox" });
      expect(img).toHaveAttribute("src", dataUri);
    });
    expect(screen.queryByTestId("app-icon-fallback")).not.toBeInTheDocument();
  });

  it("deduplicates concurrent requests and caches hits across repeated renders", async () => {
    let resolveIcon!: (value: string | null) => void;
    mockGetAppIcon.mockReturnValue(
      new Promise<string | null>((resolve) => {
        resolveIcon = resolve;
      }),
    );

    const { rerender } = render(
      <>
        <AppIcon appId="/usr/share/code/code" name="Visual Studio Code" />
        <AppIcon appId="/usr/share/code/code" name="Visual Studio Code" />
      </>,
    );

    expect(mockGetAppIcon).toHaveBeenCalledTimes(1);

    const dataUri = "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=";
    await act(async () => {
      resolveIcon(dataUri);
    });

    await waitFor(() => {
      expect(
        screen.getAllByRole("img", { name: "Visual Studio Code" }),
      ).toHaveLength(2);
    });

    rerender(
      <>
        <AppIcon appId="/usr/share/code/code" name="Visual Studio Code" />
        <AppIcon appId="/usr/share/code/code" name="Visual Studio Code" />
        <AppIcon appId="/usr/share/code/code" name="Visual Studio Code" />
      </>,
    );

    expect(mockGetAppIcon).toHaveBeenCalledTimes(1);
  });

  it("degrades gracefully with cached misses and no console errors", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

    mockGetAppIcon.mockRejectedValueOnce(new Error("icon IPC error"));

    const { rerender } = render(
      <AppIcon appId="/usr/bin/missing-app" name="Missing App" />,
    );

    await waitFor(() => {
      expect(mockGetAppIcon).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByTestId("app-icon-fallback")).toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();

    // Repeated mount/render must reuse the cached miss without re-invoking getAppIcon
    rerender(
      <>
        <AppIcon appId="/usr/bin/missing-app" name="Missing App" />
        <AppIcon appId="/usr/bin/missing-app" name="Missing App" />
      </>,
    );
    expect(mockGetAppIcon).toHaveBeenCalledTimes(1);
    expect(errorSpy).not.toHaveBeenCalled();
    expect(warnSpy).not.toHaveBeenCalled();

    errorSpy.mockRestore();
    warnSpy.mockRestore();
  });
});
