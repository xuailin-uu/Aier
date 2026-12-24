import type { ShellCapabilities, ShellKind } from "../../lib/ipc/bindings";

export type PasteDecision = {
  normalized: string;
  requiresExecution: boolean;
  warning: string | null;
};

export function normalizePaste(value: string): string {
  return value
    .replace(/^\u001b\[200~/, "")
    .replace(/\u001b\[201~$/, "")
    .replace(/\r\n?/g, "\n");
}

export function isMultilinePaste(value: string): boolean {
  const normalized = normalizePaste(value);
  // xterm reports the Enter key as a standalone carriage return through
  // onData. Only treat newline data as a paste when it contains more than
  // that single keyboard action.
  return normalized !== "\n" && normalized.includes("\n");
}

export function decidePaste(
  value: string,
  shellKind: ShellKind,
  capabilities: ShellCapabilities,
): PasteDecision {
  const normalized = normalizePaste(value);
  if (capabilities.bracketedPaste) {
    return {
      normalized: normalized.replace(/\n+$/, ""),
      requiresExecution: false,
      warning: null,
    };
  }
  return {
    normalized,
    requiresExecution: true,
    warning:
      shellKind === "wslDefault"
        ? "WSL 多行插入中的内部换行会执行前序行，请确认后继续。"
        : shellKind === "bash"
          ? "Bash 多行插入中的内部换行会执行前序行，请确认后继续。"
          : "CMD 无法安全地只插入多行文本，内部换行会执行前序行。",
  };
}

export function encodePaste(decision: PasteDecision): string {
  if (!decision.requiresExecution) {
    return `\u001b[200~${decision.normalized}\u001b[201~`;
  }
  const windowsLines = decision.normalized.replace(/\n/g, "\r");
  return windowsLines.endsWith("\r") ? windowsLines : `${windowsLines}\r`;
}

export function terminalClipboardAction(
  event: Pick<KeyboardEvent, "ctrlKey" | "altKey" | "metaKey" | "isComposing" | "key">,
  hasSelection: boolean,
): "copy" | "paste" | null {
  if (!event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return null;
  const key = event.key.toLowerCase();
  if (key === "c" && hasSelection) return "copy";
  return key === "v" ? "paste" : null;
}
