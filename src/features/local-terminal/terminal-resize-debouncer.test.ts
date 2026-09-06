import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { TerminalResizeDebouncer } from "./terminal-resize-debouncer";

function callbacks(bufferLength: number, visible: boolean) {
  return {
    isVisible: () => visible,
    getNormalBufferLength: () => bufferLength,
    resizeBoth: vi.fn<(columns: number, rows: number) => void>(),
    resizeColumns: vi.fn<(columns: number) => void>(),
    resizeRows: vi.fn<(rows: number) => void>(),
  };
}

describe("TerminalResizeDebouncer", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      setTimeout: globalThis.setTimeout.bind(globalThis),
      clearTimeout: globalThis.clearTimeout.bind(globalThis),
      requestIdleCallback: (callback: IdleRequestCallback) =>
        globalThis.setTimeout(
          () => callback({ didTimeout: false, timeRemaining: () => 50 }),
          0,
        ),
      cancelIdleCallback: (handle: number) => globalThis.clearTimeout(handle),
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("resizes both dimensions immediately for buffers below 200 lines", () => {
    const spies = callbacks(199, true);
    const debouncer = new TerminalResizeDebouncer(spies);
    debouncer.resize(120, 40, false);
    expect(spies.resizeBoth).toHaveBeenCalledWith(120, 40);
    expect(spies.resizeColumns).not.toHaveBeenCalled();
    expect(spies.resizeRows).not.toHaveBeenCalled();
  });

  it("resizes rows immediately and delays long-buffer horizontal reflow by 100 ms", () => {
    const spies = callbacks(200, true);
    const debouncer = new TerminalResizeDebouncer(spies);
    debouncer.resize(120, 40, false);
    expect(spies.resizeRows).toHaveBeenCalledWith(40);
    expect(spies.resizeColumns).not.toHaveBeenCalled();
    vi.advanceTimersByTime(99);
    expect(spies.resizeColumns).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(spies.resizeColumns).toHaveBeenCalledWith(120);
  });

  it("schedules hidden long-buffer dimensions during idle time", () => {
    const spies = callbacks(400, false);
    const debouncer = new TerminalResizeDebouncer(spies);
    debouncer.resize(132, 48, false);
    expect(spies.resizeColumns).not.toHaveBeenCalled();
    expect(spies.resizeRows).not.toHaveBeenCalled();
    vi.runAllTimers();
    expect(spies.resizeColumns).toHaveBeenCalledWith(132);
    expect(spies.resizeRows).toHaveBeenCalledWith(48);
  });

  it("flushes pending work as one resize and cancels delayed callbacks", () => {
    const spies = callbacks(400, true);
    const debouncer = new TerminalResizeDebouncer(spies);
    debouncer.resize(140, 50, false);
    debouncer.flush();
    expect(spies.resizeBoth).toHaveBeenCalledWith(140, 50);
    vi.runAllTimers();
    expect(spies.resizeColumns).not.toHaveBeenCalled();
  });
});
