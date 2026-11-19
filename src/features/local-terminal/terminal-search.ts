import type { IBuffer } from "@xterm/xterm";

type Position = { row: number; column: number };
export type TerminalTextMatch = Position & { length: number };

// Read xterm's bounded buffer on demand. No second output cache or polling.
// Wrapped lines form one logical line; UTF-16 offsets are mapped back to cells
// so wide characters and emoji select the same text that was matched.
export function findTerminalText(buffer: IBuffer, columns: number, query: string, from: Position, backward = false): TerminalTextMatch | null {
  if (!query) return null;
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  let first: TerminalTextMatch | null = null, last: TerminalTextMatch | null = null, nearest: TerminalTextMatch | null = null;
  for (let row = 0; row < buffer.length;) {
    const segments: { row: number; offset: number; text: string }[] = [];
    let text = "";
    do {
      const line = buffer.getLine(row);
      const wrapped = buffer.getLine(row + 1)?.isWrapped ?? false;
      const part = line?.translateToString(!wrapped) ?? "";
      segments.push({ row, offset: text.length, text: part }); text += part; row += 1;
      if (!wrapped) break;
    } while (row < buffer.length);
    const selectedSegment = segments.find((part) => part.row === from.row);
    const cursor = selectedSegment
      ? selectedSegment.offset + (buffer.getLine(from.row)?.translateToString(false, 0, from.column).length ?? 0)
      : from.row < (segments[0]?.row ?? 0) ? -Infinity : Infinity;
    pattern.lastIndex = 0;
    let found: RegExpExecArray | null, firstHit: RegExpExecArray | null = null, lastHit: RegExpExecArray | null = null, nearHit: RegExpExecArray | null = null;
    while ((found = pattern.exec(text)) !== null) {
      firstHit ??= found; lastHit = found;
      if (backward ? found.index < cursor : found.index >= cursor && !nearHit) nearHit = found;
    }
    const locate = (index: number): Position => {
      let segment = segments[0];
      for (const part of segments) { if (part.offset > index) break; segment = part; }
      if (!segment) return { row: 0, column: 0 };
      const line = buffer.getLine(segment.row);
      let chars = 0, column = 0;
      while (column < columns && chars < index - segment.offset) {
        const cell = line?.getCell(column);
        chars += cell?.getChars().length || (cell?.getWidth() === 0 ? 0 : 1);
        column += cell?.getWidth() === 2 ? 2 : 1;
      }
      return { row: segment.row, column };
    };
    const match = (hit: RegExpExecArray): TerminalTextMatch => {
      const start = locate(hit.index), end = locate(hit.index + hit[0].length);
      return { ...start, length: (end.row - start.row) * columns + end.column - start.column };
    };
    // At most three cell mappings per logical line, even for many repeated matches.
    if (!first && firstHit) first = match(firstHit);
    if (lastHit) last = match(lastHit);
    if (nearHit && (backward || !nearest)) nearest = match(nearHit);
  }
  return nearest ?? (backward ? last : first);
}
