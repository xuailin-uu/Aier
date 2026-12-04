const storageKey = "developer-toolbox.project-terminal";
export const projectTerminalOptions = [
  { value: "powershell", label: "PowerShell" },
  { value: "cmd", label: "CMD" },
  { value: "wsl", label: "WSL" },
] as const;

export type ProjectTerminalPreference = (typeof projectTerminalOptions)[number]["value"];

export function isProjectTerminalPreference(value: unknown): value is ProjectTerminalPreference {
  return projectTerminalOptions.some((option) => option.value === value);
}

export function readProjectTerminalPreference(): ProjectTerminalPreference {
  try {
    const raw = localStorage.getItem(storageKey);
    const value: unknown = raw && raw.length < 128 ? JSON.parse(raw) : null;
    if (typeof value !== "object" || value === null) return "powershell";
    const settings = value as Record<string, unknown>;
    if (settings.version === 1 && Object.keys(settings).length === 2 && isProjectTerminalPreference(settings.shell)) {
      return settings.shell;
    }
  } catch {
    // Invalid or unavailable storage is recovered by using the default.
  }
  return "powershell";
}

export function saveProjectTerminalPreference(shell: ProjectTerminalPreference) {
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, shell }));
}
