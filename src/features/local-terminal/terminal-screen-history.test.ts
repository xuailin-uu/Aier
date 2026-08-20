import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";

import { TerminalScreenHistory, terminalScreenLines } from "./terminal-screen-history";

describe("备用屏幕的有界屏幕历史", () => {
  it("从固定页眉和页脚之间识别向上滚出的正文", () => {
    const history = new TerminalScreenHistory();

    expect(history.capture(["agent", "A", "B", "C", "D", "status"])).toBe(0);
    expect(history.capture(["agent", "B", "C", "D", "E", "status"])).toBe(1);
    expect(history.capture(["agent", "C", "D", "E", "F", "status"])).toBe(1);

    expect(history.window(6, 0)).toMatchObject({
      lines: ["C", "D", "E", "F"],
      maxOffset: 2,
      offset: 0,
      totalLines: 6,
    });
    expect(history.window(6, 2).lines).toEqual(["A", "B", "C", "D"]);
  });

  it("原地刷新或只有空白行时不伪造历史", () => {
    const history = new TerminalScreenHistory();

    history.capture(["agent", "working 1", "", "", "status"]);
    expect(history.capture(["agent", "working 2", "", "", "status"])).toBe(0);
    expect(history.hasScrollableHistory(3)).toBe(false);
  });

  it("相同或重复文本的局部刷新不会被猜成滚屏", () => {
    const history = new TerminalScreenHistory();
    const repeated = ["header", "same", "same", "same", "same", "status-1"];

    history.capture(repeated);
    expect(history.capture(repeated)).toBe(0);
    expect(history.capture([...repeated.slice(0, -1), "status-2"])).toBe(0);
    expect(history.hasScrollableHistory(repeated.length)).toBe(false);

    const periodicHistory = new TerminalScreenHistory();
    periodicHistory.capture(["header", "A", "B", "A", "B", "status-1"]);
    expect(
      periodicHistory.capture(["header", "A", "B", "A", "B", "status-2"]),
    ).toBe(0);
    expect(periodicHistory.hasScrollableHistory(6)).toBe(false);
  });

  it("同时遵守行数和字符数硬上限", () => {
    const lineBoundedHistory = new TerminalScreenHistory(3, 100);

    lineBoundedHistory.capture(["A", "B", "C"]);
    lineBoundedHistory.capture(["B", "C", "D"]);
    lineBoundedHistory.capture(["C", "D", "E"]);
    lineBoundedHistory.capture(["D", "E", "F"]);
    lineBoundedHistory.capture(["E", "F", "G"]);

    const lineBoundedView = lineBoundedHistory.window(3, Number.MAX_SAFE_INTEGER);
    expect(lineBoundedView.totalLines).toBe(6);
    expect(lineBoundedView.lines).toEqual(["B", "C", "D"]);

    const characterBoundedHistory = new TerminalScreenHistory(10, 8);
    characterBoundedHistory.capture(["aaaa", "bbbb", "cccc"]);
    characterBoundedHistory.capture(["bbbb", "cccc", "dddd"]);
    characterBoundedHistory.capture(["cccc", "dddd", "eeee"]);

    const characterBoundedView = characterBoundedHistory.window(3, Number.MAX_SAFE_INTEGER);
    expect(characterBoundedView.totalLines).toBe(4);
    expect(characterBoundedView.lines).toEqual(["bbbb", "cccc", "dddd"]);
  });

  it("xterm 的 alternate buffer 本身没有 scrollback，但连续屏幕帧仍可形成历史", async () => {
    const terminal = new Terminal({ cols: 20, rows: 5, scrollback: 100 });
    const history = new TerminalScreenHistory();
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });

    try {
      await write("\u001b[?1049h");
      history.capture(terminalScreenLines(terminal.buffer.active, terminal.rows));
      for (let index = 0; index < 12; index += 1) {
        await write(`line-${index}\r\n`);
        history.capture(terminalScreenLines(terminal.buffer.active, terminal.rows));
      }

      expect(terminal.buffer.active.type).toBe("alternate");
      expect(terminal.buffer.active.baseY).toBe(0);
      expect(history.hasScrollableHistory(terminal.rows)).toBe(true);
      expect(history.window(terminal.rows, Number.MAX_SAFE_INTEGER).lines).toContain("line-0");
    } finally {
      terminal.dispose();
    }
  });

  it("同一个 write 内滚过整屏时通过 xterm 的真实 scroll 信号保留旧行", async () => {
    const terminal = new Terminal({ cols: 20, rows: 5, scrollback: 100 });
    const history = new TerminalScreenHistory();
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });

    try {
      await write("\u001b[?1049h");
      history.capture(terminalScreenLines(terminal.buffer.active, terminal.rows));
      history.setScrollRegion(0, terminal.rows, terminal.rows);
      let warmupLineFeeds = 0;
      let confirmedScrollSeen = false;
      const lineFeedDisposable = terminal.onLineFeed(() => {
        if (confirmedScrollSeen || warmupLineFeeds >= terminal.rows) return;
        warmupLineFeeds += 1;
        history.observeLineFeed(terminal.buffer.active, terminal.rows);
      });
      const scrollDisposable = terminal.onScroll(() => {
        const appendedLines = history.captureConfirmedScroll(terminal.buffer.active, terminal.rows);
        if (appendedLines > 0) confirmedScrollSeen = true;
      });

      await write(Array.from({ length: 200 }, (_, index) => `line-${index}\r\n`).join(""));
      history.synchronize(terminalScreenLines(terminal.buffer.active, terminal.rows));
      lineFeedDisposable.dispose();
      scrollDisposable.dispose();

      expect(terminal.buffer.active.baseY).toBe(0);
      expect(history.hasConfirmedScrollRegion).toBe(true);
      expect(history.hasScrollableHistory(terminal.rows)).toBe(true);
      expect(history.window(terminal.rows, Number.MAX_SAFE_INTEGER).lines).toContain("line-0");
    } finally {
      terminal.dispose();
    }
  });

  it("空屏上的显式滚动不会阻止随后同批长输出的首行捕获", async () => {
    const terminal = new Terminal({ cols: 20, rows: 5, scrollback: 100 });
    const history = new TerminalScreenHistory();
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });

    try {
      await write("\u001b[?1049h");
      history.capture(terminalScreenLines(terminal.buffer.active, terminal.rows));
      history.setScrollRegion(0, terminal.rows, terminal.rows);
      let warmupLineFeeds = 0;
      let confirmedScrollSeen = false;
      const lineFeedDisposable = terminal.onLineFeed(() => {
        if (confirmedScrollSeen || warmupLineFeeds >= terminal.rows) return;
        warmupLineFeeds += 1;
        history.observeLineFeed(terminal.buffer.active, terminal.rows);
      });
      const scrollDisposable = terminal.onScroll(() => {
        const appendedLines = history.captureConfirmedScroll(terminal.buffer.active, terminal.rows);
        if (appendedLines > 0) confirmedScrollSeen = true;
      });
      const explicitScrollDisposable = terminal.parser.registerCsiHandler(
        { final: "S" },
        (parameters) => {
          const parameter = parameters[0];
          const lineCount = typeof parameter === "number" && parameter > 0 ? parameter : 1;
          const appendedLines = history.captureExplicitScroll(
            terminal.buffer.active,
            terminal.rows,
            lineCount,
          );
          if (appendedLines > 0) confirmedScrollSeen = true;
          return false;
        },
      );

      await write(
        "\u001b[1S" +
          Array.from({ length: 200 }, (_, index) => `line-${index}\r\n`).join(""),
      );
      history.synchronize(terminalScreenLines(terminal.buffer.active, terminal.rows));
      lineFeedDisposable.dispose();
      scrollDisposable.dispose();
      explicitScrollDisposable.dispose();

      expect(history.window(terminal.rows, Number.MAX_SAFE_INTEGER).lines).toEqual([
        "line-0",
        "line-1",
        "line-2",
        "line-3",
        "line-4",
      ]);
    } finally {
      terminal.dispose();
    }
  });

  it("正文真实滚动与状态栏同帧更新时优先采用 scroll 强证据", async () => {
    const terminal = new Terminal({ cols: 20, rows: 6, scrollback: 100 });
    const history = new TerminalScreenHistory();
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });

    try {
      const regionDisposable = terminal.parser.registerCsiHandler(
        { final: "r" },
        (parameters) => {
          const first = parameters[0];
          const second = parameters[1];
          const top = (typeof first === "number" && first > 0 ? first : 1) - 1;
          const bottom =
            typeof second === "number" && second > 0 ? second : terminal.rows;
          history.setScrollRegion(top, bottom, terminal.rows);
          return false;
        },
      );
      await write(
        "\u001b[?1049h\u001b[2;5r\u001b[1;1Hheader" +
          "\u001b[2;1HA\u001b[3;1HB\u001b[4;1HC\u001b[5;1HD" +
          "\u001b[6;1Hstatus-1\u001b[5;2H",
      );
      const initial = terminalScreenLines(terminal.buffer.active, terminal.rows);
      history.capture(initial);
      let appendedLines = 0;
      const scrollDisposable = terminal.parser.registerCsiHandler(
        { final: "S" },
        (parameters) => {
          const first = parameters[0];
          const lineCount = typeof first === "number" && first > 0 ? first : 1;
          appendedLines += history.captureExplicitScroll(
            terminal.buffer.active,
            terminal.rows,
            lineCount,
          );
          return false;
        },
      );

      await write("\u001b[2S\u001b[4;1HE\u001b[5;1HF\u001b[6;1Hstatus-2");
      history.synchronize(terminalScreenLines(terminal.buffer.active, terminal.rows));
      regionDisposable.dispose();
      scrollDisposable.dispose();

      expect(appendedLines).toBe(2);
      expect(history.window(4, 0).lines).toEqual(["C", "D", "E", "F"]);
      expect(history.window(4, 2).lines).toEqual(["A", "B", "C", "D"]);
    } finally {
      terminal.dispose();
    }
  });

  it("无效的 DECSTBM 不覆盖此前有效的滚动区域", async () => {
    const terminal = new Terminal({ cols: 20, rows: 8, scrollback: 100 });
    const history = new TerminalScreenHistory();
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });
    const csiParameter = (value: number | number[] | undefined, fallback: number) => {
      const parameter = Array.isArray(value) ? value[0] : value;
      return typeof parameter === "number" && parameter > 0 ? parameter : fallback;
    };

    try {
      const regionDisposable = terminal.parser.registerCsiHandler(
        { final: "r" },
        (parameters) => {
          const top = csiParameter(parameters[0], 1);
          const bottom = Math.min(csiParameter(parameters[1], terminal.rows), terminal.rows);
          if (bottom > top) history.setScrollRegion(top - 1, bottom, terminal.rows);
          return false;
        },
      );
      const scrollDisposable = terminal.parser.registerCsiHandler(
        { final: "S" },
        (parameters) => {
          history.captureExplicitScroll(
            terminal.buffer.active,
            terminal.rows,
            csiParameter(parameters[0], 1),
          );
          return false;
        },
      );
      await write(
        "\u001b[?1049h\u001b[2;7r" +
          "\u001b[1;1HHEAD\u001b[2;1HA\u001b[3;1HB\u001b[4;1HC" +
          "\u001b[5;1HD\u001b[6;1HE\u001b[7;1HF\u001b[8;1HTAIL" +
          "\u001b[7;2r\u001b[8;9r\u001b[2S",
      );
      history.synchronize(terminalScreenLines(terminal.buffer.active, terminal.rows));
      regionDisposable.dispose();
      scrollDisposable.dispose();

      expect(history.window(2, Number.MAX_SAFE_INTEGER).lines).toEqual(["A", "B"]);
    } finally {
      terminal.dispose();
    }
  });
});
