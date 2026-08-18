import { create } from "zustand";

export type ThemePreference = "system" | "light" | "dark";

type PersistedUiSettings = {
  sidebarCollapsed: boolean;
  theme: ThemePreference;
};

type UiState = PersistedUiSettings & {
  setSidebarCollapsed: (collapsed: boolean) => void;
  setTheme: (theme: ThemePreference) => void;
};

const storageKey = "developer-toolbox.ui";

const defaultSettings: PersistedUiSettings = {
  sidebarCollapsed: false,
  theme: "system",
};

function isThemePreference(value: unknown): value is ThemePreference {
  return value === "system" || value === "light" || value === "dark";
}

function readSettings(): PersistedUiSettings {
  try {
    const storedValue: unknown = JSON.parse(localStorage.getItem(storageKey) ?? "null");

    if (typeof storedValue !== "object" || storedValue === null) {
      return defaultSettings;
    }

    const settings = storedValue as Record<string, unknown>;

    return {
      sidebarCollapsed:
        typeof settings.sidebarCollapsed === "boolean"
          ? settings.sidebarCollapsed
          : defaultSettings.sidebarCollapsed,
      theme: isThemePreference(settings.theme) ? settings.theme : defaultSettings.theme,
    };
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
  setSidebarCollapsed: (sidebarCollapsed) => {
    set((state) => {
      const nextSettings = { theme: state.theme, sidebarCollapsed };
      persistSettings(nextSettings);
      return nextSettings;
    });
  },
  setTheme: (theme) => {
    set((state) => {
      const nextSettings = { sidebarCollapsed: state.sidebarCollapsed, theme };
      persistSettings(nextSettings);
      return nextSettings;
    });
  },
}));
