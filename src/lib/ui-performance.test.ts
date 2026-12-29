import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiPerformanceSample } from "./ipc/bindings";

let frames: Map<number, FrameRequestCallback>;
let nextFrame: number;
let cleanup: (() => void) | undefined;
beforeEach(() => {
  vi.resetModules(); vi.useFakeTimers(); frames = new Map(); nextFrame = 0;
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", new EventTarget());
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { frames.set(++nextFrame, callback); return nextFrame; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
});
afterEach(() => { cleanup?.(); cleanup = undefined; vi.useRealTimers(); vi.unstubAllGlobals(); });
async function paint() {
  for (let n = 0; n < 2; n++) {
    await vi.advanceTimersByTimeAsync(16);
    const pending = [...frames.values()]; frames.clear();
    pending.forEach(callback => callback(performance.now()));
  }
}
describe("UI performance diagnostics", () => {
  it("keeps counters pull-only and can turn them off without losing the existing performance feed", async () => {
    const m = await import("./ui-performance");
    const client = new QueryClient();
    const send = vi.fn(async (_samples: UiPerformanceSample[]) => undefined);
    const counters = vi.fn(() => ({
      activeViews: 1, retainedViews: 0, emptyContainers: 0, consumers: 0, dirty: 0, pending: 0, settingsBlocked: 0,
    }));
    cleanup = m.installUiPerformance(client, send, "/api", counters);
    m.commitUiRoute("/api");
    await paint();
    await vi.advanceTimersByTimeAsync(125_000);
    expect(counters).not.toHaveBeenCalled();
    expect(window.__toolboxResidency?.().activeViews).toBe(1);
    expect(counters).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
    const first = m.uiPerformanceSamples();
    cleanup();
    expect(window.__toolboxResidency).toBeUndefined();
    cleanup = m.installUiPerformance(client, send, "/overview");
    expect(window.__toolboxResidency).toBeUndefined();
    m.commitUiRoute("/overview");
    await paint();
    expect(m.uiPerformanceSamples().slice(0, first.length)).toEqual(first);
    expect(m.uiPerformanceSamples().at(-1)).toMatchObject({ phase: "startupPresented", route: "/overview" });
    expect(counters).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalled();
    client.clear();
  });
  it("notifies paint observers synchronously without exposing mutable retained samples", async () => {
    const m = await import("./ui-performance"); const client = new QueryClient();
    cleanup = m.installUiPerformance(client, async () => undefined);
    const observed: UiPerformanceSample[] = [];
    const controller = new AbortController();
    window.addEventListener("toolbox-ui-performance-sample", event => {
      const sample = (event as CustomEvent<UiPerformanceSample>).detail;
      observed.push({ ...sample });
      sample.succeeded = false;
    }, { signal: controller.signal });
    try {
      m.commitUiRoute("/workspace/empty");
      expect(observed).toHaveLength(0);
      await paint();
      expect(observed).toEqual([expect.objectContaining({ phase: "startupPresented", succeeded: true })]);
      expect(m.uiPerformanceSamples().at(-1)?.succeeded).toBe(true);
    } finally { controller.abort(); client.clear(); }
  });
  it("removes queries/fragments and accepts only known application routes", async () => {
    const m = await import("./ui-performance");
    expect(m.performanceRoute("/api?token=private#secret")).toBe("/api");
    expect(m.performanceRoute("/settings/notifications")).toBe("/settings/notifications");
    expect(m.performanceRoute("/settings/about")).toBe("/settings/about");
    expect(m.performanceRoute("/settings/ai/agent")).toBe("/settings/ai/agent");
    expect(m.performanceRoute("/settings/ai/general")).toBe("/settings/ai/general");
    expect(m.performanceRoute("https://private.invalid/api")).toBeNull();
    expect(m.performanceRoute("/unknown/private")).toBeNull();
  });
  it("records startup after paint and does not treat route commit as data readiness", async () => {
    const m = await import("./ui-performance"); const client = new QueryClient();
    cleanup = m.installUiPerformance(client, async () => undefined);
    m.commitUiRoute("/workspace/empty"); await paint();
    expect(m.uiPerformanceSamples().some(s => s.phase === "startupPresented")).toBe(true);
    m.beginUiNavigation("/database");
    let finish!: (value: string) => void;
    const observer = new QueryObserver(client, { queryKey: ["fixture"], queryFn: () => new Promise<string>(resolve => { finish = resolve; }), retry: false });
    const unsubscribe = observer.subscribe(() => undefined);
    m.commitUiRoute("/database"); await paint();
    expect(m.uiPerformanceSamples().some(s => s.phase === "routeReady")).toBe(false);
    finish("loaded"); await vi.advanceTimersByTimeAsync(0); await paint();
    expect(m.uiPerformanceSamples().find(s => s.phase === "routeReady")).toMatchObject({ route: "/database", succeeded: true });
    unsubscribe(); client.clear();
  });
  it("reports failed data loading instead of counting an error page as a successful navigation", async () => {
    const m = await import("./ui-performance"); const client = new QueryClient();
    cleanup = m.installUiPerformance(client, async () => undefined); m.beginUiNavigation("/api");
    let fail!: (reason: Error) => void;
    const observer = new QueryObserver(client, { queryKey: ["fixture-error"], queryFn: () => new Promise<never>((_, reject) => { fail = reject; }), retry: false });
    const unsubscribe = observer.subscribe(() => undefined);
    m.commitUiRoute("/api"); fail(new Error("fixture"));
    await vi.advanceTimersByTimeAsync(0); await paint();
    expect(m.uiPerformanceSamples().find(s => s.phase === "routeReady")).toMatchObject({ succeeded: false });
    unsubscribe(); client.clear();
  });
  it("bounds retention and batches, permits one IPC in flight and cleans up timers/listeners", async () => {
    const m = await import("./ui-performance"); const client = new QueryClient();
    let finish!: () => void;
    const sink = vi.fn((_batch: UiPerformanceSample[]) => new Promise<void>(resolve => { finish = resolve; }));
    cleanup = m.installUiPerformance(client, sink);
    for (let n = 0; n < 100; n++) await m.traceModuleLoad("/api", async () => n);
    expect(m.uiPerformanceSamples()).toHaveLength(64);
    expect(sink).toHaveBeenCalledOnce();
    finish(); await vi.advanceTimersByTimeAsync(0);
    expect(sink.mock.calls.length).toBe(2);
    expect(sink.mock.calls[1]?.[0].length).toBeLessThanOrEqual(16);
    cleanup(); finish(); await vi.advanceTimersByTimeAsync(0);
    expect(vi.getTimerCount()).toBe(0); expect(frames.size).toBe(0); client.clear();
  });
  it("records a bounded timeout if the target never commits", async () => {
    const m = await import("./ui-performance"); const client = new QueryClient();
    cleanup = m.installUiPerformance(client, async () => undefined); m.beginUiNavigation("/api");
    await vi.advanceTimersByTimeAsync(15_000);
    expect(m.uiPerformanceSamples().find(s => s.phase === "routeTimeout")).toMatchObject({ route: "/api", durationMs: 15_000, succeeded: false });
    client.clear();
  });
});

it("waits for the overview query before reporting the new home page", async () => {
  const m = await import("./ui-performance");
  const client = new QueryClient();
  cleanup = m.installUiPerformance(client, async () => undefined, "/overview");
  let finish!: () => void;
  const observer = new QueryObserver(client, {
    queryKey: ["ai-usage-analytics"],
    queryFn: () => new Promise<string>(resolve => { finish = () => resolve("loaded"); }),
  });
  const unsubscribe = observer.subscribe(() => undefined);
  m.commitUiRoute("/overview");
  await paint();
  expect(m.uiPerformanceSamples().some(s => s.phase === "startupPresented")).toBe(false);
  finish();
  await vi.advanceTimersByTimeAsync(0);
  await paint();
  expect(m.uiPerformanceSamples().find(s => s.phase === "startupPresented"))
    .toMatchObject({ route: "/overview", succeeded: true });
  unsubscribe();
  client.clear();
});
