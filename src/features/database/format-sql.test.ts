import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatSql } from "./format-sql";

class FormatterWorker {
  static current: FormatterWorker;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  onmessageerror: (() => void) | null = null;
  terminate = vi.fn();
  postMessage = vi.fn();
  constructor() { FormatterWorker.current = this; }
}
const request = { sql: "select 1", engine: "mySql" as const };

describe("SQL formatter resource ownership", () => {
  beforeEach(() => { vi.useFakeTimers(); vi.stubGlobal("Worker", FormatterWorker); });
  afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

  it("allows one worker, terminates on success, and permits the next request", async () => {
    const first = formatSql(request, new AbortController().signal);
    const worker = FormatterWorker.current;
    await expect(formatSql(request, new AbortController().signal)).rejects.toThrow("正在美化");
    expect(worker.postMessage).toHaveBeenCalledExactlyOnceWith(request);
    worker.onmessage?.({ data: { sql: "SELECT\n  1" } } as MessageEvent);
    await expect(first).resolves.toBe("SELECT\n  1");
    expect(worker.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
    const controller = new AbortController();
    const next = formatSql(request, controller.signal);
    controller.abort();
    await expect(next).rejects.toThrow("已取消");
  });

  it("ignores late messages from a cancelled worker without releasing the next worker's slot", async () => {
    const cancelled = new AbortController();
    const first = formatSql(request, cancelled.signal);
    const lateMessage = FormatterWorker.current.onmessage;
    cancelled.abort();
    await expect(first).rejects.toThrow("已取消");
    const active = new AbortController();
    const second = formatSql(request, active.signal);
    lateMessage?.({ data: { sql: "stale" } } as MessageEvent);
    await expect(formatSql(request, new AbortController().signal)).rejects.toThrow("正在美化");
    active.abort();
    await expect(second).rejects.toThrow("已取消");
  });

  it("terminates on cancellation and clears the timeout", async () => {
    const controller = new AbortController();
    const result = formatSql(request, controller.signal);
    controller.abort();
    await expect(result).rejects.toThrow("已取消");
    expect(FormatterWorker.current.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("terminates at the five-second deadline", async () => {
    const result = formatSql(request, new AbortController().signal);
    const assertion = expect(result).rejects.toThrow("超时");
    await vi.advanceTimersByTimeAsync(5_000);
    await assertion;
    expect(FormatterWorker.current.terminate).toHaveBeenCalledOnce();
  });

  it.each(["syntax", "runtime", "message"])("releases after %s errors without exposing SQL", async (failure) => {
    const result = formatSql(request, new AbortController().signal);
    if (failure === "syntax") FormatterWorker.current.onmessage?.({ data: { error: "syntax" } } as MessageEvent);
    else if (failure === "runtime") FormatterWorker.current.onerror?.();
    else FormatterWorker.current.onmessageerror?.();
    await expect(result).rejects.toThrow(failure === "syntax" ? "检查语法" : "失败");
    expect(FormatterWorker.current.terminate).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });
});
