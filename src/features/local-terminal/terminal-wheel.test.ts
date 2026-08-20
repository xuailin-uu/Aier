import { describe, expect, it } from "vitest";
import { Terminal } from "@xterm/xterm";

import { shouldHandleTerminalHistoryWheel, terminalHistoryScrollLines } from "./terminal-wheel";

const normalBuffer = {
  bufferType: "normal" as const,
  baseY: 120,
  viewportY: 120,
  rows: 30,
  deltaMode: 1,
  pixelLineHeight: 16,
};

describe("终端历史滚轮策略", () => {
  it("备用屏实时模式只响应 Shift 上滚，进入捕获后再接管普通滚轮", () => {
    const alternate = {
      bufferType: "alternate" as const,
      deltaY: -3,
      historyOpen: false,
      mouseTracking: true,
      scrolledBack: false,
      shiftKey: false,
    };
    expect(shouldHandleTerminalHistoryWheel(alternate)).toBe(false);
    expect(shouldHandleTerminalHistoryWheel({ ...alternate, shiftKey: true })).toBe(true);
    expect(
      shouldHandleTerminalHistoryWheel({ ...alternate, shiftKey: true, deltaY: 3 }),
    ).toBe(false);
    expect(shouldHandleTerminalHistoryWheel({ ...alternate, historyOpen: true })).toBe(true);
  });

  it("normal buffer 的鼠标应用需 Shift 进入历史，离底后可直接滚动", () => {
    const trackedNormal = {
      bufferType: "normal" as const,
      deltaY: -3,
      historyOpen: false,
      mouseTracking: true,
      scrolledBack: false,
      shiftKey: false,
    };
    expect(shouldHandleTerminalHistoryWheel(trackedNormal)).toBe(false);
    expect(shouldHandleTerminalHistoryWheel({ ...trackedNormal, shiftKey: true })).toBe(true);
    expect(shouldHandleTerminalHistoryWheel({ ...trackedNormal, scrolledBack: true })).toBe(true);
    expect(shouldHandleTerminalHistoryWheel({ ...trackedNormal, mouseTracking: false })).toBe(true);
  });

  it("在底部向上滚动时进入历史缓冲", () => {
    expect(terminalHistoryScrollLines({ ...normalBuffer, deltaY: -3 }).lines).toBe(-3);
  });

  it("在底部向下滚动时不抢占 TUI 输入", () => {
    expect(terminalHistoryScrollLines({ ...normalBuffer, deltaY: 3 }).lines).toBeNull();
  });

  it("离开底部后允许向下浏览并限制单次行数", () => {
    expect(
      terminalHistoryScrollLines({
        ...normalBuffer,
        viewportY: 20,
        deltaY: 4,
        deltaMode: 2,
      }).lines,
    ).toBe(30);
  });

  it("备用屏幕或没有历史时不接管滚轮", () => {
    expect(
      terminalHistoryScrollLines({ ...normalBuffer, bufferType: "alternate", deltaY: -3 }).lines,
    ).toBeNull();
    expect(terminalHistoryScrollLines({ ...normalBuffer, baseY: 0, deltaY: -3 }).lines).toBeNull();
  });

  it("累积触控板的微小像素增量而不是每次至少滚动一行", () => {
    let pixelRemainder = 0;
    for (let index = 0; index < 3; index += 1) {
      const decision = terminalHistoryScrollLines(
        { ...normalBuffer, deltaY: -10, deltaMode: 0, pixelLineHeight: 10 },
        pixelRemainder,
      );
      expect(decision.lines).toBe(0);
      pixelRemainder = decision.pixelRemainder;
    }
    const decision = terminalHistoryScrollLines(
      { ...normalBuffer, deltaY: -10, deltaMode: 0, pixelLineHeight: 10 },
      pixelRemainder,
    );
    expect(decision.lines).toBe(-1);
  });

  it("零增量交还给 xterm", () => {
    expect(terminalHistoryScrollLines({ ...normalBuffer, deltaY: 0 }).lines).toBeNull();
  });

  it("滚离底部后，后续分块输出不会把 normal buffer 视口拉回底部", async () => {
    const terminal = new Terminal({ cols: 20, rows: 5, scrollback: 100 });
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });

    try {
      await write(Array.from({ length: 20 }, (_, index) => `line-${index}\r\n`).join(""));
      expect(terminal.buffer.active.type).toBe("normal");
      expect(terminal.buffer.active.baseY).toBeGreaterThan(0);
      terminal.scrollLines(-3);
      const pinnedViewport = terminal.buffer.active.viewportY;

      await write("next-1\r\nnext-2\r\n");

      expect(terminal.buffer.active.viewportY).toBe(pinnedViewport);
      expect(terminal.buffer.active.viewportY).toBeLessThan(terminal.buffer.active.baseY);
    } finally {
      terminal.dispose();
    }
  });
});
