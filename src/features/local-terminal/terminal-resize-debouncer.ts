/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Adapted from VS Code TerminalResizeDebouncer at commit
// 48ac1875628144c02d79ff412e0323af9991dfc7. The host callbacks replace
// VS Code's lifecycle primitives while preserving its 200-line threshold,
// immediate vertical resize and 100 ms horizontal reflow delay.

const START_DEBOUNCING_THRESHOLD = 200;
const DEBOUNCE_RESIZE_X_DELAY = 100;

export type TerminalResizeCallbacks = {
  isVisible: () => boolean;
  getNormalBufferLength: () => number;
  resizeBoth: (columns: number, rows: number) => void;
  resizeColumns: (columns: number) => void;
  resizeRows: (rows: number) => void;
};

export class TerminalResizeDebouncer {
  private latestColumns = 0;
  private resizeColumnsTimer: number | null = null;
  private disposed = false;

  constructor(private readonly callbacks: TerminalResizeCallbacks) {}

  resize(columns: number, rows: number, immediate: boolean): void {
    if (this.disposed || !this.callbacks.isVisible()) return;
    this.latestColumns = columns;

    if (immediate || this.callbacks.getNormalBufferLength() < START_DEBOUNCING_THRESHOLD) {
      this.cancel();
      this.callbacks.resizeBoth(columns, rows);
      return;
    }

    this.callbacks.resizeRows(rows);
    if (this.resizeColumnsTimer !== null) {
      window.clearTimeout(this.resizeColumnsTimer);
    }
    this.resizeColumnsTimer = window.setTimeout(() => {
      this.resizeColumnsTimer = null;
      if (!this.disposed && this.callbacks.isVisible()) this.callbacks.resizeColumns(this.latestColumns);
    }, DEBOUNCE_RESIZE_X_DELAY);
  }

  cancel(): void {
    if (this.resizeColumnsTimer !== null) {
      window.clearTimeout(this.resizeColumnsTimer);
      this.resizeColumnsTimer = null;
    }
  }

  dispose(): void {
    this.disposed = true;
    this.cancel();
  }
}
