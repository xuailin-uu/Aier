import { create } from "zustand";

export type ThemePreference = "system" | "light" | "dark";
export type NavigationLayout = "vertical" | "horizontal";

type PersistedUiSettings = {
  version: 1;
  navigationLayout: NavigationLayout;
  sidebarCollapsed: boolean;
  theme: ThemePreference;
};

type UiState = PersistedUiSettings & {
  setNavigationLayout: (layout: NavigationLayout) => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  setTheme: (theme: ThemePreference) => void;
};

const storageKey = "developer-toolbox.ui";

const defaultSettings: PersistedUiSettings = {
  version: 1,
  navigationLayout: "vertical",
  sidebarCollapsed: false,
  theme: "system",
};

function isThemePreference(value: unknown): value is ThemePreference {
  return value === "system" || value === "light" || value === "dark";
}

function isNavigationLayout(value: unknown): value is NavigationLayout {
  return value === "vertical" || value === "horizontal";
}

export function parseUiSettings(value: unknown): PersistedUiSettings {
  if (typeof value !== "object" || value === null) {
    return defaultSettings;
  }

  const settings = value as Record<string, unknown>;
  return {
    version: 1,
    navigationLayout: isNavigationLayout(settings.navigationLayout)
      ? settings.navigationLayout
      : defaultSettings.navigationLayout,
    sidebarCollapsed:
      typeof settings.sidebarCollapsed === "boolean"
        ? settings.sidebarCollapsed
        : defaultSettings.sidebarCollapsed,
    theme: isThemePreference(settings.theme) ? settings.theme : defaultSettings.theme,
  };
}

function readSettings(): PersistedUiSettings {
  try {
    const storedValue: unknown = JSON.parse(localStorage.getItem(storageKey) ?? "null");
    return parseUiSettings(storedValue);
  } catch {
    return defaultSettings;
  }
}

function persistSettings(settings: PersistedUiSettings): void {
  try {
    localStorage.setItem(storageKey, JSON.stringify(settings));
  } catch {
    // 存储不可用时仍允许当前会话继续使用界面。
  }
}

const initialSettings = readSettings();

export const useUiStore = create<UiState>((set) => ({
  ...initialSettings,
  setNavigationLayout: (navigationLayout) => {
    set((state) => {
      const nextSettings: PersistedUiSettings = {
        version: 1,
        navigationLayout,
        sidebarCollapsed: state.sidebarCollapsed,
        theme: state.theme,
      };
      persistSettings(nextSettings);
      return nextSettings;
    });
  },
  setSidebarCollapsed: (sidebarCollapsed) => {
    set((state) => {
      const nextSettings: PersistedUiSettings = {
        version: 1,
        navigationLayout: state.navigationLayout,
        sidebarCollapsed,
        theme: state.theme,
      };
      persistSettings(nextSettings);
      return nextSettings;
    });
  },
  setTheme: (theme) => {
    set((state) => {
      const nextSettings: PersistedUiSettings = {
        version: 1,
        navigationLayout: state.navigationLayout,
        sidebarCollapsed: state.sidebarCollapsed,
        theme,
      };
      persistSettings(nextSettings);
      return nextSettings;
    });
  },
}));
