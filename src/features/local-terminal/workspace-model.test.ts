import { describe, expect, it } from "vitest";

import { createTab, createWorkspace, normalizeWorkspace, reduceWorkspace } from "./workspace-model";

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
