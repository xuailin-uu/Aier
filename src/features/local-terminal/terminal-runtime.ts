/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The write, renderer and sizing lifecycle follows VS Code's terminal stack at
// commit 48ac1875628144c02d79ff412e0323af9991dfc7. Application-specific input,
// paste protection and shell integration remain outside this runtime.

import { Terminal, type IBufferLine, type IDisposable, type ITheme } from "@xterm/xterm";

import type { ShellPhase, TerminalRendererTraits } from "../../lib/ipc/bindings";
import { isLayoutDragActive, onLayoutDragEnd } from "../../lib/layout-drag";
import { TerminalOutputAcknowledger } from "./terminal-output-acknowledger";
import { TerminalResizeDebouncer } from "./terminal-resize-debouncer";
import { TerminalWebglRenderer } from "./terminal-webgl-renderer";

const DEFAULT_COLUMNS = 80;
const DEFAULT_ROWS = 30;
const MIN_COLUMNS = 2;
const MAX_COLUMNS = 500;
const MIN_ROWS = 2;
const MAX_ROWS = 300;
const INITIAL_DIMENSION_WAIT_MS = 100;
const WINDOW_RESIZE_SETTLE_MS = 120;

export const TERMINAL_SCROLLBAR_WIDTH = 6;
export const TERMINAL_SCROLLBACK_LINES = 5_000;
export const DEFAULT_TERMINAL_FONT_SIZE = 13;
export const TERMINAL_FONT_FAMILY =
  '"JetBrains Mono Variable", "Microsoft YaHei UI", ui-monospace, monospace';

type TerminalGridSize = {
  columns: number;
  rows: number;
};

type RuntimeCallbacks = {
  onData: (data: string) => void;
  onGridResize: (columns: number, rows: number) => void;
  acknowledgeOutput: (sessionId: string, charCount: number) => Promise<void>;
  onAcknowledgeError?: (error: unknown) => void;
};

type RuntimeOptions = RuntimeCallbacks & {
  scrollbarWidth?: number;
  host: HTMLDivElement;
  theme: ITheme;
  visible: boolean;
};

let lastValidGrid: TerminalGridSize | null = null;

// The pinned xterm exposes no setter on BufferLineApiView. If the backing
// line changes in an upgrade, leave the native wrap decision intact.
function setLegacyWrap(line: IBufferLine, wrapped: boolean): boolean {
  if (!("_line" in line) || !line._line || typeof line._line !== "object" ||
      !("isWrapped" in line._line)) return false;
  line._line.isWrapped = wrapped;
  return true;
}

// Legacy ConPTY redraws the viewport from home after a resize, but never
// brings history back onto the screen. xterm normally bottom-aligns reflowed
// rows, so that repaint can overwrite history or leave a second copy of it.
export function resizeTerminalBuffer(terminal: Terminal, columns: number, rows: number): void {
  const pty = terminal.options.windowsPty;
  if (columns === terminal.cols || pty?.backend !== "conpty" ||
      pty.buildNumber === undefined || pty.buildNumber >= 21_376 ||
      terminal.buffer.active.type !== "normal") {
    terminal.resize(columns, rows);
    return;
  }

  const buffer = terminal.buffer.normal;
  if (buffer.baseY > 0) {
    // A program can position its cursor above existing output. Only trim
    // empty rows. In a cursor-addressed display leave layout to ConPTY.
    for (let i = buffer.cursorY + 1; i < terminal.rows; i++) {
      if (buffer.getLine(buffer.baseY + i)?.translateToString(true)) {
        terminal.resize(columns, rows);
        return;
      }
    }
    const top = buffer.getLine(buffer.baseY);
    if (top?.isWrapped) {
      // ConPTY repaints this row separately from its prefix in history.
      if (!setLegacyWrap(top, false)) {
        terminal.resize(columns, rows);
        return;
      }
    }
  }
  const anchor = buffer.baseY > 0 ? terminal.registerMarker(-buffer.cursorY) : undefined;
  try {
    // Keep the legacy wrap heuristic for writes. Enable reflow only for this
    // synchronous layout. The PTY receives only the final grid.
    terminal.options.windowsPty = { backend: pty.backend };
    // Exclude blank rows before wrapping to a smaller width. Otherwise
    // xterm pushes live rows into history to keep the gap below the prompt.
    if (anchor && columns < terminal.cols && buffer.cursorY + 1 < terminal.rows) {
      terminal.resize(terminal.cols, buffer.cursorY + 1);
    }
    terminal.resize(columns, terminal.rows);
    if (anchor && !anchor.isDisposed) {
      const offset = anchor.line - buffer.baseY;
      if (offset > 0) {
        // Widening exposed old history. Return it above the viewport and
        // let Windows row growth fill the space below the prompt with blanks.
        terminal.resize(columns, Math.max(1, buffer.cursorY + 1 - offset));
      } else if (offset < 0 && terminal.rows < rows) {
        // Allow only rows from this viewport to use the space freed above.
        terminal.options.windowsPty = {};
        terminal.resize(columns, Math.min(rows, terminal.rows - offset));
      }
    }
  } finally {
    terminal.options.windowsPty = pty;
    anchor?.dispose();
  }
  if (terminal.rows !== rows) terminal.resize(columns, rows);
}

