import { act, StrictMode, useLayoutEffect, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { Root } from "react-dom/client";
import { createCommitHost } from "../../../test/react-commit-host";
import { MemoryRouter, useLocation, useNavigate, type NavigateFunction } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUiStore } from "../../stores/ui-store";
import { useWorkspaceTabsStore, workspacePathAfterClose } from "../../stores/workspace-tabs-store";
import { isSettingsPath, workspaceEmptyPath, workspaceTabPath, type SettingsPath } from "../../lib/workspace-navigation";
import {
  getWorkspaceResourceCounts, prepareResume, recordSettingsInput, runWorkspaceOperation, setNativeWindowVisible, useCompositionLease, useDetachedSettings, usePageValue,
  useSettingsResidency, useWindowVisibility, useWorkspaceLease, useWorkspaceTabLease, useWorkspaceVisible,
  WorkspacePaneContext, type SettingsResidency,
} from "../../lib/workspace-resources";
import { SystemWorkspace } from "../../app/SystemWorkspace";
import { useStatusBarTargets } from "./use-status-bar-targets";
import { WorkspaceTabs } from "./WorkspaceTabs";
import { WorkspaceProtectionProvider, useProtectWorkspace, useWorkspaceProtection } from "./WorkspaceProtection";
import { RoutePerformance } from "./RoutePerformance";

vi.mock("../ui", () => {
  const panel = ({ children }: { children: ReactNode }) => children;
  return { ResizablePanel: panel, ResizablePanelGroup: panel, ResizableHandle: () => null };
});
vi.mock("../../lib/workspace-preload", () => ({
  workspaceFeatureLoaders: {
    "/system/ports": async () => ({ PortProcessesPage: () => <Page path="/system/ports" /> }),
    "/system/network": async () => ({ NetworkPage: () => <Page path="/system/network" /> }),
    "/system/environment": async () => ({ EnvironmentVariablesPage: () => <Page path="/system/environment" /> }),
  },
}));
vi.mock("../../lib/window-residency", () => ({ useWindowResidency: () => vi.fn() }));
vi.mock("radix-ui/tabs", () => ({ Root: ({ children }: { children: ReactNode }) => children }));
type Prompt = { open: boolean; onOpenChange: (open: boolean) => void; onConfirm: () => Promise<void> };
let prompt: Prompt;
vi.mock("../ui/ConfirmDialog", () => ({
  ConfirmDialog: (next: Prompt) => { prompt = next; return null; },
}));

let root: Root;
let navigate: NavigateFunction;
const mounted = new Set<string>();
let dirty = false;
let settings: SettingsResidency = "clean";
let composition: ReturnType<typeof useCompositionLease>;
const visible = new Set<string>();
const statusOwners = new Set<string>();
const client = new QueryClient();
const records = new Map<string, string>();
let consumer = false;

function Page({ path }: { path: string }) {
  useWorkspaceLease(path, path === "/api" && consumer);
  useWorkspaceTabLease(path, path === "/files/explorer");
  const live = useWorkspaceVisible();
  const targets = useStatusBarTargets(path);
  useLayoutEffect(() => {
    if (targets) statusOwners.add(path);
    return () => { statusOwners.delete(path); };
  }, [path, targets]);
  useLayoutEffect(() => {
    if (live) visible.add(path);
    return () => { visible.delete(path); };
  }, [path, live]);
  useProtectWorkspace(workspaceTabPath(path), () => (path === "/api" || path === "/system/environment") && dirty
    ? { description: "未保存的请求", preserveOnNavigate: true, discard: () => { dirty = false; } }
    : null);
  useLayoutEffect(() => {
    mounted.add(path);
    return () => { mounted.delete(path); };
  }, [path]);
  return null;
}

function Settings({ path }: { path: SettingsPath }) {
  useSettingsResidency(path, settings);
  usePageValue(path, "unregisteredInput", "never serialize this");
  return null;
}
let protection: ReturnType<typeof useWorkspaceProtection>;

