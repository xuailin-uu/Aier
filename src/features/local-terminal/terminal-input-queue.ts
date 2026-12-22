import { AppCommandError } from "./ipc";

const MAX_PENDING_INPUT_CHARS = 16 * 1024;
const WRITE_CHUNK_CHARS = 4 * 1024;
const INPUT_BATCH_MS = 8;
const RESIZE_RETRY_MS = 100;

type TerminalGrid = { columns: number; rows: number };
type TerminalOperation =
  | { type: "input"; data: string }
  | { type: "resize"; grid: TerminalGrid; retried?: true };

type TerminalInputCallbacks = {
  write: (sessionId: string, data: string) => Promise<unknown>;
  resize: (sessionId: string, grid: TerminalGrid) => Promise<unknown>;
  onInputOverflow: () => void;
  onError: (type: TerminalOperation["type"], error: unknown) => void;
  onClosed: () => void;
};

// One producer for the pane's input and resize IPC. Keep their order even
// while the start response or an earlier IPC call is in flight.
export class TerminalInputQueue {
  private pending: TerminalOperation[] = [];
  private pendingChars = 0;
  private sessionId: string | null = null;
  private inFlight = false;
  private paused = false;
  private disposed = false;
  private overflowWarned = false;
  private inputTimer: ReturnType<typeof setTimeout> | undefined;
  private resizeRetryTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly callbacks: TerminalInputCallbacks) {}

  connect(sessionId: string): void {
    if (this.disposed) return;
    this.sessionId = sessionId;
    this.flush();
  }

  write(data: string): void {
    if (this.disposed || this.paused || !data) return;
    if (this.pendingChars + data.length > MAX_PENDING_INPUT_CHARS) {
      // Reject the whole input event so a paste cannot send half a command.
      if (!this.overflowWarned) {
        this.overflowWarned = this.pendingChars > 0;
        this.callbacks.onInputOverflow();
      }
      return;
    }

    const tail = this.pending.at(-1);
    if (tail?.type === "input") tail.data += data;
    else this.pending.push({ type: "input", data });
    this.pendingChars += data.length;

    if (this.pendingChars >= WRITE_CHUNK_CHARS) {
      this.flush();
    } else if (this.sessionId && !this.inFlight && this.inputTimer === undefined) {
      this.inputTimer = setTimeout(() => this.flush(), INPUT_BATCH_MS);
    }
  }

  resize(grid: TerminalGrid): void {
    if (this.disposed) return;
    const tail = this.pending.at(-1);
    const operation: TerminalOperation = { type: "resize", grid };
    if (tail?.type === "resize") {
      if (tail.grid.columns === grid.columns && tail.grid.rows === grid.rows) return;
      this.pending[this.pending.length - 1] = operation;
      if (tail.retried) this.cancelResizeRetry();
    } else {
      this.pending.push(operation);
    }
    this.flush();
  }

  setPaused(paused: boolean): void {
    this.paused = paused;
    if (!paused) this.flush();
  }

  dispose(): void {
    this.disposed = true;
    this.sessionId = null;
    this.pending = [];
    this.pendingChars = 0;
    clearTimeout(this.inputTimer);
    this.cancelResizeRetry();
  }

  private flush(): void {
    clearTimeout(this.inputTimer);
    this.inputTimer = undefined;
    if (!this.sessionId || this.inFlight || this.paused ||
        this.resizeRetryTimer !== undefined) return;

    const operation = this.pending.shift();
    if (!operation) return;
    if (operation.type === "input") {
      let length = Math.min(operation.data.length, WRITE_CHUNK_CHARS);
      const lastUnit = operation.data.charCodeAt(length - 1);
      if (length < operation.data.length && lastUnit >= 0xd800 && lastUnit <= 0xdbff) length--;
      const remaining = operation.data.slice(length);
      if (remaining) this.pending.unshift({ type: "input", data: remaining });
      operation.data = operation.data.slice(0, length);
      this.pendingChars -= length;
      if (this.pendingChars < MAX_PENDING_INPUT_CHARS / 2) this.overflowWarned = false;
    }

    this.inFlight = true;
    void this.send(this.sessionId, operation).finally(() => {
      this.inFlight = false;
      this.flush();
    });
  }

  private async send(sessionId: string, operation: TerminalOperation): Promise<void> {
    try {
      if (operation.type === "input") await this.callbacks.write(sessionId, operation.data);
      else await this.callbacks.resize(sessionId, operation.grid);
    } catch (error) {
      if (this.disposed) return;
      const code = error instanceof AppCommandError ? error.detail.code : undefined;
      if (code === "terminal.closed" || code === "terminal.not_found") {
        this.dispose();
        this.callbacks.onClosed();
        return;
      }
      if (operation.type === "input") {
        // The host may have received some bytes. Drop unsent input rather
        // than replaying it or sending the remainder of an interrupted paste.
        const lastResize = this.pending.reverse().find((item) => item.type === "resize");
        this.pending = lastResize ? [lastResize] : [];
        this.pendingChars = 0;
        this.overflowWarned = false;
      } else {
        // Only a resize immediately following this one can supersede it.
        if (this.pending[0]?.type === "resize") return;
        if (!operation.retried && code === "terminal.resize_failed") {
          this.pending.unshift({ ...operation, retried: true });
          this.resizeRetryTimer = setTimeout(() => {
            this.resizeRetryTimer = undefined;
            this.flush();
          }, RESIZE_RETRY_MS);
          return;
        }
      }
      this.callbacks.onError(operation.type, error);
    }
  }

  private cancelResizeRetry(): void {
    clearTimeout(this.resizeRetryTimer);
    this.resizeRetryTimer = undefined;
  }
}