// xterm 6.1.0-beta.303 has no public API to suspend painting. Its own
// observer runs after the next frame. Flush the same visibility transition
// before blur / WebGL disposal can schedule a repaint of the hidden grid.
// The hidden attribute and xterm's observer remain the fallback on upgrade.
function notifyRenderer(terminal: Terminal, visible: boolean): void {
  if (!("_core" in terminal)) return;
  const core = terminal._core;
  if (!core || typeof core !== "object" || !("_renderService" in core)) return;
  const service = core._renderService;
  if (service && typeof service === "object" && "_handleIntersectionChange" in service &&
      typeof service._handleIntersectionChange === "function") {
    service._handleIntersectionChange({ isIntersecting: visible });
    if (!visible && "_renderDebouncer" in service) {
      // The queued refresh bypasses the pause check. Clear only its dirty
      // rows: a later parser callback can reuse the frame before we resume.
      // Preserve queued callbacks and request a full refresh on return.
      const queue = service._renderDebouncer;
      if (queue && typeof queue === "object" && "_rowStart" in queue && "_rowEnd" in queue &&
          typeof queue._rowStart === "number" && typeof queue._rowEnd === "number" &&
          "_refreshCallbacks" in queue && Array.isArray(queue._refreshCallbacks)) {
        queue._rowStart = undefined;
        queue._rowEnd = undefined;
        // In this version dispose() only cancels the animation frame.
        if (!queue._refreshCallbacks.length && "dispose" in queue && typeof queue.dispose === "function") {
          queue.dispose();
        }
      }
    }
  }
}

export class TerminalRuntime {
  readonly terminal: Terminal;

  private readonly callbacks: RuntimeCallbacks;
  private readonly scrollbarWidth: number;
  private readonly acknowledger: TerminalOutputAcknowledger;
  private readonly resizeDebouncer: TerminalResizeDebouncer;
  private readonly webglRenderer: TerminalWebglRenderer;
  private readonly disposables: IDisposable[] = [];
  private visible: boolean;
  private disposed = false;
  private layoutFrame: number | null = null;
  private windowResizeTimer: number | null = null;
  private stopWaitingForDrag: (() => void) | null = null;
  private conptyDa1Disposable: IDisposable | null = null;
  private wslEditing = false;
  private deferPtyResize = false;
  private lastMeasuredGrid: TerminalGridSize | null = lastValidGrid;

