import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { convertSpreadsheet } from "./spreadsheet-transfer";

class TestWorker {
  static instance: TestWorker;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  onmessageerror: (() => void) | null = null;
  terminate = vi.fn();
  postMessage = vi.fn();
  constructor() { TestWorker.instance = this; }
}
const task = { type: "import" as const, name: "sample.csv", bytes: new Uint8Array([65]) };
beforeEach(() => { vi.useFakeTimers(); vi.stubGlobal("Worker", TestWorker); });
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });
describe("spreadsheet conversion lifecycle", () => {
  it("allows one worker and releases it on success", async () => {
    const signal = new AbortController().signal;
    const pending = convertSpreadsheet(task, signal);
    await expect(convertSpreadsheet(task, signal)).rejects.toThrow("正在转换");
    TestWorker.instance.onmessage?.({ data: { type: "import", content: "{}" } });
    await expect(pending).resolves.toEqual({ type: "import", content: "{}" });
    expect(TestWorker.instance.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });
  it("terminates on page cancellation", async () => {
    const owner = new AbortController();
    const pending = convertSpreadsheet(task, owner.signal);
    owner.abort();
    await expect(pending).rejects.toThrow("取消");
    expect(TestWorker.instance.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });
  it("terminates at the time budget", async () => {
    const pending = convertSpreadsheet(task, new AbortController().signal);
    const result = expect(pending).rejects.toThrow("30 秒");
    await vi.advanceTimersByTimeAsync(30_000);
    await result;
    expect(TestWorker.instance.terminate).toHaveBeenCalledOnce();
  });
  it("terminates on parser failure", async () => {
    const pending = convertSpreadsheet(task, new AbortController().signal);
    TestWorker.instance.onmessage?.({ data: { type: "error", message: "损坏的文件" } });
    await expect(pending).rejects.toThrow("损坏");
    expect(TestWorker.instance.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });
});
