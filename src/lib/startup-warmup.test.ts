import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { preloadPortProcesses } from "../features/port-processes/preload";
import { setNativeWindowVisible } from "./workspace-resources";
import { scheduleStartupWarmup } from "./startup-warmup";

vi.mock("../features/port-processes/preload", () => ({ portProcessQueryKey: ["port-processes"], preloadPortProcesses: vi.fn(async () => undefined) }));
beforeEach(() => {
  vi.mocked(preloadPortProcesses).mockClear();
  vi.stubGlobal("document", Object.assign(new EventTarget(), { hidden: false }));
  vi.stubGlobal("window", new EventTarget());
});
afterEach(() => { setNativeWindowVisible(true); vi.unstubAllGlobals(); });

describe("finite startup snapshot warming", () => {
  it("never requests a port snapshot for unrelated pages, even after first paint", async () => {
    const client = new QueryClient();
    for (const route of ["/overview", "/system/network", "/settings/appearance", "/terminal/local"]) {
      const stop = scheduleStartupWarmup(client, route);
      window.dispatchEvent(new CustomEvent("toolbox-ui-performance-sample", { detail: { phase: "startupPresented" } }));
      await Promise.resolve();
      stop();
    }
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    client.clear();
  });
  it("issues one asynchronous snapshot for a restored port page only", async () => {
    const client = new QueryClient();
    const cleanup = scheduleStartupWarmup(client, "/system/ports");
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(preloadPortProcesses).toHaveBeenCalledExactlyOnceWith(client);
    cleanup(); cleanup(); client.clear();
  });
  it("drops scheduled work on a native hide even when WebView still reports visible", async () => {
    const client = new QueryClient();
    const stop = scheduleStartupWarmup(client, "/system/ports");
    window.dispatchEvent(new CustomEvent("toolbox-ui-performance-sample", { detail: { phase: "startupPresented" } }));
    setNativeWindowVisible(false);
    await Promise.resolve();
    expect(document.hidden).toBe(false);
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    setNativeWindowVisible(true);
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    stop();
    client.clear();
  });
  it("never starts queued work after disposal", async () => {
    const client = new QueryClient(); const first = scheduleStartupWarmup(client, "/system/ports");
    first(); first(); await Promise.resolve();
    expect(preloadPortProcesses).not.toHaveBeenCalled(); client.clear();
  });
  it("does not cancel a snapshot now owned by the visible page", () => {
    const client = new QueryClient();
    const observer = new QueryObserver(client, { queryKey: ["port-processes"], queryFn: async () => 1, initialData: 1, staleTime: Infinity });
    const unsubscribe = observer.subscribe(() => undefined);
    const cancel = vi.spyOn(client, "cancelQueries");
    scheduleStartupWarmup(client, "/system/ports")(); expect(cancel).not.toHaveBeenCalled();
    unsubscribe(); client.clear();
  });
});
