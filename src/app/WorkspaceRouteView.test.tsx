import { act, StrictMode, useLayoutEffect, type ReactNode } from "react";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createCommitHost } from "../../test/react-commit-host";

function deferred<T>() {
  let resolve!: (result: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

let dispose: (() => Promise<void>) | undefined;
afterEach(async () => {
  await dispose?.();
  dispose = undefined;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function fixture() {
  vi.resetModules();
  const { root, container } = createCommitHost();
  const frames = new Map<number, FrameRequestCallback>();
  let next = 0;
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => { frames.set(++next, fn); return next; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const preload = await import("../lib/workspace-preload");
  const { installUiPerformance, uiPerformanceSamples } = await import("../lib/ui-performance");
  const { getWorkspaceResourceCounts, WorkspacePaneContext } = await import("../lib/workspace-resources");
  const theme = await import("../components/shell/feature-theme-loader");
  const { WorkspaceRouteView } = await import("./WorkspaceRouteView");
  const stop = installUiPerformance(client, async () => undefined, "/overview");
  const page = deferred<Awaited<ReturnType<typeof preload.workspaceFeatureLoaders["/overview"]>>>();
  const provider = deferred<Awaited<ReturnType<typeof theme.loadFeatureTheme>>>();
  const usage = deferred<string>();
  const charts = deferred<string>();
  const read = vi.fn(() => usage.promise);
  const draw = vi.fn(() => charts.promise);
  const load = vi.spyOn(preload.workspaceFeatureLoaders, "/overview").mockReturnValue(page.promise);
  const loadTheme = vi.spyOn(theme, "loadFeatureTheme").mockReturnValue(provider.promise);
  let active = 0, peak = 0;
  const Page = () => {
    useLayoutEffect(() => {
      peak = Math.max(peak, ++active);
      return () => { active--; };
    }, []);
    useQuery({ queryKey: ["usage"], queryFn: read });
    useQuery({ queryKey: ["charts"], queryFn: draw });
    return <div data-feature="overview" />;
  };
  const Theme = ({ children }: { children: ReactNode }) => <div data-theme="current">{children}</div>;
  dispose = async () => {
    await act(async () => root.unmount());
    stop();
    client.clear();
    expect(active).toBe(0);
    expect(getWorkspaceResourceCounts().activeViews).toBe(0);
  };
  return {
    page, provider, usage, charts, load, loadTheme, read, draw, Page, Theme, container,
    preload: () => preload.preloadWorkspaceRoute("/overview", client),
    mount: (pane: "primary" | "split" | "retained" | null = "primary") => act(async () => {
      root.render(!pane ? null : <StrictMode><MemoryRouter initialEntries={["/overview"]}>
        <QueryClientProvider client={client}>
          <WorkspacePaneContext.Provider value={{ path: "/overview", pane }}>
            <WorkspaceRouteView path="/overview" />
          </WorkspacePaneContext.Provider>
        </QueryClientProvider>
      </MemoryRouter></StrictMode>);
    }),
    paint: () => {
      const pending = [...frames.values()];
      frames.clear();
      pending.forEach(fn => fn(performance.now()));
    },
    views: () => getWorkspaceResourceCounts().activeViews,
    ready: () => uiPerformanceSamples().filter(sample => sample.phase === "startupPresented"),
    peak: () => peak,
  };
}

describe("概览模块加载和真实首屏就绪", () => {
  it("预载与严格模式挂载复用同一对模块，等待业务请求与两次绘制才记录就绪", async () => {
    const f = await fixture();
    const preload = f.preload();
    await f.mount();
    expect(f.load).toHaveBeenCalledOnce();
    expect(f.loadTheme).toHaveBeenCalledOnce();
    expect(f.container.children[0]?.attributes.get("role")).toBe("status");
    await act(async () => f.page.resolve({ OverviewPage: f.Page }));
    expect(f.views()).toBe(0);
    expect(f.read).not.toHaveBeenCalled();
    f.paint(); f.paint();
    expect(f.ready()).toHaveLength(0);
    await act(async () => { f.provider.resolve({ default: f.Theme }); await preload; });
    expect(f.views()).toBe(1);
    expect(f.peak()).toBe(1);
    expect(f.container.children[0]?.attributes.get("data-theme")).toBe("current");
    expect(f.read).toHaveBeenCalledOnce();
    expect(f.draw).toHaveBeenCalledOnce();
    await act(async () => f.usage.resolve("analytics"));
    f.paint(); f.paint();
    expect(f.ready()).toHaveLength(0);
    await act(async () => f.charts.resolve("charts"));
    f.paint();
    expect(f.ready()).toHaveLength(0);
    f.paint();
    expect(f.ready()).toEqual([expect.objectContaining({ route: "/overview", succeeded: true })]);
  });

  it("保留但不可见时不导入，早退后晚到的模块不挂载，分屏再进入复用资源", async () => {
    const f = await fixture();
    await f.mount("retained");
    expect(f.load).not.toHaveBeenCalled();
    expect(f.loadTheme).not.toHaveBeenCalled();
    await f.mount();
    await f.mount(null);
    await act(async () => {
      f.page.resolve({ OverviewPage: f.Page });
      f.provider.resolve({ default: f.Theme });
    });
    expect(f.views()).toBe(0);
    expect(f.read).not.toHaveBeenCalled();
    expect(f.ready()).toHaveLength(0);
    await f.mount("split");
    expect(f.load).toHaveBeenCalledOnce();
    expect(f.views()).toBe(1);
    expect(f.peak()).toBe(1);
  });

  it("启动时文档不可见不会预载，切回前台再挂载", async () => {
    const f = await fixture();
    Object.assign(document, { hidden: true, visibilityState: "hidden" });
    await f.preload();
    expect(f.load).not.toHaveBeenCalled();
    expect(f.loadTheme).not.toHaveBeenCalled();
    Object.assign(document, { hidden: false, visibilityState: "visible" });
    f.page.resolve({ OverviewPage: f.Page });
    f.provider.resolve({ default: f.Theme });
    await f.mount();
    expect(f.load).toHaveBeenCalledOnce();
    expect(f.peak()).toBe(1);
  });

  it("已挂载的页面导入失败后走原有懒加载路径，等待其完成再提交", async () => {
    const f = await fixture();
    await f.mount();
    const retry = deferred<{ OverviewPage: typeof f.Page }>();
    f.load.mockReturnValue(retry.promise);
    await act(async () => {
      f.provider.resolve({ default: f.Theme });
      f.page.reject(new Error("offline"));
    });
    expect(f.load).toHaveBeenCalledTimes(2);
    expect(f.views()).toBe(0);
    expect(f.read).not.toHaveBeenCalled();
    expect(f.ready()).toHaveLength(0);
    await act(async () => retry.resolve({ OverviewPage: f.Page }));
    expect(f.views()).toBe(1);
    expect(f.peak()).toBe(1);
  });

  it("预载失败后释放占位，后续可见挂载可重新加载", async () => {
    const f = await fixture();
    const preload = f.preload();
    f.provider.resolve({ default: f.Theme });
    f.page.reject(new Error("offline"));
    await preload;
    expect(f.views()).toBe(0);
    expect(f.ready()).toHaveLength(0);
    f.load.mockResolvedValue({ OverviewPage: f.Page });
    await f.mount();
    expect(f.load).toHaveBeenCalledTimes(2);
    expect(f.views()).toBe(1);
    expect(f.peak()).toBe(1);
  });
});
