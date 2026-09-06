/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Flow-control chunking follows VS Code TerminalInstance at commit
// 48ac1875628144c02d79ff412e0323af9991dfc7.

const ACK_CHUNK_CHARS = 5_000;
const MAX_ACK_CHARS = 100_000;

export class TerminalOutputAcknowledger {
  private pendingChars = 0;
  private inFlight = false;
  private disposed = false;
  private sessionId: string | null = null;

  constructor(
    private readonly send: (sessionId: string, charCount: number) => Promise<void>,
    private readonly onError?: (error: unknown) => void,
  ) {}

  parsed(sessionId: string, charCount: number): void {
    if (this.disposed || charCount <= 0) return;
    if (this.sessionId !== null && this.sessionId !== sessionId) return;
    this.sessionId = sessionId;
    this.pendingChars = Math.min(Number.MAX_SAFE_INTEGER, this.pendingChars + charCount);
    this.drain();
  }

  dispose(): void {
    this.disposed = true;
    this.pendingChars = 0;
    this.sessionId = null;
  }

  private drain(): void {
    if (this.disposed || this.inFlight || this.sessionId === null) return;
    const completeChunks = Math.floor(this.pendingChars / ACK_CHUNK_CHARS);
    if (completeChunks === 0) return;
    const charCount = Math.min(completeChunks * ACK_CHUNK_CHARS, MAX_ACK_CHARS);
    const sessionId = this.sessionId;
    this.pendingChars -= charCount;
    this.inFlight = true;
    void this.send(sessionId, charCount).then(
      () => {
        this.inFlight = false;
        this.drain();
      },
      (error: unknown) => {
        this.inFlight = false;
        if (!this.disposed) this.onError?.(error);
      },
    );
  }
}
