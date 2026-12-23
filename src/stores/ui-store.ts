import { create } from "zustand";
import type { PortableAppearance } from "../lib/ipc/bindings";

export type ThemePreference = "system" | "light" | "dark";
export type NavigationLayout = "vertical" | "horizontal";

type PersistedUiSettings = {
  version: 1;
  navigationLayout: NavigationLayout;
  workspaceTabsEnabled: boolean;
  sidebarCollapsed: boolean;
  theme: ThemePreference;
};

type UiState = PersistedUiSettings & {
  setNavigationLayout: (layout: NavigationLayout) => void;
  setWorkspaceTabsEnabled: (enabled: boolean) => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  setTheme: (theme: ThemePreference) => void;
};

const storageKey = "developer-toolbox.ui";
const appearanceBackupKey = "developer-toolbox.ui.before-appearance-import";

const defaultSettings: PersistedUiSettings = {
  version: 1,
  navigationLayout: "vertical",
  workspaceTabsEnabled: true,
  sidebarCollapsed: true,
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
    workspaceTabsEnabled:
      typeof settings.workspaceTabsEnabled === "boolean"
        ? settings.workspaceTabsEnabled
        : defaultSettings.workspaceTabsEnabled,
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

export const useUiStore = create<UiState>((set) => {
  const update = (patch: Partial<Omit<PersistedUiSettings, "version">>) => {
    set((state) => {
      const settings = parseUiSettings({ ...state, ...patch });
      persistSettings(settings);
      return settings;
    });
  };

  return {
    ...readSettings(),
    setNavigationLayout: (navigationLayout) => update({ navigationLayout }),
    setWorkspaceTabsEnabled: (workspaceTabsEnabled) => update({ workspaceTabsEnabled }),
    setSidebarCollapsed: (sidebarCollapsed) => update({ sidebarCollapsed }),
    setTheme: (theme) => update({ theme }),
  };
});

export function applyImportedAppearance(settings: PortableAppearance): void {
  const previous = parseUiSettings(useUiStore.getState());
  const next = parseUiSettings(settings);
  localStorage.setItem(appearanceBackupKey, JSON.stringify(previous));
  localStorage.setItem(storageKey, JSON.stringify(next));
  useUiStore.setState(next);
}

export function appearanceImportBackup(): PortableAppearance | null {
  try {
    const stored = localStorage.getItem(appearanceBackupKey);
    return stored === null ? null : parseUiSettings(JSON.parse(stored));
  } catch {
    return null;
  }
}
