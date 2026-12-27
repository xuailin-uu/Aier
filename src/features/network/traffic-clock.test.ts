import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { subscribeTraffic } from "./preload";

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });
it("uses one timer, pauses while hidden and stops after the final release", () => {
  vi.useFakeTimers();
  const doc = Object.assign(new EventTarget(), { hidden: false });
  vi.stubGlobal("document", doc);
  const client = new QueryClient();
  const read = vi.spyOn(client, "prefetchQuery").mockResolvedValue();
  const slow = subscribeTraffic(client, 2000);
  const fast = subscribeTraffic(client, 1000);
  vi.advanceTimersByTime(4000);
  expect(read).toHaveBeenCalledTimes(4);
  doc.hidden = true;
  doc.dispatchEvent(new Event("visibilitychange"));
  vi.advanceTimersByTime(4000);
  expect(read).toHaveBeenCalledTimes(4);
  fast();
  doc.hidden = false;
  doc.dispatchEvent(new Event("visibilitychange"));
  vi.advanceTimersByTime(4000);
  expect(read).toHaveBeenCalledTimes(6);
  slow();
  expect(vi.getTimerCount()).toBe(0);
  client.clear();
});

it.each([5000, 10000, 30000, 60000] as const)("honors the process refresh interval of %i ms after releasing the faster view", interval => {
  vi.useFakeTimers();
  vi.stubGlobal("document", Object.assign(new EventTarget(), { hidden: false }));
  const client = new QueryClient();
  const read = vi.spyOn(client, "prefetchQuery").mockResolvedValue();
  const releaseProcess = subscribeTraffic(client, interval);
  const releaseNetwork = subscribeTraffic(client, 1000);
  vi.advanceTimersByTime(1000);
  releaseNetwork();
  vi.advanceTimersByTime(interval - 1);
  expect(read).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(1);
  expect(read).toHaveBeenCalledTimes(2);
  releaseProcess();
  expect(vi.getTimerCount()).toBe(0);
  client.clear();
});

it("keeps the faster pane's deadline while a slower pane attaches and releases twice", () => {
  vi.useFakeTimers();
  const doc = Object.assign(new EventTarget(), { hidden: false });
  vi.stubGlobal("document", doc);
  const add = vi.spyOn(doc, "addEventListener");
  const remove = vi.spyOn(doc, "removeEventListener");
  const client = new QueryClient();
  const read = vi.spyOn(client, "prefetchQuery").mockResolvedValue();
  const detachFast = subscribeTraffic(client, 1000);
  for (let n = 0; n < 3; n++) {
    vi.advanceTimersByTime(450);
    const detachSlow = subscribeTraffic(client, 5000);
    vi.advanceTimersByTime(450);
    detachSlow();
    detachSlow();
    vi.advanceTimersByTime(100);
    expect(read).toHaveBeenCalledTimes(n + 1);
  }
  detachFast();
  expect(add).toHaveBeenCalledTimes(1);
  expect(remove).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
  client.clear();
});
