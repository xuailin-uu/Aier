import { afterEach, describe, expect, it, vi } from "vitest";
import { readContextPopupStyle, saveContextPopupStyle } from "./context-popup-style";

afterEach(() => vi.unstubAllGlobals());

describe("上下文用量弹窗样式", () => {
  it("没有偏好时沿用默认外观，保存后能重新读取两种样式", () => {
    const entries = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => entries.get(key) ?? null,
      setItem: (key: string, value: string) => entries.set(key, value),
    });
    vi.stubGlobal("window", new EventTarget());
    expect(readContextPopupStyle()).toBe("default");
    for (const style of ["colorful", "default"] as const) {
      saveContextPopupStyle(style);
      expect(readContextPopupStyle()).toBe(style);
    }
  });

  it.each([
    "{",
    '{"version":2,"style":"colorful"}',
    '{"version":1,"style":"unknown"}',
    '{"version":1,"style":"colorful","extra":true}',
  ])("偏好损坏或不受支持时恢复默认外观 (%s)", (raw) => {
    vi.stubGlobal("localStorage", { getItem: () => raw });
    expect(readContextPopupStyle()).toBe("default");
  });
});
