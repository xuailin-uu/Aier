import { afterEach, describe, expect, it } from "vitest";

import { workspaceEmptyPath } from "../lib/workspace-navigation";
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
    lastWorkPath: workspaceEmptyPath,
    split: null,
    tabPaths: [],
  });
});

describe("工作页面标签", () => {
  it("同一路由只打开一个标签", () => {
    expect(addWorkspaceTab(["/files/drafts"], "/ai/chat")).toEqual([
      "/files/drafts",
      "/ai/chat",
    ]);
    expect(addWorkspaceTab(["/files/drafts", "/ai/chat"], "/ai/chat")).toEqual([
      "/files/drafts",
      "/ai/chat",
    ]);
  });

  it("关闭活动标签后优先选择右侧相邻标签", () => {
    const tabs = ["/files/drafts", "/ai/chat", "/terminal/local"];
    expect(workspacePathAfterClose(tabs, "/ai/chat")).toBe("/terminal/local");
    expect(workspacePathAfterClose(tabs, "/terminal/local")).toBe("/ai/chat");
  });

  it("按拖拽目标重排标签并忽略无效目标", () => {
    const tabs = ["/files/drafts", "/ai/chat", "/terminal/local"];
    expect(reorderWorkspaceTabs(tabs, "/files/drafts", "/terminal/local")).toEqual([
      "/ai/chat",
      "/terminal/local",
      "/files/drafts",
    ]);
    expect(reorderWorkspaceTabs(tabs, "/missing", "/ai/chat")).toEqual(tabs);
  });

  it("关闭最后一个标签后进入空工作区", () => {
    expect(removeWorkspaceTab(["/files/drafts"], "/files/drafts")).toEqual([]);
    expect(workspacePathAfterClose(["/files/drafts"], "/files/drafts")).toBe(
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

    useWorkspaceTabsStore.getState().openTab("/files/drafts");
    useWorkspaceTabsStore.getState().splitTab("/files/drafts", "down");
    expect(useWorkspaceTabsStore.getState().split).toEqual({
      direction: "down",
      path: "/files/drafts",
      ratio: 50,
    });

    useWorkspaceTabsStore.getState().closeTab("/files/drafts");
    expect(useWorkspaceTabsStore.getState().split).toBeNull();
  });

  it("分屏比例限制在可操作范围内", () => {
    expect(normalizeWorkspaceSplitRatio(Number.NaN)).toBe(50);
    expect(normalizeWorkspaceSplitRatio(10)).toBe(25);
    expect(normalizeWorkspaceSplitRatio(61)).toBe(61);
    expect(normalizeWorkspaceSplitRatio(90)).toBe(75);
  });
});

it("按真实子页返回系统标签，关闭后忘记该标签的子页", () => {
  const store = useWorkspaceTabsStore.getState();
  store.openTab("/system/network");
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    tabPaths: ["/system/ports"], lastWorkPath: "/system/network", systemPath: "/system/network",
  });
  store.openTab("/overview");
  store.splitTab("/system/ports", "right");
  store.selectSystemSection("/system/environment");
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    tabPaths: ["/system/ports", "/overview"], lastWorkPath: "/overview",
    systemPath: "/system/environment", focusedPane: "split",
  });
  store.closeTab("/system/ports");
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    tabPaths: ["/overview"], lastWorkPath: "/overview", split: null,
    systemPath: "/system/ports", focusedPane: "primary",
  });
});

it("重建后同一主路由的首次提交保留分屏位置与焦点", () => {
  const store = useWorkspaceTabsStore.getState();
  store.openTab("/database");
  store.openTab("/system/environment");
  store.splitTab("/database", "down");
  store.setSplitRatio(47.5);
  store.focusPane("split");
  store.openTab("/system/environment");
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    lastWorkPath: "/system/environment", systemPath: "/system/environment", focusedPane: "split",
    split: { path: "/database", direction: "down", ratio: 47.5 },
  });
  store.closeSplit();
  expect(useWorkspaceTabsStore.getState().focusedPane).toBe("primary");
});
