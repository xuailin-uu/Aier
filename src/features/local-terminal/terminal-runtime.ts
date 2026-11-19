/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The write, renderer and sizing lifecycle follows VS Code's terminal stack at
// commit 48ac1875628144c02d79ff412e0323af9991dfc7. Application-specific input,
// paste protection and shell integration remain outside this runtime.

import { Terminal, type IDisposable, type ITheme } from "@xterm/xterm";

import type { TerminalRendererTraits } from "../../lib/ipc/bindings";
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
  private conptyDa1Disposable: IDisposable | null = null;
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
    this.webglRenderer = new TerminalWebglRenderer(this.terminal, () => {
      window.requestAnimationFrame(() => this.layout(true));
    });
    this.disposables.push(this.terminal.onData(options.onData));
    // VS Code leaves ordinary wheel handling to xterm. Do not intercept it here:
    // alternate-buffer TUIs depend on xterm forwarding wheel input to the PTY.
    this.webglRenderer.load();
  }

  get columns(): number {
    return this.terminal.cols;
  }

  get rows(): number {
    return this.terminal.rows;
  }

  async waitForInitialDimensions(): Promise<TerminalGridSize> {
    const started = performance.now();
    while (!this.disposed && performance.now() - started < INITIAL_DIMENSION_WAIT_MS) {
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
    if (this.disposed) return;
    const measured = this.measureGrid();
    if (!measured) return;
    this.resizeDebouncer.resize(measured.columns, measured.rows, immediate);
  }

  setVisible(visible: boolean): void {
    if (this.disposed || this.visible === visible) return;
    this.visible = visible;
    if (!visible) {
      this.terminal.blur();
      return;
    }
    this.resizeDebouncer.flush();
    window.requestAnimationFrame(() => this.layout(true));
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

  writeProcessData(sessionId: string, data: string): void {
    if (this.disposed) return;
    this.terminal.write(data, () => {
      this.acknowledger.parsed(sessionId, data.length);
    });
  }

  writeSystemMessage(data: string): void {
    if (!this.disposed) this.terminal.write(data);
  }

  writelnSystemMessage(data: string): void {
    if (!this.disposed) this.terminal.writeln(data);
  }

  focus(): void {
    if (!this.disposed) this.terminal.focus();
  }

  blur(): void {
    if (!this.disposed) this.terminal.blur();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.visible = false;
    this.acknowledger.dispose();
    this.resizeDebouncer.dispose();
    this.conptyDa1Disposable?.dispose();
    this.conptyDa1Disposable = null;
    this.webglRenderer.dispose();
    for (const disposable of this.disposables.splice(0)) disposable.dispose();
    this.terminal.dispose();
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

  private resizeGrid(columns: number, rows: number): void {
    if (this.disposed) return;
    const safeColumns = clamp(columns, MIN_COLUMNS, MAX_COLUMNS);
    const safeRows = clamp(rows, MIN_ROWS, MAX_ROWS);
    if (this.terminal.cols === safeColumns && this.terminal.rows === safeRows) return;
    this.terminal.resize(safeColumns, safeRows);
    const grid = { columns: safeColumns, rows: safeRows };
    this.lastMeasuredGrid = grid;
    lastValidGrid = grid;
    this.callbacks.onGridResize(safeColumns, safeRows);
  }

}

function clamp(value: number, minimum: number, maximum: number): number {
  return Math.min(maximum, Math.max(minimum, value));
}

function cssPixels(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}
