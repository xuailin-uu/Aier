import type { IDisposable, IMarker, Terminal } from "@xterm/xterm";

import { TerminalScreenHistory, terminalScreenLines } from "./terminal-screen-history";

export function nativeScrollbackSequence(
  lines: readonly string[],
  rows: number,
  liveState: string,
  replace: boolean,
): string {
  const viewportRows = Math.max(1, Math.trunc(rows));
  let sequence = replace ? "\u001b[3J" : "";
  for (let start = 0; start < lines.length; start += viewportRows) {
    const chunk = lines.slice(start, start + viewportRows);
    sequence += "\u001b[H\u001b[2J\u001b[0m";
    sequence += chunk
      .map((line, row) => `\u001b[${row + 1};1H\u001b[0m${line}`)
      .join("");
    sequence += `\u001b[${viewportRows};1H${"\n".repeat(chunk.length)}`;
  }
  return `${sequence}\u001b[H\u001b[2J\u001b[0m${liveState}`;
}

/** Records normal-buffer output before cursor-addressed redraws destroy it. */
export class TerminalNormalHistory implements IDisposable {
  private marker: IMarker | undefined;
  private readonly subscriptions: IDisposable[] = [];
  private erased = false;
  private replay = false;
  private framePending = false;
  private redrawHistory = false;
  private suspended = false;
  private nativeHistoryNeedsReplace = false;

  constructor(
    private readonly terminal: Terminal,
    private readonly history: TerminalScreenHistory,
    private readonly serializeLine?: (line: number) => string,
  ) {
    this.reset();
    const beforeHome = (parameters: (number | number[])[]) => {
      if (!this.active || this.erased) return false;
      const row = parameters[0] ?? 0;
      const column = parameters[1] ?? 0;
      if (typeof row === "number" && row <= 1 && typeof column === "number" && column <= 1) {
        this.capture(true);
        this.framePending = true;
      }
      return false;
    };
    this.subscriptions.push(
      terminal.parser.registerCsiHandler({ final: "H" }, beforeHome),
      terminal.parser.registerCsiHandler({ final: "f" }, beforeHome),
      terminal.parser.registerCsiHandler({ prefix: "?", final: "l" }, (parameters) => {
        if (this.active && parameters.includes(2026)) this.capture(true);
        return false;
      }),
      terminal.parser.registerCsiHandler({ final: "J" }, (parameters) => {
        if (!this.active) return false;
        const mode = parameters[0] ?? 0;
        if (mode === 3) {
          if (this.erased) {
            // CSI 2J / CSI 3J / home is emitted by full-frame renderers.
            // xterm clears native scrollback here; rebuild it from the deduped
            // bounded transcript after this output batch finishes.
            this.replay = true;
            this.redrawHistory = this.history.hasScrollableHistory(terminal.rows);
            this.nativeHistoryNeedsReplace = true;
          } else {
            // A standalone explicit scrollback clear remains a real clear.
            this.history.clear();
            this.redrawHistory = false;
          }
          this.marker?.dispose();
          this.marker = undefined;
        } else if (mode === 2 || (mode === 0 && terminal.buffer.active.cursorY === 0)) {
          if (!this.erased) this.capture();
          this.erased = true;
          this.framePending = true;
        }
        return false;
      }),
      terminal.onWriteParsed(() => {
        if (this.active) this.capture();
      }),
    );
  }

  get hasRedrawHistory(): boolean {
    return this.redrawHistory;
  }

  private get active(): boolean {
    return !this.suspended && this.terminal.buffer.active.type === "normal";
  }

  takeNativeHistoryUpdate(): { lines: string[]; replace: boolean } {
    const pending = this.history.takePendingSerializedLines();
    if (!this.nativeHistoryNeedsReplace) return { lines: pending, replace: false };
    this.nativeHistoryNeedsReplace = false;
    return { lines: this.history.serializedHistoryLines(), replace: true };
  }

  suspend(): void {
    this.suspended = true;
  }

  resumeAfterNativeAppend(): void {
    this.suspended = false;
    this.erased = false;
    this.replay = false;
    this.framePending = false;
    if (!this.active) return;
    const lines = terminalScreenLines(this.terminal.buffer.active, this.terminal.rows);
    this.history.synchronize(lines, this.serializeScreen());
    this.moveMarker();
  }

  reset(): void {
    this.marker?.dispose();
    this.marker = undefined;
    this.erased = false;
    this.replay = false;
    this.framePending = false;
    this.redrawHistory = false;
    this.nativeHistoryNeedsReplace = false;
    this.history.takePendingSerializedLines();
    if (this.active) {
      const lines = terminalScreenLines(this.terminal.buffer.active, this.terminal.rows);
      this.history.synchronize(lines, this.serializeScreen());
      this.moveMarker();
    }
  }

  capture(frameComplete = false): number {
    if (!this.active) return 0;
    const buffer = this.terminal.buffer.active;
    // IPC boundaries are not frame boundaries. A chunk ending halfway through
    // a repaint still contains old rows; comparing that mixture loses history.
    if (this.framePending && !frameComplete && buffer.cursorY < this.terminal.rows - 1) return 0;
    const screen = terminalScreenLines(buffer, this.terminal.rows);
    const serializedScreen = this.serializeScreen();
    // An IPC chunk may end between erase and repaint. Do not replace the last
    // complete frame with this transient blank screen.
    if (this.erased && screen.every((line) => line.length === 0)) return 0;
    const start = this.marker && !this.marker.isDisposed ? this.marker.line : 0;
    let appended = 0;
    if (start < buffer.baseY) {
      const outgoing: string[] = [];
      const outgoingSerialized: string[] = [];
      for (let row = Math.max(0, start); row < buffer.baseY; row += 1) {
        const line = buffer.getLine(row)?.translateToString(true).trimEnd() ?? "";
        outgoing.push(line);
        outgoingSerialized.push(this.serializeLine?.(row) ?? line);
      }
      appended = this.history.recordLines(outgoing, this.replay, outgoingSerialized);
      this.history.synchronize(screen, serializedScreen);
    } else {
      appended = this.history.capture(screen, serializedScreen);
      if (appended > 0) this.redrawHistory = true;
    }
    this.erased = false;
    this.replay = false;
    this.framePending = false;
    this.moveMarker();
    return appended;
  }

  private moveMarker(): void {
    this.marker?.dispose();
    // A marker follows native scrollback trimming, unlike a saved baseY index.
    // There is at most one marker per pane and it is released with the pane.
    this.marker = this.terminal.registerMarker(-this.terminal.buffer.active.cursorY);
  }

  private serializeScreen(): string[] | undefined {
    if (!this.serializeLine) return undefined;
    const baseY = this.terminal.buffer.active.baseY;
    return Array.from(
      { length: this.terminal.rows },
      (_, row) => this.serializeLine?.(baseY + row) ?? "",
    );
  }

  dispose(): void {
    for (const subscription of this.subscriptions) subscription.dispose();
    this.marker?.dispose();
    this.marker = undefined;
  }
}