function SettingsHost({ path }: { path: SettingsPath }) {
  protection = useWorkspaceProtection();
  const detached = useDetachedSettings(path);
  return detached ? null : <RoutePerformance path={path}><Settings path={path} /></RoutePerformance>;
}

function Shell() {
  const { pathname } = useLocation();
  navigate = useNavigate();
  const shown = useWindowVisibility();
  composition = useCompositionLease();
  return <WorkspaceProtectionProvider>
    <WorkspaceTabs hidden={pathname.startsWith("/settings")} renderWorkspaceRoute={path =>
      path === "/system/ports" ? <SystemWorkspace /> : <RoutePerformance path={path}><Page path={path} /></RoutePerformance>
    } />
    {isSettingsPath(pathname) && <WorkspacePaneContext.Provider value={{ path: pathname, pane: shown ? "settings" : "retained" }}>
      <SettingsHost path={pathname} />
    </WorkspacePaneContext.Provider>}
  </WorkspaceProtectionProvider>;
}
function render(path = "/overview") {
  return act(async () => {
    root.render(<StrictMode><QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}><Shell /></MemoryRouter>
    </QueryClientProvider></StrictMode>);
  });
}
const go = (path: string) => act(async () => { await navigate(path); });

beforeEach(() => {
  dirty = false;
  consumer = false;
  settings = "clean";
  records.clear();
  vi.stubGlobal("localStorage", {
    setItem: (key: string, value: string) => records.set(key, value),
    getItem: (key: string) => records.get(key),
    removeItem: (key: string) => records.delete(key),
  });
  vi.useFakeTimers();
  useUiStore.setState({ workspaceTabsEnabled: false });
  root = createCommitHost().root;
});
afterEach(async () => {
  await act(async () => root.unmount());
  expect(mounted.size).toBe(0);
  expect(getWorkspaceResourceCounts()).toEqual({
    activeViews: 0, retainedViews: 0, consumers: 0, pending: 0, dirty: 0, settingsBlocked: 0, emptyContainers: 0,
  });
  setNativeWindowVisible(true);
  useWorkspaceTabsStore.getState().closeAllTabs();
  useUiStore.setState({ workspaceTabsEnabled: true });
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("工作区渲染与保护", () => {
  it("真退出只提示实际改动或在途操作，用户仍能取消或明确放弃", async () => {
    settings = "dirty";
    const path = "/settings/ai/providers";
    await render(path);
    const close = vi.fn();
    expect(await protection.request([path], close)).toBe(true);
    expect(close).toHaveBeenCalledTimes(1);
    recordSettingsInput(path);
    let decision!: Promise<boolean>;
    await act(async () => { decision = protection.request([path], close); });
    expect(prompt.open).toBe(true);
    await act(async () => { prompt.onOpenChange(false); expect(await decision).toBe(false); });
    expect(close).toHaveBeenCalledTimes(1);
    settings = "pending";
    await render();
    await act(async () => { decision = protection.request([path], close); });
    expect(prompt.open).toBe(true);
    await act(async () => { await prompt.onConfirm(); expect(await decision).toBe(true); });
    expect(close).toHaveBeenCalledTimes(2);
    expect(prompt.open).toBe(false);
  });

  it.each(["dirty", "pending", "selecting", "authorizing"] as const)(
    "设置子页 %s 时保留原表单和取消入口，落定后自动卸载且只保留轻量登记", async state => {
      settings = state;
      const path = "/settings/ai/providers";
      await render("/api");
      await go(path);
      const changeRoute = vi.fn();
      expect(await protection.request([path], changeRoute, "navigate")).toBe(false);
      expect(changeRoute).not.toHaveBeenCalled();
      await act(() => setNativeWindowVisible(false));
      expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 0, retainedViews: 1, settingsBlocked: 1 });
      expect(prepareResume(path)).toBe(false);
      settings = "clean";
      await render();
      expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 0, retainedViews: 0, settingsBlocked: 0 });
      expect(prepareResume(path)).toBe(true);
      await act(() => setNativeWindowVisible(true));
      expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 1, retainedViews: 0, settingsBlocked: 0 });
      expect(await protection.request([path], changeRoute, "navigate")).toBe(true);
      expect(changeRoute).toHaveBeenCalledTimes(1);
    });

  it("设置弹窗先关闭时保留独立命令，失败后再次检查隐藏页面", async () => {
    const path = "/settings/ai/plugins";
    await render("/api");
    await go(path);
    let fail!: () => void;
    const task = runWorkspaceOperation(path, () => new Promise<void>((_, reject) => {
      fail = () => reject(new Error("failed"));
    }));
    await act(() => setNativeWindowVisible(false));
    expect(prepareResume(path)).toBe(false);
    expect(getWorkspaceResourceCounts()).toMatchObject({ retainedViews: 1, pending: 1 });
    await act(async () => { fail(); await expect(task).rejects.toThrow("failed"); });
    expect(getWorkspaceResourceCounts()).toMatchObject({ retainedViews: 0, pending: 0 });
    expect(prepareResume(path)).toBe(true);
  });

  it("仅挂载可见的业务页，切入设置后保留被保护的分屏", async () => {
    consumer = true;
    await render("/api");
    await go("/overview");
    expect([...mounted].sort()).toEqual(["/api", "/overview"]);
    await act(() => useWorkspaceTabsStore.getState().splitTab("/api", "right"));
    expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 2, consumers: 1, retainedViews: 0 });
    await go("/settings/appearance");
    expect([...mounted]).toEqual(["/api"]);
    expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 1, consumers: 1, retainedViews: 1 });
    expect(prepareResume("/settings/appearance")).toBe(false);
    await go("/overview");
    expect([...mounted].sort()).toEqual(["/api", "/overview"]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("关闭最后一个干净文件标签后只剩空工作区，允许休眠并且没有残留消费者", async () => {
    const path = "/files/explorer";
    await render(path);
    const tabs = useWorkspaceTabsStore.getState();
    expect(tabs.tabPaths).toEqual([path]);
    expect(getWorkspaceResourceCounts().consumers).toBe(1);
    await act(async () => {
      tabs.closeTab(path);
      await navigate(workspacePathAfterClose(tabs.tabPaths, path));
    });
    expect([...mounted]).toEqual([workspaceEmptyPath]);
    expect(getWorkspaceResourceCounts()).toMatchObject({ emptyContainers: 1, retainedViews: 0, consumers: 0 });
    await act(() => setNativeWindowVisible(false));
    expect(prepareResume(workspaceEmptyPath)).toBe(true);
    expect([...mounted]).toEqual([]);
  });

  it("关闭文件标签时释放撤销历史，只在独立操作仍在进行时保留页面", async () => {
    const path = "/files/explorer";
    await render(path);
    await go("/overview");
    expect(mounted.has(path)).toBe(true);
    let finish!: () => void;
    let task!: Promise<void>;
    await act(async () => {
      task = runWorkspaceOperation(path, () => new Promise<void>(resolve => { finish = resolve; }));
      useWorkspaceTabsStore.getState().closeTab(path);
    });
    expect(getWorkspaceResourceCounts()).toMatchObject({ consumers: 0, retainedViews: 1, pending: 1 });
    await act(async () => { finish(); await task; });
    expect([...mounted]).toEqual(["/overview"]);
    await go(path);
    await act(async () => {
      useWorkspaceTabsStore.getState().closeAllTabs();
      await navigate(workspaceEmptyPath);
    });
    expect([...mounted]).toEqual([workspaceEmptyPath]);
    expect(getWorkspaceResourceCounts()).toMatchObject({ consumers: 0, retainedViews: 0, pending: 0 });
  });

  it("没有独立消费者时脏稿仍阻止卸载，保存后可释放", async () => {
    dirty = true;
    await render("/api");
    await go("/overview");
    expect([...mounted].sort()).toEqual(["/api", "/overview"]);
    dirty = false;
    await render();
    expect([...mounted]).toEqual(["/overview"]);
  });

  it("隐藏空页时停止挂载，恢复后仍为用户清空的页面", async () => {
    await render(workspaceEmptyPath);
    expect([...mounted]).toEqual([workspaceEmptyPath]);
    expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 0, emptyContainers: 1 });
    Object.assign(document, { hidden: true, visibilityState: "hidden" });
    await act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(mounted.size).toBe(0);
    Object.assign(document, { hidden: false, visibilityState: "visible" });
    await act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect([...mounted]).toEqual([workspaceEmptyPath]);
  });

  it("保留环境变量编辑器时，其他系统子页仍能随实际分屏挂载和释放", async () => {
    dirty = true;
    await render("/system/environment");
    await go("/system/network");
    expect([...visible]).toEqual(["/system/network"]);
    expect([...mounted].sort()).toEqual(["/system/environment", "/system/network"]);
    await go("/overview");
    expect([...mounted].sort()).toEqual(["/overview", "/system/environment"]);
    const tabs = useWorkspaceTabsStore.getState();
    await act(() => tabs.splitTab("/system/ports", "down"));
    expect([...visible].sort()).toEqual(["/overview", "/system/network"]);
    expect([...statusOwners]).toEqual(["/overview"]);
    await act(() => tabs.focusPane("split"));
    expect([...statusOwners]).toEqual(["/system/network"]);
    await act(() => tabs.selectSystemSection("/system/ports"));
    expect([...visible].sort()).toEqual(["/overview", "/system/ports"]);
    expect([...statusOwners]).toEqual(["/system/ports"]);
    expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 2, retainedViews: 1, dirty: 1 });
    await act(() => tabs.closeSplit());
    expect([...statusOwners]).toEqual(["/overview"]);
    expect([...visible]).toEqual(["/overview"]);
    expect([...mounted].sort()).toEqual(["/overview", "/system/environment"]);
    dirty = false;
    await render();
    expect([...mounted]).toEqual(["/overview"]);
  });

  it("系统可见与文档可见必须同时满足，输入法组合结束前保留实例", async () => {
    await render("/api");
    await act(() => composition.start("/api"));
    await act(() => setNativeWindowVisible(false));
    expect(getWorkspaceResourceCounts()).toMatchObject({ activeViews: 0, retainedViews: 1, pending: 1 });
    expect(prepareResume("/api")).toBe(false);
    await act(async () => { composition.end(); });
    expect(mounted.size).toBe(0);
    Object.assign(document, { hidden: true, visibilityState: "hidden" });
    await act(() => setNativeWindowVisible(true));
    expect(mounted.size).toBe(0);
    Object.assign(document, { hidden: false, visibilityState: "visible" });
    await act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect([...visible]).toEqual(["/api"]);
  });

  it("设置覆盖分屏时仅允许已登记干净页休眠，切换后复查", async () => {
    await render("/system/network");
    await go("/overview");
    await act(() => useWorkspaceTabsStore.getState().splitTab("/system/ports", "right"));
    const path = "/settings/ai/mcp-market";
    await go(path);
    expect([...mounted]).toEqual([]);
    expect(prepareResume(path)).toBe(true);
    const raw = records.get("toolbox:workspace-resume-v2")!;
    expect(JSON.parse(raw)).toMatchObject({
      path, lastWorkPath: "/overview", split: { path: "/system/ports", ratio: 50 }, systemPath: "/system/network",
    });
    expect(raw).not.toContain("never serialize this");
    for (const state of ["dirty", "pending", "selecting", "authorizing"] as const) {
      settings = state;
      await render();
      expect(getWorkspaceResourceCounts().settingsBlocked).toBe(1);
      expect(prepareResume(path)).toBe(false);
    }
    settings = "clean";
    await render();
    expect(prepareResume(path)).toBe(true);
    await go("/settings/unknown");
    expect(getWorkspaceResourceCounts().settingsBlocked).toBe(1);
    expect(prepareResume("/settings/unknown")).toBe(false);
    await go("/overview");
    expect([...visible].sort()).toEqual(["/overview", "/system/network"]);
  });
});
