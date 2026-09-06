import { Terminal as ReferenceTerminal } from "@xterm/headless";
import { Terminal as TargetTerminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";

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
