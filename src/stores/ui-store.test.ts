import { describe, expect, it, vi } from "vitest";

import { parseUiSettings, useUiStore } from "./ui-store";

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
});
