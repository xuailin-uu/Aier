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

type IdleJob = { cancel: () => void };

function runWhenIdle(callback: () => void): IdleJob {
  if (typeof window.requestIdleCallback === "function") {
    const handle = window.requestIdleCallback(callback);
    return { cancel: () => window.cancelIdleCallback(handle) };
  }
  const handle = window.setTimeout(callback, 0);
  return { cancel: () => window.clearTimeout(handle) };
}

export type TerminalResizeCallbacks = {
  isVisible: () => boolean;
  getNormalBufferLength: () => number;
  resizeBoth: (columns: number, rows: number) => void;
  resizeColumns: (columns: number) => void;
  resizeRows: (rows: number) => void;
};

export class TerminalResizeDebouncer {
  private latestColumns = 0;
  private latestRows = 0;
  private resizeColumnsTimer: number | null = null;
  private resizeColumnsIdleJob: IdleJob | null = null;
  private resizeRowsIdleJob: IdleJob | null = null;
  private disposed = false;

  constructor(private readonly callbacks: TerminalResizeCallbacks) {}

  resize(columns: number, rows: number, immediate: boolean): void {
    if (this.disposed) return;
    this.latestColumns = columns;
    this.latestRows = rows;

    if (immediate || this.callbacks.getNormalBufferLength() < START_DEBOUNCING_THRESHOLD) {
      this.clearPending();
      this.callbacks.resizeBoth(columns, rows);
      return;
    }

    if (!this.callbacks.isVisible()) {
      if (!this.resizeColumnsIdleJob) {
        this.resizeColumnsIdleJob = runWhenIdle(() => {
          this.resizeColumnsIdleJob = null;
          if (!this.disposed) this.callbacks.resizeColumns(this.latestColumns);
        });
      }
      if (!this.resizeRowsIdleJob) {
        this.resizeRowsIdleJob = runWhenIdle(() => {
          this.resizeRowsIdleJob = null;
          if (!this.disposed) this.callbacks.resizeRows(this.latestRows);
        });
      }
      return;
    }

    this.callbacks.resizeRows(rows);
    if (this.resizeColumnsTimer !== null) {
      window.clearTimeout(this.resizeColumnsTimer);
    }
    this.resizeColumnsTimer = window.setTimeout(() => {
      this.resizeColumnsTimer = null;
      if (!this.disposed) this.callbacks.resizeColumns(this.latestColumns);
    }, DEBOUNCE_RESIZE_X_DELAY);
  }

  flush(): void {
    if (this.disposed || !this.hasPendingWork()) return;
    this.clearPending();
    this.callbacks.resizeBoth(this.latestColumns, this.latestRows);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearPending();
  }

  private hasPendingWork(): boolean {
    return (
      this.resizeColumnsTimer !== null ||
      this.resizeColumnsIdleJob !== null ||
      this.resizeRowsIdleJob !== null
    );
  }

  private clearPending(): void {
    if (this.resizeColumnsTimer !== null) {
      window.clearTimeout(this.resizeColumnsTimer);
      this.resizeColumnsTimer = null;
    }
    this.resizeColumnsIdleJob?.cancel();
    this.resizeColumnsIdleJob = null;
    this.resizeRowsIdleJob?.cancel();
    this.resizeRowsIdleJob = null;
  }
}
