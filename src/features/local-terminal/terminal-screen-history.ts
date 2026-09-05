import type { IBuffer } from "@xterm/xterm";

export interface TerminalScreenHistoryWindow {
  lines: string[];
  maxOffset: number;
  offset: number;
  totalLines: number;
}

type ScrollTransition = {
  contentEnd: number;
  contentStart: number;
  outgoing: string[];
  outgoingStart: number;
  score: number;
};

const DEFAULT_MAX_LINES = 5_000;
const DEFAULT_MAX_CHARACTERS = 1_000_000;
const MAX_INFERRED_SCROLL_LINES = 32;

export class TerminalScreenHistory {
  private readonly history: Array<string | undefined>;
  private readonly historySerialized: Array<string | undefined>;
  private readonly maxLines: number;
  private readonly maxCharacters: number;
  private historyStart = 0;
  private historyLength = 0;
  private historyCharacters = 0;
  private pendingSerialized: string[] = [];
  private previous: string[] | null = null;
  private previousSerialized: string[] | null = null;
  private contentStart = 0;
  private contentEnd = 0;
  private flowPrevious: string[] | null = null;
  private flowPreviousSerialized: string[] | null = null;
  private flowContentStart = 0;
  private flowContentEnd = 0;
  private flowRegionKnown = false;

  constructor(maxLines = DEFAULT_MAX_LINES, maxCharacters = DEFAULT_MAX_CHARACTERS) {
    this.maxLines = normalizeLimit(maxLines);
    this.maxCharacters = normalizeLimit(maxCharacters);
    this.history = new Array<string | undefined>(this.maxLines);
    this.historySerialized = new Array<string | undefined>(this.maxLines);
  }

  get hasConfirmedScrollRegion(): boolean {
    return this.flowRegionKnown;
  }

  setScrollRegion(start: number, end: number, rows: number): void {
    const boundedStart = Math.max(0, Math.min(rows - 1, Math.trunc(start)));
    const boundedEnd = Math.max(boundedStart + 1, Math.min(rows, Math.trunc(end)));
    this.flowContentStart = boundedStart;
    this.flowContentEnd = boundedEnd;
    this.flowRegionKnown = boundedEnd - boundedStart >= 2;
  }

  clear(): void {
    this.history.fill(undefined);
    this.historySerialized.fill(undefined);
    this.historyStart = 0;
    this.historyLength = 0;
    this.historyCharacters = 0;
    this.pendingSerialized = [];
    this.previous = null;
    this.previousSerialized = null;
    this.contentStart = 0;
    this.contentEnd = 0;
    this.flowPrevious = null;
    this.flowPreviousSerialized = null;
    this.flowContentStart = 0;
    this.flowContentEnd = 0;
    this.flowRegionKnown = false;
  }

  capture(lines: readonly string[], serializedLines?: readonly string[]): number {
    // Cursor-addressed redraws expose no explicit scroll event. Keep this
    // inference conservative; confirmed LF/CSI S scrolls use the paths below.
    const current = normalizeLines(lines);
    const previous = this.previous;
    const previousSerialized = this.previousSerialized;
    this.previous = current;
    this.previousSerialized = normalizeSerializedLines(current, serializedLines);
    this.flowPrevious = current.slice();
    this.flowPreviousSerialized = this.previousSerialized.slice();

    if (!previous || previous.length !== current.length) {
      this.contentStart = 0;
      this.contentEnd = current.length;
      return 0;
    }
    if (previous.every((line, index) => line === current[index])) return 0;

    const transition = findUpwardScroll(
      previous,
      current,
      Math.min(MAX_INFERRED_SCROLL_LINES, Math.max(1, lines.length - 1)),
    );
    if (!transition) return 0;

    this.contentStart = transition.contentStart;
    this.contentEnd = transition.contentEnd;
    return this.appendOutgoing(
      transition.outgoing,
      previousSerialized?.slice(
        transition.outgoingStart,
        transition.outgoingStart + transition.outgoing.length,
      ),
    );
  }

  recordLines(
    lines: readonly string[],
    replay = false,
    serializedLines?: readonly string[],
  ): number {
    // Full redraws can replay an already recorded transcript after clearing
    // native scrollback. Match its prefix against our suffix in linear time.
    let overlap = 0;
    if (replay && lines.length > 0) {
      const prefix = new Array<number>(lines.length).fill(0);
      for (let index = 1, length = 0; index < lines.length; index += 1) {
        while (length > 0 && lines[index] !== lines[length]) length = prefix[length - 1] ?? 0;
        if (lines[index] === lines[length]) length += 1;
        prefix[index] = length;
      }
      for (let index = Math.max(0, this.historyLength - lines.length); index < this.historyLength; index += 1) {
        const line = this.historyLine(index);
        while (overlap > 0 && (overlap === lines.length || line !== lines[overlap])) {
          overlap = prefix[overlap - 1] ?? 0;
        }
        if (line === lines[overlap]) overlap += 1;
      }
    }
    return this.appendOutgoing(
      lines.slice(overlap),
      normalizeSerializedLines(lines, serializedLines).slice(overlap),
      false,
    );
  }

