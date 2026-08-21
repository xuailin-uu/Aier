import { afterEach, describe, expect, it } from "vitest";

import { workbenchItem, workspaceEmptyPath } from "../lib/workspace-navigation";
import {
  addWorkspaceTab,
  normalizeWorkspaceSplitRatio,
  reorderWorkspaceTabs,
  removeWorkspaceTab,
  useWorkspaceTabsStore,
  workspacePathAfterClose,
} from "./workspace-tabs-store";

afterEach(() => {
  useWorkspaceTabsStore.setState({
    lastWorkPath: workbenchItem.path,
    split: null,
    tabPaths: [workbenchItem.path],
  });
});

describe("工作页面标签", () => {
  it("同一路由只打开一个标签", () => {
    expect(addWorkspaceTab(["/workbench"], "/ai/chat")).toEqual([
      "/workbench",
      "/ai/chat",
    ]);
    expect(addWorkspaceTab(["/workbench", "/ai/chat"], "/ai/chat")).toEqual([
      "/workbench",
      "/ai/chat",
    ]);
  });

  it("关闭活动标签后优先选择右侧相邻标签", () => {
    const tabs = ["/workbench", "/ai/chat", "/terminal/local"];
    expect(workspacePathAfterClose(tabs, "/ai/chat")).toBe("/terminal/local");
    expect(workspacePathAfterClose(tabs, "/terminal/local")).toBe("/ai/chat");
  });

  it("按拖拽目标重排标签并忽略无效目标", () => {
    const tabs = ["/workbench", "/ai/chat", "/terminal/local"];
    expect(reorderWorkspaceTabs(tabs, "/workbench", "/terminal/local")).toEqual([
      "/ai/chat",
      "/terminal/local",
      "/workbench",
    ]);
    expect(reorderWorkspaceTabs(tabs, "/missing", "/ai/chat")).toEqual(tabs);
  });

  it("关闭最后一个标签后进入空工作区", () => {
    expect(removeWorkspaceTab(["/workbench"], "/workbench")).toEqual([]);
    expect(workspacePathAfterClose(["/workbench"], "/workbench")).toBe(
      workspaceEmptyPath,
    );
  });

  it("记录进入设置前的工作页面并在关闭全部后返回空工作区", () => {
    useWorkspaceTabsStore.getState().openTab("/terminal/local");
    expect(useWorkspaceTabsStore.getState().lastWorkPath).toBe("/terminal/local");

    useWorkspaceTabsStore.getState().closeAllTabs();
    expect(useWorkspaceTabsStore.getState()).toMatchObject({
      lastWorkPath: workspaceEmptyPath,
      split: null,
      tabPaths: [],
    });
  });

  it("分屏状态有界为一个辅助窗格并在对应标签关闭时释放", () => {
    useWorkspaceTabsStore.getState().splitTab("/ai/chat", "right");
    expect(useWorkspaceTabsStore.getState().split).toBeNull();

    useWorkspaceTabsStore.getState().openTab("/ai/chat");
    useWorkspaceTabsStore.getState().splitTab("/ai/chat", "right");
    expect(useWorkspaceTabsStore.getState().split).toEqual({
      direction: "right",
      path: "/ai/chat",
      ratio: 50,
    });

    useWorkspaceTabsStore.getState().setSplitRatio(82);
    expect(useWorkspaceTabsStore.getState().split?.ratio).toBe(75);

    useWorkspaceTabsStore.getState().splitTab("/workbench", "down");
    expect(useWorkspaceTabsStore.getState().split).toEqual({
      direction: "down",
      path: "/workbench",
      ratio: 50,
    });

    useWorkspaceTabsStore.getState().closeTab("/workbench");
    expect(useWorkspaceTabsStore.getState().split).toBeNull();
  });

  it("分屏比例限制在可操作范围内", () => {
    expect(normalizeWorkspaceSplitRatio(Number.NaN)).toBe(50);
    expect(normalizeWorkspaceSplitRatio(10)).toBe(25);
    expect(normalizeWorkspaceSplitRatio(61)).toBe(61);
    expect(normalizeWorkspaceSplitRatio(90)).toBe(75);
  });
});
