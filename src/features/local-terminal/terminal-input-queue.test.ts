import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AppCommandError } from "./ipc";
import { TerminalInputQueue } from "./terminal-input-queue";

function fixture() {
  const calls: [kind: "input" | "resize", sessionId: string, value: string | number][] = [];
  const write = vi.fn(async (sessionId: string, data: string) => {
    calls.push(["input", sessionId, data]);
  });
  const resize = vi.fn(async (sessionId: string, grid: { columns: number; rows: number }) => {
    calls.push(["resize", sessionId, grid.columns]);
  });
  const onInputOverflow = vi.fn();
  const onClosed = vi.fn();
  const onError = vi.fn();
  const queue = new TerminalInputQueue({ write, resize, onInputOverflow, onClosed, onError });

  return {
    queue, calls, write, resize, onInputOverflow, onClosed, onError,
    resizeTo: (columns: number) => queue.resize({ columns, rows: 24 }),
  };
}

function hostError(code: string) {
  return new AppCommandError({ code, message: "fixture error", requestId: "test", retryable: false, field: null });
}

describe("terminal input and resize queue", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sends early input and startup size changes in order after the session opens", async () => {
    const { queue, calls, resizeTo } = fixture();

    queue.write("a");
    resizeTo(81);
    resizeTo(82);
    queue.write("b");
    resizeTo(90);
    queue.write("c");
    await vi.runAllTimersAsync();
    expect(calls).toEqual([]);

    queue.connect("session");
    await vi.runAllTimersAsync();
    expect(calls).toEqual([
      ["input", "session", "a"],
      ["resize", "session", 82],
      ["input", "session", "b"],
      ["resize", "session", 90],
      ["input", "session", "c"],
    ]);
  });

  it("waits for an in-flight resize before sending later input", async () => {
    const { queue, calls, resizeTo, resize } = fixture();
    let applySize!: () => void;
    resize.mockImplementationOnce((sessionId, grid) => {
      calls.push(["resize", sessionId, grid.columns]);
      return new Promise((resolve) => { applySize = resolve; });
    });

    queue.connect("session");
    resizeTo(81);
    queue.write("a");
    resizeTo(82);
    resizeTo(83);
    queue.write("b");
    expect(calls).toEqual([["resize", "session", 81]]);

    applySize();
    await vi.runAllTimersAsync();
    expect(calls).toEqual([
      ["resize", "session", 81],
      ["input", "session", "a"],
      ["resize", "session", 83],
      ["input", "session", "b"],
    ]);
  });

  it("retries a transient size error once without letting input overtake it", async () => {
    const { queue, calls, resizeTo, resize, onError } = fixture();
    resize.mockRejectedValueOnce(hostError("terminal.resize_failed"));

    queue.connect("session");
    resizeTo(81);
    queue.write("a");
    resizeTo(82);
    await vi.advanceTimersByTimeAsync(99);
    expect(calls).toEqual([]);

    await vi.advanceTimersByTimeAsync(1);
    expect(resize.mock.calls.map(([, grid]) => grid.columns)).toEqual([81, 81, 82]);
    expect(calls).toEqual([
      ["resize", "session", 81],
      ["input", "session", "a"],
      ["resize", "session", 82],
    ]);
    expect(onError).not.toHaveBeenCalled();
  });

  it("replaces a waiting retry with an adjacent newer resize", async () => {
    const { queue, calls, resizeTo, resize } = fixture();
    resize.mockRejectedValueOnce(hostError("terminal.resize_failed"));

    queue.connect("session");
    resizeTo(81);
    await vi.advanceTimersByTimeAsync(1);
    resizeTo(82);
    await vi.runAllTimersAsync();

    expect(calls).toEqual([["resize", "session", 82]]);
    expect(resize).toHaveBeenCalledTimes(2);
  });

  it("reports persistent resize failure once and continues sending later input", async () => {
    const { queue, calls, resizeTo, resize, onError } = fixture();
    const error = hostError("terminal.resize_failed");
    resize.mockRejectedValueOnce(error).mockRejectedValueOnce(error);

    queue.connect("session");
    resizeTo(81);
    queue.write("a");
    await vi.runAllTimersAsync();

    expect(resize).toHaveBeenCalledTimes(2);
    expect(onError).toHaveBeenCalledExactlyOnceWith("resize", error);
    expect(calls).toEqual([["input", "session", "a"]]);
  });

  it("keeps Unicode intact across writes and rejects over-capacity input as a whole", async () => {
    const { queue, write, onInputOverflow } = fixture();
    const text = "a".repeat(4095) + "😀中";
    queue.write(text);
    queue.write("b".repeat(16 * 1024));
    queue.write("c".repeat(16 * 1024));
    expect(onInputOverflow).toHaveBeenCalledTimes(1);

    queue.connect("session");
    await vi.runAllTimersAsync();
    expect(write.mock.calls.map(([, data]) => data)).toEqual(["a".repeat(4095), "😀中"]);

    queue.write("d");
    await vi.runAllTimersAsync();
    expect(write).toHaveBeenLastCalledWith("session", "d");
  });

  it("does not retry a failed input or send the rest of that paste", async () => {
    const { queue, calls, write, resizeTo, onError } = fixture();
    const error = hostError("terminal.writer_failed");
    write.mockRejectedValueOnce(error);

    queue.connect("session");
    queue.write("a".repeat(8192));
    resizeTo(81);
    await vi.runAllTimersAsync();
    expect(onError).toHaveBeenCalledExactlyOnceWith("input", error);
    expect(write).toHaveBeenCalledTimes(1);
    expect(calls).toEqual([["resize", "session", 81]]);
  });

  it("drops pending requests when the host reports that the session is gone", async () => {
    const { queue, calls, write, resizeTo, onClosed, onError } = fixture();
    write.mockRejectedValueOnce(hostError("terminal.not_found"));
    queue.connect("session");
    queue.write("a");
    resizeTo(81);
    await vi.runAllTimersAsync();

    expect(calls).toEqual([]);
    expect(write).toHaveBeenCalledTimes(1);
    expect(onClosed).toHaveBeenCalledTimes(1);
    expect(onError).not.toHaveBeenCalled();
  });

  it("ignores an in-flight failure from a disposed session", async () => {
    const { queue, write, resizeTo, resize, onError } = fixture();
    let failWrite!: (error: Error) => void;
    write.mockImplementationOnce(() => new Promise((_resolve, reject) => { failWrite = reject; }));

    queue.connect("old");
    queue.write("a");
    resizeTo(81);
    expect(write).toHaveBeenCalledTimes(1);

    queue.dispose();
    failWrite(hostError("terminal.writer_failed"));
    await vi.runAllTimersAsync();

    expect(resize).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("can pause while closing and discards work permanently when disposed", async () => {
    const { queue, calls, resizeTo } = fixture();

    queue.connect("old");
    queue.write("a");
    queue.setPaused(true);
    queue.write("during close");
    resizeTo(81);
    await vi.runAllTimersAsync();
    expect(calls).toEqual([]);

    queue.setPaused(false);
    await vi.runAllTimersAsync();
    expect(calls).toEqual([["input", "old", "a"], ["resize", "old", 81]]);

    queue.write("b");
    queue.dispose();
    queue.connect("new");
    await vi.runAllTimersAsync();
    expect(calls).toHaveLength(2);
  });
});
