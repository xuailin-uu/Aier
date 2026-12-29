import { describe, expect, it } from "vitest";
import type { TerminalAsset, TerminalAssetTarget } from "../../lib/ipc/bindings";
import { assetAncestors, assetDescendants, canMoveAsset, compareAssets, filteredTreeAssets, maskAssetValue, matchesAsset } from "./asset-model";
import { navigationGroups } from "../../lib/workspace-navigation";
import { createWorkspace, normalizeWorkspace, reduceWorkspace } from "./workspace-model";

function asset(id: string, name: string, parentId: string | null = null, target: TerminalAssetTarget = { kind: "directory" }): TerminalAsset {
  return { id, createdAt: "2026-09-05T00:00:00Z", updatedAt: "2026-09-05T00:00:00Z", input: { parentId, name, notes: "", expiresAt: null, target } };
}
const assets = [asset("root", "生产"), asset("child", "服务", "root"), asset("ssh", "远程", "child", { kind: "ssh", host: "server.example.test", port: 2222, username: "deploy" }), asset("local", "PowerShell", null, { kind: "localTerminal", shellKind: "powerShell7", startingDirectory: "C:\\work" })];

describe("终端资产目录模型", () => {
  it("SSH 主机与用户名搜索保留完整目录链", () => {
    expect(filteredTreeAssets(assets, " EXAMPLE ").map((entry) => entry.id)).toEqual(["root", "child", "ssh"]);
    expect(matchesAsset(assets[2]!, "DEPLOY")).toBe(true);
    expect(filteredTreeAssets(assets, "missing")).toEqual([]);
  });
  it("资产名称与 Host 使用同一脱敏规则并保持原长度", () => {
    const host = "server.example.test";
    const masked = maskAssetValue(host);
    expect(masked[0]).toBe("s");
    expect(masked.at(-1)).toBe("t");
    expect(masked.slice(1, -1)).toMatch(/^\*+$/);
    expect(masked).toHaveLength(host.length);
    expect(maskAssetValue("生产环境")).toBe("生**境");
    expect(maskAssetValue("a")).toBe("a");
    expect(maskAssetValue("ab")).toBe("ab");
  });
  it("空搜索保留资产且不改变原数组顺序", () => {
    expect(filteredTreeAssets(assets, " ")).toBe(assets);
    expect(assets.map((entry) => entry.id)).toEqual(["root", "child", "ssh", "local"]);
  });
  it("定位可展开所有祖先，删除统计包含完整子树", () => {
    expect(assetAncestors(assets, "ssh")).toEqual(["root", "child"]);
    expect([...assetDescendants(assets, "root")]).toEqual(["root", "child", "ssh"]);
    expect([...assetDescendants(assets, "local")]).toEqual(["local"]);
  });
  it("拖拽只允许改变目录且阻止同目录、非目录和循环移动", () => {
    expect(canMoveAsset(assets, "ssh", "root")).toBe(true);
    expect(canMoveAsset(assets, "ssh", null)).toBe(true);
    expect(canMoveAsset(assets, "root", "child")).toBe(false);
    expect(canMoveAsset(assets, "child", "ssh")).toBe(false);
    expect(canMoveAsset(assets, "child", "root")).toBe(false);
    expect(canMoveAsset(assets, "missing", null)).toBe(false);
  });
  it("目录优先，并按自然数字顺序排序", () => {
    const rows = [asset("b", "目录 10"), assets[3]!, asset("a", "目录 2")];
    expect(rows.sort(compareAssets).map((entry) => entry.id)).toEqual(["a", "b", "local"]);
  });
  it("损坏的循环引用不会导致前端遍历失控", () => {
    const cycle = [asset("a", "A", "b"), asset("b", "B", "a")];
    expect(assetAncestors(cycle, "a")).toEqual(["b"]);
    expect(assetDescendants(cycle, "a").size).toBe(2);
  });
});

describe("资产与现有终端兼容", () => {
  it("终端功能区直接进入终端页面且不显示子菜单", () => {
    const terminalGroup = navigationGroups.find((group) => group.id === "terminal");
    expect(terminalGroup?.path).toBe("/terminal/local");
    expect(terminalGroup?.children).toEqual([]);
  });
  it("本地资产使用自己的目录与名称新建标签，保留原会话", () => {
    const before = createWorkspace("cmd");
    const next = reduceWorkspace(before, { type: "addTab", shellKind: "powerShell7", cwd: "C:\\work", title: "开发终端" });
    expect(next.tabs[0]).toBe(before.tabs[0]);
    expect(next.tabs[1]).toMatchObject({ title: "开发终端", customTitle: true, panes: [{ shellKind: "powerShell7", lastKnownCwd: "C:\\work" }] });
    expect(next.tabs[1]?.id).not.toBe(before.activeTabId);
  });
  it("超过 64 个标签时仍能恢复所有终端及其选中位置", () => {
    let workspace = createWorkspace("cmd");
    for (let index = 0; index < 70; index += 1) workspace = reduceWorkspace(workspace, { type: "addTab", shellKind: "cmd", title: `终端 ${index}` });
    expect(workspace.tabs).toHaveLength(71);
    const restored = normalizeWorkspace(workspace, "cmd");
    expect(restored.tabs.map(tab => tab.id)).toEqual(workspace.tabs.map(tab => tab.id));
    expect(restored.activeTabId).toBe(workspace.tabs.at(-1)?.id);
  });
});
