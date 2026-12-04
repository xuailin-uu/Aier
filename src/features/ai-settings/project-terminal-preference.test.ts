import { afterEach, describe, expect, it, vi } from "vitest";
import {
  readProjectTerminalPreference,
  saveProjectTerminalPreference,
} from "./project-terminal-preference";

afterEach(() => vi.unstubAllGlobals());

describe("project terminal preference", () => {
  it("persists each supported shell in a versioned setting", () => {
    let stored: string | null = null;
    vi.stubGlobal("localStorage", {
      getItem: () => stored,
      setItem: (_key: string, value: string) => { stored = value; },
    });
    expect(readProjectTerminalPreference()).toBe("powershell");
    for (const shell of ["powershell", "cmd", "wsl"] as const) {
      saveProjectTerminalPreference(shell);
      expect(readProjectTerminalPreference()).toBe(shell);
      expect(JSON.parse(stored!)).toEqual({ version: 1, shell });
    }
  });

  it("falls back to PowerShell for invalid or unknown settings", () => {
    for (const raw of ["{", '{"version":2,"shell":"wsl"}', '{"version":1,"shell":"bash"}', '{"version":1,"shell":"wsl","extra":true}']) {
      vi.stubGlobal("localStorage", { getItem: () => raw });
      expect(readProjectTerminalPreference()).toBe("powershell");
    }
  });
});
