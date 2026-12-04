import { afterEach, describe, expect, it, vi } from "vitest";
import { readAgentProcessDisplay, saveAgentProcessDisplay } from "./agent-process-display";

afterEach(() => vi.unstubAllGlobals());

describe("对话过程展示方式", () => {
  it("没有偏好时沿用详细模式，保存后能重新读取两种展示方式", () => {
    const entries = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => entries.get(key) ?? null,
      setItem: (key: string, value: string) => entries.set(key, value),
    });
    vi.stubGlobal("window", new EventTarget());
    expect(readAgentProcessDisplay()).toBe("detailed");
    for (const style of ["compact", "detailed"] as const) {
      saveAgentProcessDisplay(style);
      expect(readAgentProcessDisplay()).toBe(style);
    }
  });

  it.each([
    "{",
    '{"version":2,"style":"compact"}',
    '{"version":1,"style":"unknown"}',
    '{"version":1,"style":"compact","extra":true}',
  ])("偏好损坏或不受支持时恢复详细模式 (%s)", (raw) => {
    vi.stubGlobal("localStorage", { getItem: () => raw });
    expect(readAgentProcessDisplay()).toBe("detailed");
  });
});
