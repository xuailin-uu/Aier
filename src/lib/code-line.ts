export type CodeLineTone = "highlight" | "added" | "removed";

// Only interpret trailing code annotations. Keep the source intact for copying and saving.
export function codeLineTone(line: string, diff: boolean): CodeLineTone | undefined {
  const mark = line.includes("[!code") && /(?:\/\/|#|\/\*|<!--|--)\s*\[!code\s+(\+\+|--|highlight)\]\s*(?:\*\/|-->)?\s*$/u.exec(line)?.[1];
  if (mark === "highlight") return "highlight";
  if (mark === "++") return "added";
  if (mark === "--") return "removed";
  if (!diff || /^(?:\+\+\+|---)(?:\s|$)/u.test(line)) return undefined;
  return line.startsWith("+") ? "added" : line.startsWith("-") ? "removed" : undefined;
}