  constructor(options: RuntimeOptions) {
    this.callbacks = options;
    this.scrollbarWidth = options.scrollbarWidth ?? TERMINAL_SCROLLBAR_WIDTH;
    this.visible = options.visible;
    this.terminal = new Terminal({
      allowProposedApi: true,
      cols: this.lastMeasuredGrid?.columns ?? DEFAULT_COLUMNS,
      rows: this.lastMeasuredGrid?.rows ?? DEFAULT_ROWS,
      cursorBlink: true,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: DEFAULT_TERMINAL_FONT_SIZE,
      lineHeight: 1.25,
      minimumContrastRatio: 4.5,
      reflowCursorLine: false,
      fastScrollSensitivity: 5,
      scrollSensitivity: 1,
      scrollOnEraseInDisplay: true,
      scrollback: TERMINAL_SCROLLBACK_LINES,
      scrollbar: { width: this.scrollbarWidth },
      theme: options.theme,
      windowOptions: {
        getCellSizePixels: true,
        getWinSizeChars: true,
        getWinSizePixels: true,
      },
    });
    this.terminal.open(options.host);
    this.acknowledger = new TerminalOutputAcknowledger(
      options.acknowledgeOutput,
      options.onAcknowledgeError,
    );
    this.resizeDebouncer = new TerminalResizeDebouncer({
      isVisible: () => this.visible,
      getNormalBufferLength: () => this.terminal.buffer.normal.length,
      resizeBoth: (columns, rows) => this.resizeGrid(columns, rows),
      resizeColumns: (columns) => this.resizeGrid(columns, this.terminal.rows),
      resizeRows: (rows) => this.resizeGrid(this.terminal.cols, rows),
    });
    this.webglRenderer = new TerminalWebglRenderer(this.terminal, () => this.scheduleRefresh());
    this.disposables.push(this.terminal.onData(options.onData));
    // VS Code leaves ordinary wheel handling to xterm. Do not intercept it here:
    // alternate-buffer TUIs depend on xterm forwarding wheel input to the PTY.
    this.updateRenderer(true);
  }

  get columns(): number {
    return this.terminal.cols;
  }

  get rows(): number {
    return this.terminal.rows;
  }

  async waitForInitialDimensions(): Promise<TerminalGridSize> {
    const started = performance.now();
    while (!this.disposed && this.visible && performance.now() - started < INITIAL_DIMENSION_WAIT_MS) {
      const measured = this.measureGrid();
      if (measured) {
        this.resizeDebouncer.resize(measured.columns, measured.rows, true);
        return measured;
      }
      await new Promise<void>((resolve) => window.setTimeout(resolve, 8));
    }

    const fallback = this.lastMeasuredGrid ?? {
      columns: DEFAULT_COLUMNS,
      rows: DEFAULT_ROWS,
    };
    if (!this.disposed) {
      this.resizeDebouncer.resize(fallback.columns, fallback.rows, true);
    }
    return fallback;
  }

  layout(immediate = false): void {
    // At fractional DPI xterm's DOM renderer and WebGL can fit different
    // column counts in the same host. During a renderer switch, measuring
    // the temporary DOM grid would make ConPTY repaint the entire viewport
    // twice. Success and fallback both request a fit with the final metrics.
    if (this.disposed || !this.visible || this.webglRenderer.pending || this.deferDuringDrag()) return;
    if (!immediate && this.windowResizeTimer !== null) return;
    const measured = this.measureGrid();
    if (!measured) return;
    this.resizeDebouncer.resize(measured.columns, measured.rows, immediate);
  }

  setVisible(visible: boolean): void {
    if (this.disposed || this.visible === visible) return;
    this.visible = visible;
    this.updateRenderer();
    if (visible) this.scheduleRefresh();
  }

  private updateRenderer(initial = false): void {
    // xterm pauses its RenderService when the screen stops intersecting the
    // viewport. Its parser must still process mode changes, queries and ACKs.
    // In particular cursorBlink is observable through DECRQM, so do not
    // override the application's mode just to stop the blink animation.
    if (this.terminal.element) this.terminal.element.hidden = !this.visible;
    if (!initial || !this.visible) notifyRenderer(this.terminal, this.visible);
    if (this.visible) {
      window.addEventListener("resize", this.handleWindowResize);
      this.webglRenderer.load();
    } else {
      this.terminal.blur();
      this.cancelLayout();
      this.webglRenderer.suspend();
    }
  }

  setTheme(theme: ITheme): void {
    if (!this.disposed) this.terminal.options.theme = theme;
  }

  applyRendererTraits(traits: TerminalRendererTraits): void {
    if (this.disposed) return;
    this.terminal.options.reflowCursorLine = traits.reflowCursorLine;
    if (traits.windowsPty) {
      this.terminal.options.windowsPty = {
        backend: traits.windowsPty.backend,
        ...(traits.windowsPty.buildNumber === null
          ? {}
          : { buildNumber: traits.windowsPty.buildNumber }),
      };
    }

    if (traits.windowsPty && !this.conptyDa1Disposable) {
      this.conptyDa1Disposable = this.terminal.parser.registerCsiHandler(
        { final: "c" },
        (params) => {
          if (params.length > 0 && params[0] !== 0) return false;
          this.callbacks.onData("\u001b[?61;4c");
          return true;
        },
      );
    }
  }

