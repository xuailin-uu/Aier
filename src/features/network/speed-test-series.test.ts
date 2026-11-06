import { describe, expect, it, vi } from "vitest";
import { runSpeedTestSeries } from "./speed-test-series";

function result(siteId: string) {
  return { siteId, testedAt: "2026-11-06T00:00:00Z", success: true, latencyMs: 50, timedOut: false, message: null };
}

describe("eight-sample concurrent series", () => {
  it("keeps matching IDs in the speed and latency lists independent", async () => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const speedProbe = vi.fn(async (id: string) => { await held; return result(id); });
    const latencyProbe = vi.fn(async (id: string) => result(id));
    const finished = vi.fn();
    const speed = runSpeedTestSeries({ siteIds: ["same"], scope: "speed", signal: new AbortController().signal, probe: speedProbe, onSample: vi.fn(), onSiteFinished: vi.fn() });
    const latency = runSpeedTestSeries({ siteIds: ["same"], scope: "latency", signal: new AbortController().signal, probe: latencyProbe, onSample: vi.fn(), onSiteFinished: finished });
    await vi.waitFor(() => expect(finished).toHaveBeenCalledWith("same"));
    expect(speedProbe).toHaveBeenCalledTimes(1);
    expect(latencyProbe).toHaveBeenCalledTimes(8);
    release();
    await Promise.all([speed, latency]);
  });
  it("starts all sites together and lets a fast site finish eight times before a slow site", async () => {
    let release = () => {};
    const slow = new Promise<void>((resolve) => { release = resolve; });
    const probe = vi.fn(async (siteId: string) => {
      if (siteId === "slow") await slow;
      return result(siteId);
    });
    const finished = vi.fn();
    const sample = vi.fn();
    const task = runSpeedTestSeries({ siteIds: ["fast", "slow"], signal: new AbortController().signal, probe, onSample: sample, onSiteFinished: finished });
    expect(probe.mock.calls.map(([id]) => id)).toEqual(["fast", "slow"]);
    await vi.waitFor(() => expect(finished).toHaveBeenCalledWith("fast"));
    expect(probe.mock.calls.filter(([id]) => id === "fast")).toHaveLength(8);
    expect(probe.mock.calls.filter(([id]) => id === "slow")).toHaveLength(1);
    release();
    expect(await task).toBe(0);
    expect(sample).toHaveBeenCalledTimes(16);
    expect(sample.mock.calls.filter(([id]) => id === "slow").map(([, index]) => index)).toEqual([0, 1, 2, 3, 4, 5, 6, 7]);
  });

  it("records a failed attempt in its slot and continues the remaining rounds", async () => {
    const sample = vi.fn();
    const probe = vi.fn().mockRejectedValueOnce(new Error("IPC failed")).mockResolvedValue(result("site"));
    const failures = await runSpeedTestSeries({ siteIds: ["site"], signal: new AbortController().signal, probe, onSample: sample, onSiteFinished: vi.fn() });
    expect(failures).toBe(1);
    expect(probe).toHaveBeenCalledTimes(8);
    expect(sample).toHaveBeenNthCalledWith(1, "site", 0, null);
    expect(sample).toHaveBeenNthCalledWith(8, "site", 7, result("site"));
  });

  it("stops subsequent rounds and discards late samples when the page leaves", async () => {
    const controller = new AbortController();
    let release = () => {};
    const pending = new Promise<void>((resolve) => { release = resolve; });
    const probe = vi.fn(async (id: string) => { await pending; return result(id); });
    const sample = vi.fn();
    const finished = vi.fn();
    const task = runSpeedTestSeries({ siteIds: ["one", "two"], signal: controller.signal, probe, onSample: sample, onSiteFinished: finished });
    expect(probe).toHaveBeenCalledTimes(2);
    controller.abort();
    release();
    await task;
    expect(probe).toHaveBeenCalledTimes(2);
    expect(sample).not.toHaveBeenCalled();
    expect(finished).not.toHaveBeenCalled();
  });

  it("does not start an already canceled series", async () => {
    const controller = new AbortController();
    controller.abort();
    const probe = vi.fn(async (id: string) => result(id));
    await runSpeedTestSeries({ siteIds: ["one"], signal: controller.signal, probe, onSample: vi.fn(), onSiteFinished: vi.fn() });
    expect(probe).not.toHaveBeenCalled();
  });

  it("waits for an old component's in-flight request before restarting the same site", async () => {
    const controller = new AbortController();
    let release = () => {};
    const pending = new Promise<void>((resolve) => { release = resolve; });
    const oldProbe = vi.fn(async (id: string) => { await pending; return result(id); });
    const oldSample = vi.fn();
    const old = runSpeedTestSeries({ siteIds: ["reopen"], signal: controller.signal, probe: oldProbe, onSample: oldSample, onSiteFinished: vi.fn() });
    controller.abort();
    const probe = vi.fn(async (id: string) => result(id));
    const next = runSpeedTestSeries({ siteIds: ["reopen"], signal: new AbortController().signal, probe, onSample: vi.fn(), onSiteFinished: vi.fn() });
    expect(probe).not.toHaveBeenCalled();
    release();
    await Promise.all([old, next]);
    expect(oldProbe).toHaveBeenCalledTimes(1);
    expect(oldSample).not.toHaveBeenCalled();
    expect(probe).toHaveBeenCalledTimes(8);
  });
});
