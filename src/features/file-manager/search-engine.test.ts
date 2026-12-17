import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSearchEngine, saveFileSearchEngine } from "./search-engine";

describe("file search engine preference", () => {
  const storage = new Map<string, string>();
  beforeEach(() => {
    storage.clear();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("uses the native index until the user makes an explicit choice", () => {
    expect(readFileSearchEngine()).toBe("native");
    expect(storage.size).toBe(0);
    saveFileSearchEngine("everything");
    expect(readFileSearchEngine()).toBe("everything");
    saveFileSearchEngine("native");
    expect(readFileSearchEngine()).toBe("native");
  });

  it.each([
    "{",
    "null",
    '{"version":2,"engine":"everything"}',
    '{"version":1,"engine":"unknown"}',
    '{"version":1,"engine":"everything","unexpected":true}',
  ])("recovers from an invalid preference %s", (value) => {
    storage.set("developer-toolbox.file-search-engine", value);
    expect(readFileSearchEngine()).toBe("native");
  });

  it("keeps native search available and surfaces write failures to the page", () => {
    vi.stubGlobal("localStorage", undefined);
    expect(readFileSearchEngine()).toBe("native");
    expect(() => saveFileSearchEngine("everything")).toThrow();
  });
});
