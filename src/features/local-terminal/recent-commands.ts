import type { RecentTerminalCommand, ShellKind } from "../../lib/ipc/bindings";

export function normalizeRecentCommand(command: string): string {
  return command.replace(/\r\n?/g, "\n");
}

export function updateRecentCommands(
  current: RecentTerminalCommand[],
  shellKind: ShellKind,
  command: string,
  usedAt: string,
  id: string,
): RecentTerminalCommand[] {
  const normalized = normalizeRecentCommand(command);
  if (!normalized) return current.slice(0, 20);
  return [
    { id, shellKind, command: normalized, usedAt },
    ...current.filter((item) => normalizeRecentCommand(item.command) !== normalized),
  ].slice(0, 20);
}
