import type {
  EnvironmentScope,
  EnvironmentVariableRow,
} from "../../lib/ipc/bindings";

export type WindowsEnvironmentScope = Extract<
  EnvironmentScope,
  "windowsUser" | "windowsSystem"
>;

export type EnvironmentScopeFilter = WindowsEnvironmentScope | "all";

export function filterEnvironmentRows(
  rows: readonly EnvironmentVariableRow[],
  query: string,
  scope: EnvironmentScopeFilter,
): EnvironmentVariableRow[] {
  const normalized = query.trim().toLocaleLowerCase();
  return rows.filter((row) => {
    if (row.scope !== "windowsUser" && row.scope !== "windowsSystem") return false;
    if (scope !== "all" && row.scope !== scope) return false;
    if (!normalized) return true;
    return [row.name, row.value]
      .some((value) => value.toLocaleLowerCase().includes(normalized));
  });
}

export function splitPathEntries(value: string, scope: EnvironmentScope): string[] {
  const separator = scope === "wsl" ? ":" : ";";
  return value
    .split(separator)
    .map((entry) => entry.trim())
    .filter(Boolean);
}

export function movePathEntry(entries: readonly string[], from: number, to: number): string[] {
  if (from < 0 || from >= entries.length || to < 0 || to >= entries.length || from === to) {
    return [...entries];
  }
  const next = [...entries];
  const [entry] = next.splice(from, 1);
  if (entry === undefined) return [...entries];
  next.splice(to, 0, entry);
  return next;
}

export function directDirectoryValue(
  value: string,
  scope: EnvironmentScope,
): string | null {
  const candidate = value.trim();
  if (!candidate || candidate.includes(scope === "wsl" ? ":" : ";")) return null;
  if (scope === "wsl") return candidate.startsWith("/") ? candidate : null;
  return /^[a-zA-Z]:[\\/]/.test(candidate) || /^\\\\[^\\]+\\[^\\]+/.test(candidate)
    ? candidate
    : null;
}

export function environmentScopeLabel(scope: EnvironmentScope): string {
  switch (scope) {
    case "windowsUser":
      return "Windows 用户";
    case "windowsSystem":
      return "Windows 系统";
    case "wsl":
      return "WSL";
  }
}
