import { describe, expect, it } from "vitest";
import { Terminal } from "@xterm/headless";
import { findTerminalText } from "./terminal-search";

async function buffer(text: string, columns = 20) {
  const terminal = new Terminal({ cols: columns, rows: 5, scrollback: 100, allowProposedApi: true });
  await new Promise<void>((resolve) => terminal.write(text, resolve));
  return terminal;
}
describe("database terminal output search", () => {
  it("returns no match for empty input or an absent literal", async () => {
    const terminal = await buffer("SELECT 1;");
    try {
      expect(findTerminalText(terminal.buffer.active, 20, "", { row: 0, column: 0 })).toBeNull();
      expect(findTerminalText(terminal.buffer.active, 20, "missing", { row: 0, column: 0 })).toBeNull();
    } finally { terminal.dispose(); }
  });
  it("moves between repeated matches and wraps in both directions", async () => {
    const terminal = await buffer("foo bar FOO");
    try {
      const search = (column: number, backward = false) => findTerminalText(terminal.buffer.active, 20, "foo", { row: 0, column }, backward);
      expect(search(0)).toEqual({ row: 0, column: 0, length: 3 });
      expect(search(3)).toEqual({ row: 0, column: 8, length: 3 });
      expect(search(11)).toEqual({ row: 0, column: 0, length: 3 });
      expect(search(8, true)).toEqual({ row: 0, column: 0, length: 3 });
      expect(search(0, true)).toEqual({ row: 0, column: 8, length: 3 });
    } finally { terminal.dispose(); }
  });
  it("maps wide characters and emoji to terminal cells", async () => {
    const terminal = await buffer("数据库🙂 ready");
    try {
      expect(findTerminalText(terminal.buffer.active, 20, "🙂", { row: 0, column: 0 })).toEqual({ row: 0, column: 6, length: 1 });
      expect(findTerminalText(terminal.buffer.active, 20, "ready", { row: 0, column: 0 })).toEqual({ row: 0, column: 8, length: 5 });
    } finally { terminal.dispose(); }
  });
  it("keeps original offsets when Unicode case folding changes string length", async () => {
    const terminal = await buffer("İ SELECT [1]");
    try {
      expect(findTerminalText(terminal.buffer.active, 20, "select", { row: 0, column: 0 })).toEqual({ row: 0, column: 2, length: 6 });
      expect(findTerminalText(terminal.buffer.active, 20, "[1]", { row: 0, column: 0 })).toEqual({ row: 0, column: 9, length: 3 });
    } finally { terminal.dispose(); }
  });
  it("finds text across wrapped rows without joining separate output lines", async () => {
    const terminal = await buffer("12345678abcdef\r\nseparate", 10);
    try {
      expect(findTerminalText(terminal.buffer.active, 10, "8abcd", { row: 0, column: 0 })).toEqual({ row: 0, column: 7, length: 5 });
      expect(findTerminalText(terminal.buffer.active, 10, "efseparate", { row: 0, column: 0 })).toBeNull();
    } finally { terminal.dispose(); }
  });
});
