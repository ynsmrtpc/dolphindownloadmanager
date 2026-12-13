import type { UiTheme } from "../types/ddm";

export const THEME_STORAGE_KEY = "ddm_ui_theme";
export const LANG_STORAGE_KEY = "ddm_ui_lang";

export function readStoredTheme(): UiTheme {
  if (typeof window === "undefined") return "dark";
  try {
    return window.localStorage.getItem(THEME_STORAGE_KEY) === "light"
      ? "light"
      : "dark";
  } catch {
    return "dark";
  }
}

export function applyThemeToDocument(theme: UiTheme): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  if (theme === "dark") {
    root.classList.add("dark");
  } else {
    root.classList.remove("dark");
  }
}

export function persistTheme(theme: UiTheme): void {
  applyThemeToDocument(theme);
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // ignore storage failure
    }
  }
}

/**
 * Applies the persisted `ddm_ui_theme` immediately and listens for cross-window
 * `storage` events so Main Window, StandaloneProgressWindow, and
 * StandaloneFileInfoWindow stay 100% synchronized.
 */
export function initWindowTheme(onThemeChange?: (theme: UiTheme) => void): () => void {
  const current = readStoredTheme();
  applyThemeToDocument(current);
  onThemeChange?.(current);

  if (typeof window === "undefined") {
    return () => {};
  }

  const handleStorage = (e: StorageEvent) => {
    if (e.key === THEME_STORAGE_KEY) {
      const next: UiTheme = e.newValue === "light" ? "light" : "dark";
      applyThemeToDocument(next);
      onThemeChange?.(next);
    }
  };

  window.addEventListener("storage", handleStorage);
  return () => window.removeEventListener("storage", handleStorage);
}