  get ptyResizeDeferred(): boolean {
    return this.deferPtyResize;
  }

  handleWslPhase(phase: ShellPhase): void {
    if (this.disposed) return;
    this.wslEditing = phase === "commandInput";
    // "running" is emitted before the input is written to the PTY. Wait for
    // Readline to leave bracketed paste mode or the next confirmed prompt.
    if (phase === "prompt") this.flushWslResize();
  }

  private flushWslResize(): void {
    if (this.disposed || !this.deferPtyResize) return;
    this.deferPtyResize = false;
    this.callbacks.onGridResize(this.columns, this.rows);
  }

  writeProcessData(sessionId: string, data: string): void {
    if (this.disposed) return;
    this.terminal.write(data, () => {
      this.acknowledger.parsed(sessionId, data.length);
      if (this.deferPtyResize && (!this.terminal.modes.bracketedPasteMode ||
          this.terminal.buffer.active.type === "alternate")) {
        this.flushWslResize();
      }
    });
  }

  writeSystemMessage(data: string): void {
    if (!this.disposed) this.terminal.write(data);
  }

  writelnSystemMessage(data: string): void {
    if (!this.disposed) this.terminal.writeln(data);
  }

  focus(): void {
    if (!this.disposed && this.visible) this.terminal.focus();
  }

  blur(): void {
    if (!this.disposed) this.terminal.blur();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.visible = false;
    this.cancelLayout();
    this.acknowledger.dispose();
    this.resizeDebouncer.dispose();
    this.conptyDa1Disposable?.dispose();
    this.conptyDa1Disposable = null;
    this.webglRenderer.dispose();
    for (const disposable of this.disposables.splice(0)) disposable.dispose();
    this.terminal.dispose();
  }

  private cancelLayout(): void {
    if (this.layoutFrame !== null) window.cancelAnimationFrame(this.layoutFrame);
    this.layoutFrame = null;
    this.resizeDebouncer.cancel();
    if (this.windowResizeTimer !== null) {
      window.clearTimeout(this.windowResizeTimer);
      this.windowResizeTimer = null;
    }
    if (typeof window !== "undefined") {
      window.removeEventListener("resize", this.handleWindowResize);
    }
    this.stopWaitingForDrag?.();
    this.stopWaitingForDrag = null;
  }

  // OS window border drags do not trigger internal divider pointer capture.
  // Coalesce burst window resizes so ConPTY receives only the settled grid.
  private readonly handleWindowResize = (): void => {
    if (this.disposed) return;
    if (this.windowResizeTimer !== null) window.clearTimeout(this.windowResizeTimer);
    this.windowResizeTimer = window.setTimeout(() => {
      this.windowResizeTimer = null;
      if (!this.disposed && this.visible) this.scheduleRefresh();
    }, WINDOW_RESIZE_SETTLE_MS);
  };

  // A delayed reflow from before pointerdown can also arrive during the drag.
  // Measure the final DOM layout once, even if the pointer paused or was cancelled.
  private deferDuringDrag(): boolean {
    if (!isLayoutDragActive()) return false;
    this.stopWaitingForDrag ??= onLayoutDragEnd(() => {
      this.stopWaitingForDrag?.();
      this.stopWaitingForDrag = null;
      this.scheduleRefresh();
    });
    return true;
  }

  private scheduleRefresh(): void {
    if (this.disposed || !this.visible || this.layoutFrame !== null) return;
    this.layoutFrame = window.requestAnimationFrame(() => {
      this.layoutFrame = null;
      if (!this.visible || this.disposed) return;
      this.layout(true);
      // Restoring a hidden pane may not change the grid at all.
      this.terminal.refresh(0, this.terminal.rows - 1);
    });
  }

