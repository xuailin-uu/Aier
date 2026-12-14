import { history, undo } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { search, SearchQuery, setSearchQuery } from "@codemirror/search";
import { describe, expect, it } from "vitest";
import { searchMatches, searchOptions, setPreserveCase } from "./editor-search-options";

function withQuery(doc: string, options: ConstructorParameters<typeof SearchQuery>[0]) {
  const state = EditorState.create({ doc, extensions: [history(), search(), searchOptions] });
  return state.update({ effects: setSearchQuery.of(new SearchQuery(options)) }).state;
}

describe("shared search options", () => {
  it("counts exactly the matches of the native case, word and regex options", () => {
    const text = "Code CoDE CODE code decoded";
    const state = withQuery(text, { search: "C.de", caseSensitive: true, regexp: true, wholeWord: true });
    expect(searchMatches(state)).toEqual({ ranges: [{ from: 0, to: 4 }], truncated: false });
    expect(searchMatches(withQuery(text, { search: "code", wholeWord: true })).ranges).toHaveLength(4);
    expect(searchMatches(withQuery(text, { search: "code" })).ranges).toHaveLength(5);
  });

  it("disables empty and malformed patterns without enumerating matches", () => {
    for (const search of ["", "("]) {
      expect(searchMatches(withQuery("abc", { search, regexp: true })).ranges).toHaveLength(0);
    }
  });

  it("bounds the counter for very frequent matches", () => {
    const result = searchMatches(withQuery("x".repeat(10001), { search: "x" }));
    expect(result.truncated).toBe(true);
    expect(result.ranges.length).toBe(10000);
  });

  it("preserves case on adjacent replacements and restores the original document with one undo", () => {
    let state = withQuery("aaAABb", { search: "aa|bb", regexp: true });
    state = state.update({ effects: setPreserveCase.of(true) }).state;
    state = state.update({
      userEvent: "input.replace.all",
      changes: searchMatches(state).ranges.map(range => ({ ...range, insert: "test" })),
    }).state;
    expect(state.doc.toString()).toBe("testTESTTest");
    expect(undo({ state, dispatch: tr => { state = tr.state; } })).toBe(true);
    expect(state.doc.toString()).toBe("aaAABb");
  });

  it("does not change normal input or uncased text", () => {
    let state = withQuery("ABC 中文", { search: "ABC" });
    state = state.update({ effects: setPreserveCase.of(true) }).state;
    state = state.update({ changes: { from: 0, to: 3, insert: "abc" }, userEvent: "input.type" }).state;
    state = state.update({ changes: { from: 4, to: 6, insert: "Hi" }, userEvent: "input.replace" }).state;
    expect(state.doc.toString()).toBe("abc Hi");
  });
});