  takePendingSerializedLines(): string[] {
    const pending = this.pendingSerialized;
    this.pendingSerialized = [];
    return pending;
  }

  serializedHistoryLines(): string[] {
    return Array.from(
      { length: this.historyLength },
      (_, index) => this.historySerializedLine(index) ?? this.historyLine(index) ?? "",
    );
  }

  observeLineFeed(buffer: IBuffer, rows: number, serializedLines?: readonly string[]): void {
    if (!this.flowPrevious || this.flowPrevious.length !== rows) {
      this.flowPrevious = terminalScreenLines(buffer, rows);
      this.flowPreviousSerialized = normalizeSerializedLines(this.flowPrevious, serializedLines);
      return;
    }
    const cursorRow = Math.max(0, Math.min(rows - 1, buffer.cursorY));
    const firstChangedRow = Math.max(0, cursorRow - 1);
    for (let row = firstChangedRow; row <= cursorRow; row += 1) {
      this.flowPrevious[row] = terminalScreenLine(buffer, row);
      if (this.flowPreviousSerialized) {
        this.flowPreviousSerialized[row] = serializedLines?.[row] ?? this.flowPrevious[row] ?? "";
      }
    }
  }

  captureConfirmedScroll(
    buffer: IBuffer,
    rows: number,
    serializedLines?: readonly string[],
  ): number {
    const previous = this.flowPrevious;
    if (
      !previous ||
      previous.length !== rows ||
      !this.flowRegionKnown ||
      this.flowContentEnd - this.flowContentStart < 2
    ) {
      return this.discoverConfirmedScroll(buffer, rows, previous, serializedLines);
    }

    const start = this.flowContentStart;
    const end = this.flowContentEnd;
    const expectedTop = previous[start + 1];
    if (expectedTop === undefined || expectedTop !== terminalScreenLine(buffer, start)) {
      return this.discoverConfirmedScroll(buffer, rows, previous, serializedLines);
    }

    const outgoing = previous[start];
    const outgoingSerialized = this.flowPreviousSerialized?.[start];
    for (let row = start; row < end - 2; row += 1) {
      previous[row] = previous[row + 1] ?? "";
      if (this.flowPreviousSerialized) {
        this.flowPreviousSerialized[row] = this.flowPreviousSerialized[row + 1] ?? "";
      }
    }
    for (let row = Math.max(start, end - 2); row < end; row += 1) {
      previous[row] = terminalScreenLine(buffer, row);
      if (this.flowPreviousSerialized) {
        this.flowPreviousSerialized[row] = serializedLines?.[row] ?? previous[row] ?? "";
      }
    }
    return outgoing === undefined ? 0 : this.appendOutgoing([outgoing], [outgoingSerialized ?? outgoing]);
  }

  captureExplicitScroll(
    buffer: IBuffer,
    rows: number,
    requestedLines: number,
    serializedLines?: readonly string[],
  ): number {
    if (!this.flowRegionKnown) this.setScrollRegion(0, rows, rows);
    const regionHeight = this.flowContentEnd - this.flowContentStart;
    const lineCount = Math.max(1, Math.min(regionHeight, Math.trunc(requestedLines) || 1));
    const outgoing: string[] = [];
    const outgoingSerialized: string[] = [];
    for (let row = 0; row < lineCount; row += 1) {
      const screenRow = this.flowContentStart + row;
      const line = terminalScreenLine(buffer, screenRow);
      outgoing.push(line);
      outgoingSerialized.push(serializedLines?.[screenRow] ?? line);
    }
    return this.appendOutgoing(outgoing, outgoingSerialized);
  }

  synchronize(lines: readonly string[], serializedLines?: readonly string[]): void {
    const current = normalizeLines(lines);
    this.previous = current;
    this.previousSerialized = normalizeSerializedLines(current, serializedLines);
    this.flowPrevious = current.slice();
    this.flowPreviousSerialized = this.previousSerialized.slice();
    if (this.flowRegionKnown) {
      this.contentStart = this.flowContentStart;
      this.contentEnd = this.flowContentEnd;
    } else {
      this.contentStart = 0;
      this.contentEnd = current.length;
    }
  }

