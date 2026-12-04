import type { ThemePreference } from "@/types/generated/ThemePreference";

export const THEME_STORAGE_KEY = "fluxus.theme";

let currentPreference: ThemePreference = "system";

/** Reads the cached theme preference from localStorage (defaults to `"system"`). */
export function readCachedTheme(): ThemePreference {
  try {
    const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark" || saved === "system") {
      return saved;
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return "system";
}

/** Applies `"system" | "light" | "dark"` to `<html class="dark">` and caches it. */
export function applyThemePreference(theme: ThemePreference): void {
  currentPreference = theme;
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // Ignore storage access errors.
  }

  const isDark =
    theme === "dark" ||
    (theme === "system" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.classList.toggle("dark", isDark);
}

/** Initializes the active theme and subscribes to OS color-scheme changes for `"system"`. */
export function initSystemThemeSync(): () => void {
  applyThemePreference(readCachedTheme());
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const listener = (event: MediaQueryListEvent) => {
    if (currentPreference === "system") {
      document.documentElement.classList.toggle("dark", event.matches);
    }
  };
  media.addEventListener("change", listener);
  return () => media.removeEventListener("change", listener);
}
