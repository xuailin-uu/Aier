import { describe, expect, it } from "vitest";

import { createWorkspace, reduceWorkspace } from "./workspace-model";

describe("终端工作台 reducer", () => {
  it("一个标签最多拆分为两个窗格并限制比例", () => {
    const initial = createWorkspace("powerShell7");
    const tabId = initial.activeTabId;
    const split = reduceWorkspace(initial, { type: "splitTab", tabId, shellKind: "cmd" });
    const ignored = reduceWorkspace(split, { type: "splitTab", tabId, shellKind: "wslDefault" });
    expect(ignored.tabs[0]?.panes).toHaveLength(2);
    const resized = reduceWorkspace(ignored, { type: "setSplitRatio", tabId, ratio: 96 });
    expect(resized.tabs[0]?.splitRatio).toBe(75);
  });

  it("关闭活动标签时选择邻近标签，关闭最后标签时创建替代标签", () => {
    const initial = createWorkspace("powerShell7");
    const withSecond = reduceWorkspace(initial, { type: "addTab", shellKind: "cmd" });
    const closed = reduceWorkspace(withSecond, {
      type: "closeTab",
      tabId: withSecond.activeTabId,
      fallbackShell: "powerShell7",
    });
    expect(closed.tabs).toHaveLength(1);
    expect(closed.activeTabId).toBe(closed.tabs[0]?.id);
    const replacement = reduceWorkspace(closed, {
      type: "closeTab",
      tabId: closed.activeTabId,
      fallbackShell: "cmd",
    });
    expect(replacement.tabs[0]?.panes[0]?.shellKind).toBe("cmd");
  });

  it("活动窗格切换时更新自动标题但保留手动标题", () => {
    const initial = createWorkspace("powerShell7");
    const tabId = initial.activeTabId;
    const split = reduceWorkspace(initial, {
      type: "splitTab",
      tabId,
      shellKind: "cmd",
      cwd: "C:\\work\\api",
    });
    expect(split.tabs[0]?.title).toBe("CMD · api");
    const renamed = reduceWorkspace(split, { type: "renameTab", tabId, title: "服务终端" });
    const firstPaneId = renamed.tabs[0]!.panes[0]!.id;
    const activated = reduceWorkspace(renamed, { type: "activatePane", tabId, paneId: firstPaneId });
    expect(activated.tabs[0]?.title).toBe("服务终端");
  });
});