  hasScrollableHistory(rows: number): boolean {
    const currentRows = Math.max(1, this.contentEnd - this.contentStart);
    const visibleRows = Math.max(1, Math.min(rows, currentRows));
    return this.historyLength > 0 && this.combinedLineCount() > visibleRows;
  }

  window(rows: number, requestedOffset: number): TerminalScreenHistoryWindow {
    const current = this.currentLines();
    const totalLines = this.historyLength + current.length;
    const visibleRows = Math.max(1, Math.min(rows, Math.max(1, current.length)));
    const maxOffset = Math.max(0, totalLines - visibleRows);
    const offset = Math.max(0, Math.min(maxOffset, Math.trunc(requestedOffset)));
    const end = totalLines - offset;
    const start = Math.max(0, end - visibleRows);
    const lines: string[] = [];
    for (let index = start; index < end; index += 1) {
      const line =
        index < this.historyLength
          ? this.historyLine(index)
          : current[index - this.historyLength];
      lines.push(line ?? "");
    }
    return {
      lines,
      maxOffset,
      offset,
      totalLines,
    };
  }

  private currentLines(): string[] {
    return this.previous?.slice(this.contentStart, this.contentEnd) ?? [];
  }

  private combinedLineCount(): number {
    return this.historyLength + Math.max(0, this.contentEnd - this.contentStart);
  }

  private discoverConfirmedScroll(
    buffer: IBuffer,
    rows: number,
    previous: readonly string[] | null,
    serializedLines?: readonly string[],
  ): number {
    const current = terminalScreenLines(buffer, rows);
    this.flowPrevious = current;
    const previousSerialized = this.flowPreviousSerialized;
    this.flowPreviousSerialized = normalizeSerializedLines(current, serializedLines);
    this.flowRegionKnown = false;
    if (!previous || previous.length !== current.length) return 0;

    const transition = findConfirmedUpwardScroll(previous, current);
    if (!transition) return 0;
    this.flowContentStart = transition.contentStart;
    this.flowContentEnd = transition.contentEnd;
    this.flowRegionKnown = true;
    return this.appendOutgoing(
      transition.outgoing,
      previousSerialized?.slice(
        transition.outgoingStart,
        transition.outgoingStart + transition.outgoing.length,
      ),
    );
  }

  private appendOutgoing(
    lines: readonly string[],
    serializedLines?: readonly string[],
    materialize = true,
  ): number {
    if (lines.every((line) => line.trim().length === 0)) return 0;
    for (const [index, line] of lines.entries()) {
      const serialized = serializedLines?.[index] ?? line;
      this.pushHistory(line, serialized);
      if (materialize) this.pendingSerialized.push(serialized);
    }
    return lines.length;
  }

  private pushHistory(line: string, serialized: string): void {
    if (this.historyLength === this.maxLines) this.removeOldestHistoryLine();
    const index = (this.historyStart + this.historyLength) % this.maxLines;
    this.history[index] = line;
    this.historySerialized[index] = serialized;
    this.historyLength += 1;
    this.historyCharacters += Math.max(line.length, serialized.length) + 1;
    while (this.historyLength > 0 && this.historyCharacters > this.maxCharacters) {
      this.removeOldestHistoryLine();
    }
  }

  private removeOldestHistoryLine(): void {
    if (this.historyLength === 0) return;
    const line = this.history[this.historyStart];
    const serialized = this.historySerialized[this.historyStart];
    if (line !== undefined) {
      this.historyCharacters -= Math.max(line.length, serialized?.length ?? 0) + 1;
    }
    this.history[this.historyStart] = undefined;
    this.historySerialized[this.historyStart] = undefined;
    this.historyStart = (this.historyStart + 1) % this.maxLines;
    this.historyLength -= 1;
  }

  private historyLine(index: number): string | undefined {
    if (index < 0 || index >= this.historyLength) return undefined;
    return this.history[(this.historyStart + index) % this.maxLines];
  }

  private historySerializedLine(index: number): string | undefined {
    if (index < 0 || index >= this.historyLength) return undefined;
    return this.historySerialized[(this.historyStart + index) % this.maxLines];
  }
}

export function terminalScreenLines(buffer: IBuffer, rows: number): string[] {
  const lines: string[] = [];
  for (let row = 0; row < rows; row += 1) {
    lines.push(terminalScreenLine(buffer, row));
  }
  return lines;
}

function terminalScreenLine(buffer: IBuffer, row: number): string {
  // Rendering history must inspect the live screen even while the user reads
  // older native scrollback; viewportY is the user's reading position.
  return buffer.getLine(buffer.baseY + row)?.translateToString(true).trimEnd() ?? "";
}

function normalizeLines(lines: readonly string[]): string[] {
  return lines.map((line) => line.trimEnd());
}

