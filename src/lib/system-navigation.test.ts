import { expect, it } from "vitest";
import { navigationGroups, systemSections, systemWorkspacePath, workspaceNavigationItems, workspaceTabPath } from "./workspace-navigation";
import { addWorkspaceTab, useWorkspaceTabsStore, workspaceTabRoute } from "../stores/workspace-tabs-store";

it("系统只有一个主入口，三个子页共享标签与关闭保护", () => {
  expect(navigationGroups.find(group => group.id === "system")).toMatchObject({ path: systemWorkspacePath, children: [] });
  expect(systemSections.map(section => section.label)).toEqual(["进程与连接", "环境变量", "网络"]);
  expect(workspaceNavigationItems.filter(item => item.path.startsWith("/system/"))).toHaveLength(1);
  const tabs = systemSections.reduce<string[]>((list, section) => addWorkspaceTab(list, workspaceTabPath(section.path)), []);
  expect(tabs).toEqual([systemWorkspacePath]);
  expect(workspaceTabPath("/database")).toBe("/database");
});

it("换位和关闭其他标签都保留系统子页，明确关闭系统后回到默认入口", () => {
  const tabs = useWorkspaceTabsStore.getState();
  tabs.openTab("/overview");
  tabs.openTab("/system/network");
  tabs.splitTab("/overview", "right");
  tabs.splitTab(systemWorkspacePath, "right");
  tabs.openTab("/overview");
  expect(workspaceTabRoute(systemWorkspacePath)).toBe("/system/network");
  tabs.closeOtherTabs(systemWorkspacePath);
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    tabPaths: [systemWorkspacePath], lastWorkPath: "/system/network", split: null,
  });
  tabs.closeTab(systemWorkspacePath);
  expect(workspaceTabRoute(systemWorkspacePath)).toBe(systemWorkspacePath);
});
