import { describe, expect, it } from "vitest";

import {
  isMarkdownDraft,
  quickDraftExtension,
  quickDraftLineEnding,
  quickDraftNameStem,
  quickDraftSearch,
} from "./model";

describe("quick draft model", () => {
  it("recognizes markdown extensions", () => {
    expect(isMarkdownDraft("README.MD")).toBe(true);
    expect(isMarkdownDraft("README.markdown")).toBe(false);
    expect(isMarkdownDraft("notes.txt")).toBe(false);
  });

  it("classifies line endings", () => {
    expect(quickDraftLineEnding("a\r\nb")).toBe("crLf");
    expect(quickDraftLineEnding("a\nb")).toBe("lf");
    expect(quickDraftLineEnding("a\r\nb\nc")).toBe("mixed");
  });

  it("filters by name or path", () => {
    const drafts = [
      { id: "1", name: "notes.md", content: "", filePath: null, encoding: "utf8", fileState: "unbound", lineEnding: "none", createdAt: "", updatedAt: "", savedAt: null },
      { id: "2", name: "config.json", content: "", filePath: "C:\\work\\config.json", encoding: "utf8", fileState: "saved", lineEnding: "none", createdAt: "", updatedAt: "", savedAt: "" },
    ] as const;
    expect(quickDraftSearch([...drafts], "work").map((draft) => draft.id)).toEqual(["2"]);
    expect(quickDraftExtension("config.json")).toBe("JSON");
    expect(quickDraftNameStem("config.json")).toBe("config");
  });
});
