import { Terminal as ReferenceTerminal } from "@xterm/headless";
import { Terminal as TargetTerminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";

import { resizeTerminalBuffer } from "./terminal-runtime";

const VSCODE_TERMINAL_OPTIONS = {
  allowProposedApi: true,
  cols: 80,
  rows: 30,
  reflowCursorLine: false,
  scrollOnEraseInDisplay: true,
  scrollback: 5_000,
  windowsPty: { backend: "conpty" as const, buildNumber: 22_631 },
};

type BufferSnapshot = {
  baseY: number;
  viewportY: number;
  lines: Array<{ text: string; wrapped: boolean }>;
};

type TranscriptTerminal = ReferenceTerminal | TargetTerminal;

function snapshot(terminal: TranscriptTerminal): BufferSnapshot {
  const buffer = terminal.buffer.active;
  return {
    baseY: buffer.baseY,
    viewportY: buffer.viewportY,
    lines: Array.from({ length: buffer.length }, (_, index) => {
      const line = buffer.getLine(index);
      return {
        text: line?.translateToString(true) ?? "",
        wrapped: line?.isWrapped ?? false,
      };
    }),
  };
}

function write(terminal: TranscriptTerminal, data: string): Promise<void> {
  return new Promise((resolve) => terminal.write(data, resolve));
}

describe("VS Code-compatible terminal transcript", () => {
  it("preserves text, wrapping and viewport metadata without history reinjection", async () => {
    const reference = new ReferenceTerminal(VSCODE_TERMINAL_OPTIONS);
    const target = new TargetTerminal(VSCODE_TERMINAL_OPTIONS);
    let targetWriteCount = 0;
    const chunks = [
      Array.from(
        { length: 260 },
        (_, index) => `${String(index).padStart(4, "0")} ${"x".repeat(92)}`,
      ).join("\r\n"),
      "\r\u001b[2Kprogress 50%\r\u001b[2Kprogress 100%\r\n",
      "中文宽字符 😀 emoji e\u0301 combining\r\n",
      "\u001b[?2026h同步更新 A\r\n同步更新 B\u001b[?2026l",
      "\u001b[?1049halternate buffer\r\n\u001b[?1049l",
      "\u001b[2JED2 后的内容\r\n",
      "\u001b[3JED3 后的内容\r\n",
    ];

    for (const chunk of chunks.slice(0, 3)) {
      await write(reference, chunk);
      targetWriteCount += 1;
      await write(target, chunk);
      expect(snapshot(target)).toEqual(snapshot(reference));
    }

    reference.scrollLines(-20);
    target.scrollLines(-20);
    expect(snapshot(target)).toEqual(snapshot(reference));

    reference.resize(52, 40);
    target.resize(52, 40);
    expect(snapshot(target)).toEqual(snapshot(reference));
    reference.resize(120, 30);
    target.resize(120, 30);
    expect(snapshot(target)).toEqual(snapshot(reference));

    for (const chunk of chunks.slice(3)) {
      await write(reference, chunk);
      targetWriteCount += 1;
      await write(target, chunk);
      expect(snapshot(target)).toEqual(snapshot(reference));
    }

    expect(targetWriteCount).toBe(chunks.length);
    reference.dispose();
    target.dispose();
  });
});

describe("terminal width changes", () => {
  it.each([19_045, 22_631, undefined])("reflows normal scrollback without losing hard breaks (ConPTY %s)", async (buildNumber) => {
    const terminal = new TargetTerminal({
      ...VSCODE_TERMINAL_OPTIONS, cols: 16, rows: 6, reflowCursorLine: true,
      windowsPty: { backend: "conpty", ...(buildNumber === undefined ? {} : { buildNumber }) },
    });
    try {
      const first = "abcdefghijklmnop";
      const rest = "qrstuvwxyz";
      // Older ConPTY emits a physical CRLF at the right edge.
      const boundary = buildNumber === 19_045 ? "\r\n" : "";
      await write(terminal, first + boundary + rest + "\r\nhard break\r\n" + "next\r\n".repeat(12));
      expect(snapshot(terminal).lines[1]?.wrapped).toBe(true);
      resizeTerminalBuffer(terminal, 48, 6);
      const logical = [first + rest, "hard break", ...Array<string>(12).fill("next")];
      const text = () => snapshot(terminal).lines.map(line => line.text).filter(Boolean);
      expect(text()).toEqual(logical);
      resizeTerminalBuffer(terminal, 11, 6);
      expect(text().slice(0, 3)).toEqual(["abcdefghijk", "lmnopqrstuv", "wxyz"]);
      resizeTerminalBuffer(terminal, 48, 6);
      expect(text()).toEqual(logical);
      expect(terminal.options.windowsPty?.buildNumber).toBe(buildNumber);
    } finally {
      terminal.dispose();
    }
  });

  it.each([7, 8])("keeps legacy ConPTY repaints out of scrollback (%i rows)", async (rows) => {
    const terminal = new TargetTerminal({
      ...VSCODE_TERMINAL_OPTIONS, cols: 16, rows, reflowCursorLine: true,
      windowsPty: { backend: "conpty", buildNumber: 19_045 },
    });
    try {
      const lines = Array.from({ length: 42 }, (_, i) => String(i).padStart(2, "0") + "-abcdefghijklmnop");
      const narrow = lines.flatMap(line => [line.slice(0, 16), line.slice(16)]);
      await write(terminal, [...narrow, ">"].join("\r\n"));
      const text = () => snapshot(terminal).lines.map(line => line.text).join("");
      const original = lines.join("") + ">";
      expect(text()).toBe(original);
      // Legacy ConPTY repaints from home. It never pulls history back into
      // the viewport. An even height starts partway through a wrapped line.
      const tail = narrow.slice(1 - rows);
      const wide = [...(rows % 2 ? [] : [tail[0]]), ...lines.slice(-Math.floor((rows - 1) / 2))];
      for (const columns of [24, 16, 24, 16, 24, 16]) {
        resizeTerminalBuffer(terminal, columns, rows);
        const screen = [...(columns === 16 ? tail : wide), ">"];
        const paint = Array.from({ length: rows }, (_, index) => {
          const line = screen[index] ?? "";
          return line.length === columns ? line : line + "\x1b[K";
        });
        const cursor = "\x1b[" + screen.length + ";2H\x1b[?25h";
        await write(terminal, "\x1b[25l\x1b[H" + paint.join("\r\n") + cursor);
        expect(text()).toBe(original);
        expect(terminal.markers).toHaveLength(0);
        expect(terminal.options.windowsPty?.buildNumber).toBe(19_045);
      }
    } finally {
      terminal.dispose();
    }
  });

  it("does not discard text below a repositioned cursor or leak markers on the alternate screen", async () => {
    const terminal = new TargetTerminal({
      ...VSCODE_TERMINAL_OPTIONS, cols: 24, rows: 6,
      windowsPty: { backend: "conpty", buildNumber: 19_045 },
    });
    try {
      await write(terminal, "scroll\r\n".repeat(12) + "above\r\nbelow\r\n\x1b[2A");
      const before = snapshot(terminal).lines;
      resizeTerminalBuffer(terminal, 16, 6);
      expect(snapshot(terminal).lines).toEqual(before);
      await write(terminal, "\x1b[?1049hfull screen");
      resizeTerminalBuffer(terminal, 24, 6);
      expect(terminal.buffer.active.type).toBe("alternate");
      await write(terminal, "\x1b[?1049l");
      expect(snapshot(terminal).lines).toEqual(before);
      expect(terminal.markers).toHaveLength(0);
    } finally {
      terminal.dispose();
    }
  });

  it("restores the cursor line and wide cells across repeated resizes", async () => {
    const terminal = new TargetTerminal({
      ...VSCODE_TERMINAL_OPTIONS, cols: 60, reflowCursorLine: true,
      windowsPty: { backend: "conpty", buildNumber: 19_045 },
    });
    try {
      const text = "测试中文 abcd e\u0301 终端内容 0123456789";
      await write(terminal, text);
      for (const columns of [13, 20, 10, 60]) resizeTerminalBuffer(terminal, columns, 30);
      expect(snapshot(terminal).lines.filter(line => line.text)).toEqual([{ text, wrapped: false }]);
    } finally {
      terminal.dispose();
    }
  });
});
