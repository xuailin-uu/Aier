import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { preloadPortProcesses } from "../features/port-processes/preload";
import { scheduleStartupWarmup } from "./startup-warmup";

vi.mock("../features/port-processes/preload", () => ({ preloadPortProcesses: vi.fn(async () => undefined) }));
beforeEach(() => {
  vi.mocked(preloadPortProcesses).mockClear();
  vi.stubGlobal("document", { hidden: false });
  vi.stubGlobal("window", Object.assign(new EventTarget(), {
    requestIdleCallback: (callback: () => void) => { queueMicrotask(callback); return 1; },
    cancelIdleCallback: vi.fn(),
  }));
});
afterEach(() => vi.unstubAllGlobals());

describe("finite startup snapshot warming", () => {
  it("issues one asynchronous snapshot without delaying rendering or creating a polling timer", async () => {
    const client = new QueryClient(); const cleanup = scheduleStartupWarmup(client);
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(preloadPortProcesses).not.toHaveBeenCalled();
    window.dispatchEvent(new CustomEvent("toolbox-ui-performance-sample", { detail: { phase: "startupPresented" } }));
    await Promise.resolve();
    expect(preloadPortProcesses).toHaveBeenCalledExactlyOnceWith(client);
    cleanup(); cleanup(); client.clear();
  });
  it("never starts queued work after disposal", async () => {
    const client = new QueryClient(); const first = scheduleStartupWarmup(client);
    first(); first(); await Promise.resolve();
    expect(preloadPortProcesses).not.toHaveBeenCalled(); client.clear();
  });
  it("does not cancel a snapshot now owned by the visible page", () => {
    const client = new QueryClient();
    const observer = new QueryObserver(client, { queryKey: ["port-processes"], queryFn: async () => 1, initialData: 1, staleTime: Infinity });
    const unsubscribe = observer.subscribe(() => undefined);
    const cancel = vi.spyOn(client, "cancelQueries");
    scheduleStartupWarmup(client)(); expect(cancel).not.toHaveBeenCalled();
    unsubscribe(); client.clear();
  });
});
