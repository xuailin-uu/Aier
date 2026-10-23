import { describe, expect, it } from "vitest";

import { parseUiSettings } from "./ui-store";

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
      sidebarCollapsed: true,
      theme: "dark",
    });
  });

  it("保留合法的水平功能区设置并拒绝非法字段", () => {
    expect(parseUiSettings({
      version: 99,
      navigationLayout: "horizontal",
      sidebarCollapsed: "yes",
      theme: "blue",
    })).toEqual({
      version: 1,
      navigationLayout: "horizontal",
      sidebarCollapsed: true,
      theme: "system",
    });
  });
});
