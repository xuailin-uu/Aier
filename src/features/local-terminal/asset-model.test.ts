import { describe, expect, it } from "vitest";
import type { TerminalAsset, TerminalAssetTarget } from "../../lib/ipc/bindings";
import { assetAncestors, assetDescendants, assetDirectoryOptions, compareAssets, filteredTreeAssets, matchesAsset } from "./asset-model";
import { navigationGroups } from "../../lib/workspace-navigation";
import { createWorkspace, reduceWorkspace } from "./workspace-model";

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
  it("空搜索保留资产且不改变原数组顺序", () => {
    expect(filteredTreeAssets(assets, " ")).toBe(assets);
    expect(assets.map((entry) => entry.id)).toEqual(["root", "child", "ssh", "local"]);
  });
  it("定位可展开所有祖先，删除统计包含完整子树", () => {
    expect(assetAncestors(assets, "ssh")).toEqual(["root", "child"]);
    expect([...assetDescendants(assets, "root")]).toEqual(["root", "child", "ssh"]);
    expect([...assetDescendants(assets, "local")]).toEqual(["local"]);
  });
  it("移动目录时排除自身、子目录与非目录资产", () => {
    expect(assetDirectoryOptions(assets, "root")).toEqual([]);
    expect(assetDirectoryOptions(assets, "child")).toEqual([{ value: "root", label: "生产" }]);
    expect(assetDirectoryOptions(assets, "ssh")).toHaveLength(2);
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
  it("合并导航为单一终端入口", () => {
    expect(navigationGroups.find((group) => group.id === "terminal")?.children).toMatchObject([{ label: "终端", path: "/terminal/local" }]);
    expect(navigationGroups.find((group) => group.id === "terminal")?.children).toHaveLength(1);
  });
  it("本地资产使用自己的目录与名称新建标签，保留原会话", () => {
    const before = createWorkspace("cmd");
    const next = reduceWorkspace(before, { type: "addTab", shellKind: "powerShell7", cwd: "C:\\work", title: "开发终端" });
    expect(next.tabs[0]).toBe(before.tabs[0]);
    expect(next.tabs[1]).toMatchObject({ title: "开发终端", customTitle: true, panes: [{ shellKind: "powerShell7", lastKnownCwd: "C:\\work" }] });
    expect(next.tabs[1]?.id).not.toBe(before.activeTabId);
  });
  it("大量重复打开不会超过现有标签持久化上限", () => {
    let workspace = createWorkspace("cmd");
    for (let index = 0; index < 70; index += 1) workspace = reduceWorkspace(workspace, { type: "addTab", shellKind: "cmd", title: `终端 ${index}` });
    expect(workspace.tabs).toHaveLength(64);
  });
});
