import { describe, expect, it } from "vitest";

import { parseUiSettings } from "./ui-store";

describe("界面设置解析", () => {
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
      sidebarCollapsed: false,
      theme: "system",
    });
  });
});