function normalizeSerializedLines(
  lines: readonly string[],
  serializedLines?: readonly string[],
): string[] {
  return lines.map((line, index) => serializedLines?.[index] ?? line);
}

function normalizeLimit(value: number): number {
  return Number.isFinite(value) ? Math.max(1, Math.trunc(value)) : 1;
}

function findConfirmedUpwardScroll(
  previous: readonly string[],
  current: readonly string[],
): ScrollTransition | null {
  const rows = previous.length;
  let best: ScrollTransition | null = null;
  let runStart = -1;
  let runLength = 0;

  const considerRun = () => {
    if (runStart < 1 || runLength === 0) return;
    const contentStart = runStart - 1;
    const outgoing = previous[contentStart];
    if (outgoing === undefined || outgoing.trim().length === 0) return;

    const maximumSuffix = Math.max(0, rows - (contentStart + runLength));
    let stableNonBlankSuffix = 0;
    while (stableNonBlankSuffix < maximumSuffix) {
      const index = rows - stableNonBlankSuffix - 1;
      const previousLine = previous[index];
      if (
        previousLine === undefined ||
        previousLine.trim().length === 0 ||
        previousLine !== current[index]
      ) {
        break;
      }
      stableNonBlankSuffix += 1;
    }
    const contentEnd = rows - stableNonBlankSuffix;
    if (contentEnd - contentStart < 2) return;
    if (!best || runLength > best.score) {
      best = {
        contentStart,
        contentEnd,
        outgoing: [outgoing],
        outgoingStart: contentStart,
        score: runLength,
      };
    }
  };

  for (let oldIndex = 1; oldIndex <= rows; oldIndex += 1) {
    const line = oldIndex < rows ? previous[oldIndex] : undefined;
    if (line !== undefined && line === current[oldIndex - 1]) {
      if (runStart < 0) runStart = oldIndex;
      runLength += 1;
      continue;
    }
    considerRun();
    runStart = -1;
    runLength = 0;
  }
  return best;
}

function findUpwardScroll(
  previous: readonly string[],
  current: readonly string[],
  maximumShift: number,
): ScrollTransition | null {
  const rows = previous.length;
  let best: ScrollTransition | null = null;
  let bestIsAmbiguous = false;

  for (let shift = 1; shift <= Math.min(maximumShift, rows - 1); shift += 1) {
    let runStart = -1;
    let runLength = 0;
    let nonBlankMatches = 0;
    let movedMatches = 0;
    let distinctNonBlankMatches = new Set<string>();

    const considerRun = () => {
      if (runStart < 0 || distinctNonBlankMatches.size < 2 || movedMatches === 0) return;
      const outgoingStart = runStart - shift;
      const outgoing = previous.slice(outgoingStart, runStart);
      if (outgoing.every((line) => line.trim().length === 0)) return;

      const newStart = runStart - shift;
      const maximumSuffix = Math.max(0, rows - (newStart + runLength));
      let stableSuffix = 0;
      while (
        stableSuffix < maximumSuffix &&
        previous[rows - stableSuffix - 1] === current[rows - stableSuffix - 1]
      ) {
        stableSuffix += 1;
      }
      // Status/input rows may change in the same frame as streaming text.
      // Bound the body by the matched shift instead of requiring a static footer.
      const contentEnd = Math.min(rows - stableSuffix, newStart + runLength + shift);
      const enteringLines = contentEnd - (newStart + runLength);
      if (enteringLines < 1 || enteringLines > shift) return;
      const score = nonBlankMatches * rows + runLength;
      if (!best || score > best.score) {
        best = {
          contentStart: newStart,
          contentEnd,
          outgoing,
          outgoingStart,
          score,
        };
        bestIsAmbiguous = false;
      } else if (score === best.score) {
        bestIsAmbiguous = true;
      }
    };

    for (let oldIndex = shift; oldIndex <= rows; oldIndex += 1) {
      const previousLine = oldIndex < rows ? previous[oldIndex] : undefined;
      const matches =
        previousLine !== undefined && previousLine === current[oldIndex - shift];
      if (matches && previousLine !== undefined) {
        if (runStart < 0) runStart = oldIndex;
        runLength += 1;
        if (previousLine.trim().length > 0) {
          nonBlankMatches += 1;
          distinctNonBlankMatches.add(previousLine);
          if (previousLine !== previous[oldIndex - shift]) movedMatches += 1;
        }
        continue;
      }
      considerRun();
      runStart = -1;
      runLength = 0;
      nonBlankMatches = 0;
      movedMatches = 0;
      distinctNonBlankMatches = new Set<string>();
    }
  }

  return bestIsAmbiguous ? null : best;
}
