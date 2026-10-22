import { afterEach, describe, expect, it, vi } from "vitest";
import { startTableRefresh } from "./table-refresh";
afterEach(() => { vi.useRealTimers(); });
describe("table auto refresh lifecycle", () => {
  it("does not overlap slow requests or catch up missed intervals", async () => {
    vi.useFakeTimers(); let resolve!: (value: boolean) => void;
    const refresh = vi.fn().mockImplementationOnce(() => new Promise<boolean>((done) => { resolve = done; })).mockResolvedValue(true);
    const dispose = startTableRefresh(5, refresh, vi.fn());
    await vi.advanceTimersByTimeAsync(5000); expect(refresh).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(60000); expect(refresh).toHaveBeenCalledTimes(1);
    resolve(true); await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(4999); expect(refresh).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1); expect(refresh).toHaveBeenCalledTimes(2);
    dispose(); expect(vi.getTimerCount()).toBe(0);
  });
  it("does not reschedule after unmount while a refresh finishes", async () => {
    vi.useFakeTimers(); let resolve!: (value: boolean) => void;
    const refresh = vi.fn(() => new Promise<boolean>((done) => { resolve = done; }));
    const dispose = startTableRefresh(5, refresh, vi.fn());
    await vi.advanceTimersByTimeAsync(5000); dispose(); resolve(true);
    await vi.advanceTimersByTimeAsync(60000); expect(refresh).toHaveBeenCalledTimes(1); expect(vi.getTimerCount()).toBe(0);
  });
  it("stops after a failed read instead of retrying automatically", async () => {
    vi.useFakeTimers(); const refresh = vi.fn().mockResolvedValue(false);
    startTableRefresh(5, refresh, vi.fn());
    await vi.advanceTimersByTimeAsync(60000); expect(refresh).toHaveBeenCalledTimes(1); expect(vi.getTimerCount()).toBe(0);
  });
  it("reports unexpected failures once and leaves no timer", async () => {
    vi.useFakeTimers(); const error = new Error("read failed"); const report = vi.fn();
    startTableRefresh(5, vi.fn().mockRejectedValue(error), report);
    await vi.advanceTimersByTimeAsync(60000); expect(report).toHaveBeenCalledExactlyOnceWith(error); expect(vi.getTimerCount()).toBe(0);
  });
  it("does not create timers for disabled or unsupported intervals", () => {
    vi.useFakeTimers(); for (const seconds of [0, 1, -1, 3600]) startTableRefresh(seconds, vi.fn(), vi.fn())();
    expect(vi.getTimerCount()).toBe(0);
  });
});
