import { Terminal } from "@xterm/xterm";
import { SerializeAddon } from "@xterm/addon-serialize";
import { describe, expect, it } from "vitest";

import { nativeScrollbackSequence, TerminalNormalHistory } from "./terminal-normal-history";
import { TerminalScreenHistory, terminalScreenLines } from "./terminal-screen-history";

const rows = 6;
const frame = (start: number) =>
  Array.from({ length: rows }, (_, index) => `stream-${start + index}`).join("\r\n");

async function withTerminal(
  run: (context: {
    terminal: Terminal;
    history: TerminalScreenHistory;
    recorder: TerminalNormalHistory;
    serializer: SerializeAddon;
    write: (data: string) => Promise<void>;
  }) => Promise<void>,
) {
  // Only tests enable proposed APIs to inspect marker disposal.
  const terminal = new Terminal({ cols: 40, rows, scrollback: 100, allowProposedApi: true });
  const serializer = new SerializeAddon();
  terminal.loadAddon(serializer);
  const history = new TerminalScreenHistory(100, 4_000);
  const recorder = new TerminalNormalHistory(
    terminal,
    history,
    (line) => serializer.serialize({ range: { start: line, end: line }, excludeModes: true }),
  );
  try {
    await run({ terminal, history, recorder, serializer, write: (data) => new Promise<void>((resolve) => {
      terminal.write(data, () => {
        // onWriteParsed is xterm's end-of-batch notification, after write callbacks.
        queueMicrotask(resolve);
      });
    }) });
  } finally {
    recorder.dispose();
    terminal.dispose();
  }
}