  private measureGrid(): TerminalGridSize | null {
    const element = this.terminal.element;
    const dimensions = this.terminal.dimensions;
    if (!element || !dimensions) return null;
    const cell = dimensions.css.cell;
    if (cell.width <= 0 || cell.height <= 0) return null;

    const width = element.clientWidth;
    const height = element.clientHeight;
    if (width <= 0 || height <= 0) return null;
    const style = window.getComputedStyle(element);
    const horizontalPadding = cssPixels(style.paddingLeft) + cssPixels(style.paddingRight);
    const verticalPadding = cssPixels(style.paddingTop) + cssPixels(style.paddingBottom);
    const availableWidth = Math.max(
      0,
      width - horizontalPadding - this.scrollbarWidth,
    );
    const availableHeight = Math.max(0, height - verticalPadding);
    const measured = {
      columns: clamp(Math.floor(availableWidth / cell.width), MIN_COLUMNS, MAX_COLUMNS),
      rows: clamp(Math.floor(availableHeight / cell.height), MIN_ROWS, MAX_ROWS),
    };
    this.lastMeasuredGrid = measured;
    lastValidGrid = measured;
    return measured;
  }

  // Readline moves up by the *old* number of input rows on SIGWINCH.
  // On legacy ConPTY the input has already been rewrapped by then. While
  // editing across a wrap, fit locally and keep just the last grid for Bash.
  private fitWrappedInput(columns: number, rows: number): boolean {
    const terminal = this.terminal;
    const buffer = terminal.buffer.active;
    const build = terminal.options.windowsPty?.buildNumber;
    if ((!this.wslEditing && !this.deferPtyResize) || build === undefined || build >= 21_376 ||
        !terminal.modes.bracketedPasteMode || buffer.type !== "normal") return false;
    let line = buffer.baseY + buffer.cursorY;
    const current = buffer.getLine(line);
    if (!current) return false;
    // A redraw using absolute cursor positioning omits LF, so WindowsMode
    // can miss a continuation. The separate Bash prompt is a hard boundary.
    const prompt = /^[#$](?: |$)/;
    const previous = buffer.getLine(line - 1);
    if (prompt.test(current.translateToString(true, 0, 2))) {
      if (current.isWrapped) setLegacyWrap(current, false);
    } else if (!current.isWrapped && previous?.getCell(terminal.cols - 1)?.getChars() &&
        prompt.test(previous.translateToString(true, 0, 2))) {
      setLegacyWrap(current, true);
    }
    if (!this.deferPtyResize && !current.isWrapped && !buffer.getLine(line + 1)?.isWrapped &&
        buffer.cursorX < columns && !current.translateToString(true, columns)) return false;

    let offset = buffer.cursorX;
    while (line > buffer.baseY && buffer.getLine(line)?.isWrapped) {
      offset += terminal.cols;
      line--;
    }
    this.deferPtyResize = true;
    const reflow = terminal.options.reflowCursorLine ?? false;
    try {
      terminal.options.reflowCursorLine = true;
      resizeTerminalBuffer(terminal, columns, rows);
    } finally {
      terminal.options.reflowCursorLine = reflow;
    }
    // xterm reflows the cells but leaves the cursor at its old column.
    // CHA affects the local display only. Never send editing keys to a PTY.
    const column = offset % terminal.cols;
    if (offset > 0 && column === 0 && buffer.cursorX !== 0) {
      // Readline puts the cursor at the start of a continuation when the
      // input fills the last cell exactly. Preserve that wrap on the next fit.
      terminal.write("\r\n");
    } else if (column !== buffer.cursorX) {
      terminal.write("\x1b[" + (column + 1) + "G");
    }
    return true;
  }

  private resizeGrid(columns: number, rows: number): void {
    if (this.disposed || !this.visible || this.deferDuringDrag()) return;
    const safeColumns = clamp(columns, MIN_COLUMNS, MAX_COLUMNS);
    const safeRows = clamp(rows, MIN_ROWS, MAX_ROWS);
    if (this.terminal.cols === safeColumns && this.terminal.rows === safeRows) return;
    const local = this.fitWrappedInput(safeColumns, safeRows);
    if (!local) resizeTerminalBuffer(this.terminal, safeColumns, safeRows);
    const grid = { columns: this.terminal.cols, rows: this.terminal.rows };
    this.lastMeasuredGrid = grid;
    lastValidGrid = grid;
    if (!local) this.callbacks.onGridResize(grid.columns, grid.rows);
  }

}

function clamp(value: number, minimum: number, maximum: number): number {
  return Math.min(maximum, Math.max(minimum, value));
}

function cssPixels(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}
