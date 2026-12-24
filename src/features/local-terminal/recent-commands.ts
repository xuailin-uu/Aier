import type { RecentTerminalCommand, ShellKind, TerminalStreamPayload } from "../../lib/ipc/bindings";

export type TerminalHistoryGroup = "powershell" | "cmd" | "wsl" | "bash";

export function terminalHistoryGroup(shellKind: ShellKind): TerminalHistoryGroup {
  switch (shellKind) {
    case "powerShell7":
    case "windowsPowerShell":
      return "powershell";
    case "bash":
      return "bash";
    case "cmd":
      return "cmd";
    case "wslDefault":
      return "wsl";
  }
}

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
  if (!normalized) return recentCommandsForShell(current, shellKind);
  const group = terminalHistoryGroup(shellKind);
  const next = [
    { id, shellKind, command: normalized, usedAt },
    ...current.filter(
      (item) =>
        terminalHistoryGroup(item.shellKind) !== group ||
        normalizeRecentCommand(item.command) !== normalized,
    ),
  ];
  const counts: Record<TerminalHistoryGroup, number> = {
    powershell: 0,
    bash: 0,
    cmd: 0,
    wsl: 0,
  };
  return next.filter((item) => {
    const itemGroup = terminalHistoryGroup(item.shellKind);
    counts[itemGroup] += 1;
    return counts[itemGroup] <= 20;
  });
}

export function recentCommandsForShell(
  commands: RecentTerminalCommand[],
  shellKind: ShellKind,
): RecentTerminalCommand[] {
  const group = terminalHistoryGroup(shellKind);
  return commands
    .filter((item) => terminalHistoryGroup(item.shellKind) === group)
    .slice(0, 20);
}

export function encodeCommandInsertion(command: string, bracketedPaste: boolean): string {
  const normalized = normalizeRecentCommand(command).replace(/\n+$/, "");
  if (!normalized.includes("\n")) return normalized;
  if (bracketedPaste) return `\u001b[200~${normalized}\u001b[201~`;
  return normalized.replace(/\n+/g, " ");
}

// PowerShell reports the edited command on completion. Some hosts only
// return a prompt or exit, so keep the host-captured line until then.
export function commandHistoryRecorder(shellKind: ShellKind, save: (command: string) => void) {
  const powerShell = terminalHistoryGroup(shellKind) === "powershell";
  let pending: string | null = null;
  return (event: TerminalStreamPayload) => {
    if (event.type === "shellState") {
      if (event.phase === "running") {
        if (powerShell) pending = event.command;
        else if (event.command) save(event.command);
        return;
      }
      if (!powerShell) return;
      if (event.phase === "finished" && event.command) pending = event.command;
    } else if (event.type !== "exited") {
      return;
    }
    if (pending) save(pending);
    pending = null;
  };
}
