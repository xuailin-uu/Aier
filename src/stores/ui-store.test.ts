import { describe, expect, it, vi } from "vitest";

import { appearanceImportBackup, applyImportedAppearance, parseUiSettings, useUiStore } from "./ui-store";

describe("界面设置解析", () => {
  it("首次使用和缺失设置时默认折叠，同时保留手动展开的设置", () => {
    expect(parseUiSettings(null).sidebarCollapsed).toBe(true);
    expect(parseUiSettings({ theme: "light" }).sidebarCollapsed).toBe(true);
    expect(parseUiSettings({ sidebarCollapsed: false }).sidebarCollapsed).toBe(false);
  });

  it("迁移旧设置并补充垂直功能区默认值", () => {
    expect(parseUiSettings({ sidebarCollapsed: true, theme: "dark" })).toEqual({
      version: 1,
      navigationLayout: "vertical",
      workspaceTabsEnabled: true,
      sidebarCollapsed: true,
      theme: "dark",
    });
  });

  it("保留合法的水平功能区设置并拒绝非法字段", () => {
    expect(parseUiSettings({
      version: 99,
      navigationLayout: "horizontal",
      workspaceTabsEnabled: "false",
      sidebarCollapsed: "yes",
      theme: "blue",
    })).toEqual({
      version: 1,
      navigationLayout: "horizontal",
      workspaceTabsEnabled: true,
      sidebarCollapsed: true,
      theme: "system",
    });
  });

  it("关闭标签页后切换其他外观设置仍能恢复偏好，并可重新开启", () => {
    const initial = useUiStore.getState();
    const setItem = vi.fn<(key: string, value: string) => void>();
    vi.stubGlobal("localStorage", { setItem });
    try {
      initial.setWorkspaceTabsEnabled(false);
      initial.setNavigationLayout("horizontal");
      initial.setSidebarCollapsed(false);
      initial.setTheme("dark");
      const saved = setItem.mock.lastCall?.[1];
      expect(parseUiSettings(JSON.parse(saved ?? "null"))).toEqual({
        version: 1,
        navigationLayout: "horizontal",
        workspaceTabsEnabled: false,
        sidebarCollapsed: false,
        theme: "dark",
      });
      initial.setWorkspaceTabsEnabled(true);
      expect(useUiStore.getState().workspaceTabsEnabled).toBe(true);
      expect(setItem.mock.lastCall?.[1]).toBe(JSON.stringify(parseUiSettings(useUiStore.getState())));
    } finally {
      vi.unstubAllGlobals();
      useUiStore.setState(initial);
    }
  });

  it("导入前保存保护点，写盘失败时保留当前会话设置", () => {
    const initial = useUiStore.getState();
    const values = new Map<string, string>();
    const incoming = { theme: "dark", navigationLayout: "horizontal", workspaceTabsEnabled: false, sidebarCollapsed: false } as const;
    const setItem = vi.fn((key: string, value: string) => { values.set(key, value); });
    vi.stubGlobal("localStorage", { getItem: (key: string) => values.get(key) ?? null, setItem });
    try {
      applyImportedAppearance(incoming);
      expect(appearanceImportBackup()).toEqual(parseUiSettings(initial));
      expect(parseUiSettings(useUiStore.getState())).toEqual(parseUiSettings(incoming));
      setItem.mockImplementationOnce(() => { throw new Error("storage full"); });
      expect(() => applyImportedAppearance(initial)).toThrow("storage full");
      expect(parseUiSettings(useUiStore.getState())).toEqual(parseUiSettings(incoming));
    } finally {
      vi.unstubAllGlobals();
      useUiStore.setState(initial);
    }
  });
});
