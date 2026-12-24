import { describe, expect, it } from "vitest";

import { paneLayout } from "./pane-layout";
import { createTab, createWorkspace, normalizeWorkspace, reduceWorkspace } from "./workspace-model";

describe("终端工作台 reducer", () => {
  it("混合分屏恢复、拖动和关闭原窗格时保留其余连接", () => {
    const initial = createWorkspace("cmd");
    const tabId = initial.activeTabId;
    const first = initial.tabs[0]!.activePaneId;
    const split = reduceWorkspace(initial, { type: "splitTab", tabId, shellKind: "cmd" });
    const nested = reduceWorkspace(split, { type: "splitTab", tabId, shellKind: "bash", sourceId: first, down: true });
    const resized = reduceWorkspace(nested, { type: "setSplitRatio", tabId, index: 1, ratio: 96 });
    const restored = normalizeWorkspace(JSON.parse(JSON.stringify(resized)), "cmd");
    const tab = restored.tabs[0]!;
    expect(paneLayout(tab).boxes.get(tab.activePaneId)).toEqual({ x: 0, y: 75, w: 50, h: 25 });
    const closed = reduceWorkspace(restored, { type: "closePane", tabId, paneId: first });
    expect(paneLayout(closed.tabs[0]!).boxes.get(tab.activePaneId)).toEqual({ x: 0, y: 0, w: 50, h: 100 });
    expect(closed.tabs[0]!.panes).toHaveLength(2);
  });

  it("旧左右布局保留比例，同标签遵守宿主八个会话预算", () => {
    const original = createWorkspace("cmd");
    const tabId = original.activeTabId;
    const tab = original.tabs[0]!;
    tab.panes.push(createTab("bash").panes[0]!);
    tab.splitRatio = 35;
    let workspace = normalizeWorkspace(original, "cmd");
    expect(paneLayout(workspace.tabs[0]!).boxes.get(tab.activePaneId)?.w).toBe(35);
    for (let i = 0; i < 7; i++) {
      workspace = reduceWorkspace(workspace, { type: "splitTab", tabId, shellKind: "cmd", down: i % 2 === 0 });
    }
    expect(workspace.tabs[0]!.panes).toHaveLength(8);
    expect(paneLayout(workspace.tabs[0]!).boxes.size).toBe(8);
  });

  it("关闭活动标签时选择邻近标签，并允许关闭最后一个标签", () => {
    const initial = createWorkspace("powerShell7");
    const withSecond = reduceWorkspace(initial, { type: "addTab", shellKind: "cmd" });
    const closed = reduceWorkspace(withSecond, {
      type: "closeTab",
      tabId: withSecond.activeTabId,
    });
    expect(closed.tabs).toHaveLength(1);
    expect(closed.activeTabId).toBe(closed.tabs[0]?.id);
    const replacement = reduceWorkspace(closed, {
      type: "closeTab",
      tabId: closed.activeTabId,
    });
    expect(replacement.tabs).toHaveLength(0);
    expect(replacement.activeTabId).toBe("");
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
    expect(split.tabs[0]?.title).toBe("CMD");
    const renamed = reduceWorkspace(split, { type: "renameTab", tabId, title: "服务终端" });
    const firstPaneId = renamed.tabs[0]!.panes[0]!.id;
    const activated = reduceWorkspace(renamed, { type: "activatePane", tabId, paneId: firstPaneId });
    expect(activated.tabs[0]?.title).toBe("服务终端");
  });

  it("新增标签仅使用 Shell 名称且归一化旧的自动标题", () => {
    expect(createTab("powerShell7").title).toBe("PowerShell");
    expect(createTab("windowsPowerShell").title).toBe("PowerShell");
    expect(createTab("cmd").title).toBe("CMD");
    expect(createTab("wslDefault").title).toBe("WSL");

    const legacy = createWorkspace("powerShell7");
    legacy.tabs[0]!.title = "PowerShell 7 · 主目录";
    expect(normalizeWorkspace(legacy, "cmd").tabs[0]?.title).toBe("PowerShell");

    legacy.tabs = [];
    legacy.activeTabId = "missing";
    expect(normalizeWorkspace(legacy, "cmd")).toMatchObject({ tabs: [], activeTabId: "" });
  });

  it("在 SSH 标签和分屏中保留远程资产标识", () => {
    const initial = createWorkspace("powerShell7");
    const opened = reduceWorkspace(initial, {
      type: "addTab",
      shellKind: "bash",
      title: "生产服务器",
      terminalAssetId: "asset-ssh",
    });
    const sshTab = opened.tabs.at(-1)!;
    expect(sshTab.panes[0]?.terminalAssetId).toBe("asset-ssh");

    const split = reduceWorkspace(opened, {
      type: "splitTab",
      tabId: sshTab.id,
      shellKind: "bash",
      terminalAssetId: sshTab.panes[0]?.terminalAssetId ?? null,
    });
    expect(split.tabs.at(-1)?.panes[1]?.terminalAssetId).toBe("asset-ssh");
  });
});