describe("实际 xterm 输出监听中的重绘历史", () => {
  it.each(["\u001b[H", "\u001b[2J\u001b[3J\u001b[H", "\u001b[H\u001b[0J"])(
    "保留光标重绘和清屏重绘覆盖的长文本（%j）",
    async (prefix) => withTerminal(async ({ terminal, history, recorder, write }) => {
      for (let start = 0; start < 50; start += 1) await write(prefix + frame(start));
      expect(terminal.buffer.active.baseY).toBe(0);
      expect(recorder.hasRedrawHistory).toBe(true);
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines).toEqual(frame(0).split("\r\n"));
      expect(history.window(rows, 0).lines).toEqual(frame(49).split("\r\n"));
      expect(history.window(rows, 0).totalLines).toBe(55);
    }),
  );

  it("一次 IPC 合并多帧仍在重绘边界保存正文，而不是只采样最后一屏", async () => {
    await withTerminal(async ({ history, write }) => {
      await write(Array.from({ length: 50 }, (_, start) => "\u001b[H" + frame(start)).join(""));
      expect(history.window(rows, 0).totalLines).toBe(55);
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines[0]).toBe("stream-0");
    });
  });

  it("正文上移与动态状态栏同时重绘仍能保留正文，不把状态栏混入历史", async () => {
    await withTerminal(async ({ history, write }) => {
      for (let start = 0; start < 30; start += 1) {
        await write("\u001b[H" + ["agent", ...Array.from({ length: 4 }, (_, i) => `line-${start + i}`),
          `working-${start}`].join("\r\n"));
      }
      expect(history.window(rows, 0).lines).toEqual(["line-29", "line-30", "line-31", "line-32"]);
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines).toEqual(["line-0", "line-1", "line-2", "line-3"]);
    });
  });

  it("捕获行写入同一个 xterm 原生 scrollback，并恢复样式、光标和终端模式", async () => {
    await withTerminal(async ({ terminal, history, recorder, serializer, write }) => {
      const styledFrame = (start: number) => Array.from({ length: rows }, (_, index) =>
        `\u001b[${index === 0 ? "1;36" : index === 1 ? "3;33" : "4;32"}m` +
        `styled-${start + index}\u001b[0m`
      ).join("\r\n");
      await write("\u001b[?2004h\u001b[H" + styledFrame(0));
      await write("\u001b[H" + styledFrame(3));
      const update = recorder.takeNativeHistoryUpdate();
      expect(update.replace).toBe(false);
      expect(update.lines.join("")).toMatch(/\u001b\[(?:1;36|36;1)m/);
      expect(update.lines.join("")).toMatch(/\u001b\[(?:3;33|33;3)m/);
      expect(update.lines.join("")).toMatch(/\u001b\[(?:4;32|32;4)m/);

      const liveState = serializer.serialize({ scrollback: 0, excludeAltBuffer: true });
      const cursor = [terminal.buffer.active.cursorX, terminal.buffer.active.cursorY];
      recorder.suspend();
      try {
        await write(nativeScrollbackSequence(update.lines, rows, liveState, update.replace));
      } finally {
        recorder.resumeAfterNativeAppend();
      }
      expect(terminal.buffer.active.baseY).toBe(3);
      expect(terminal.buffer.active.getLine(0)?.getCell(0)?.isBold()).toBeTruthy();
      expect(terminal.buffer.active.getLine(0)?.getCell(0)?.getFgColor()).toBe(6);
      expect(terminal.buffer.active.getLine(1)?.getCell(0)?.isItalic()).toBeTruthy();
      expect(terminal.buffer.active.getLine(2)?.getCell(0)?.isUnderline()).toBeTruthy();
      expect(terminal.buffer.active.getLine(3)?.translateToString(true)).toBe("styled-3");
      expect([terminal.buffer.active.cursorX, terminal.buffer.active.cursorY]).toEqual(cursor);
      expect(terminal.modes.bracketedPasteMode).toBe(true);
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines[0]).toBe("styled-0");
    });
  });

  it("清屏序列和正文跨 IPC 分块不会把中间的空屏当成新正文", async () => {
    await withTerminal(async ({ history, write }) => {
      await write(frame(0));
      for (const part of ["\u001b[2", "J", "\u001b[3J", "\u001b[H", frame(1)]) await write(part);
      expect(history.window(rows, 1).lines).toEqual(frame(0).split("\r\n"));
    });
  });

  it("正文在半屏处断开 IPC 分块时不提交新旧内容混合的半帧", async () => {
    await withTerminal(async ({ history, write }) => {
      await write(frame(0));
      for (let start = 1; start < 10; start += 1) {
        const lines = frame(start).split("\r\n");
        await write("\u001b[H" + lines.slice(0, 3).join("\r\n") + "\r\n");
        await write(lines.slice(3).join("\r\n"));
      }
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines).toEqual(frame(0).split("\r\n"));
      expect(history.window(rows, 0).totalLines).toBe(15);
    });
  });

  it("清屏后重放完整回答不会把每一版流式文本重复堆入历史", async () => {
    await withTerminal(async ({ history, recorder, write }) => {
      for (let count = 20; count <= 25; count += 1) {
        await write("\u001b[2J\u001b[3J\u001b[H" +
          Array.from({ length: count }, (_, index) => `stream-${index}`).join("\r\n"));
      }
      expect(history.window(rows, 0).totalLines).toBe(25);
      expect(history.window(rows, Number.MAX_SAFE_INTEGER).lines[0]).toBe("stream-0");
      const update = recorder.takeNativeHistoryUpdate();
      expect(update.replace).toBe(true);
      expect(update.lines).toHaveLength(19);
    });
  });

  it("普通输出沿用原生滚动且采集读取实时屏幕，不读取用户上滚的位置", async () => {
    await withTerminal(async ({ terminal, recorder, history, write }) => {
      await write(Array.from({ length: 20 }, (_, index) => `plain-${index}\r\n`).join(""));
      terminal.scrollLines(-5);
      const viewport = terminal.buffer.active.viewportY;
      await write("next\r\n");
      expect(terminal.buffer.active.viewportY).toBe(viewport);
      expect(recorder.hasRedrawHistory).toBe(false);
      expect(recorder.takeNativeHistoryUpdate()).toEqual({ lines: [], replace: false });
      expect(history.window(rows, 0).lines).toEqual(terminalScreenLines(terminal.buffer.active, rows));
      expect(history.window(rows, 0).lines).toContain("next");
    });
  });

  it("独立的显式清除历史命令仍会清除记录", async () => {
    await withTerminal(async ({ recorder, history, write }) => {
      await write("\u001b[H" + frame(0) + "\u001b[H" + frame(1));
      expect(recorder.hasRedrawHistory).toBe(true);
      await write("\u001b[3J");
      expect(history.hasScrollableHistory(rows)).toBe(false);
      expect(recorder.hasRedrawHistory).toBe(false);
    });
  });

  it("长输出超过原生缓冲上限后仍保留有界历史，销毁后不再监听输出", async () => {
    await withTerminal(async ({ terminal, recorder, history, write }) => {
      await write(Array.from({ length: 220 }, (_, index) => `plain-${index}\r\n`).join(""));
      expect(history.window(rows, 0).totalLines).toBe(106);
      const before = history.window(rows, 5);
      recorder.dispose();
      expect(terminal.markers).toHaveLength(0);
      await write("more\r\n");
      expect(history.window(rows, 5)).toEqual(before);
    });
  });
});
