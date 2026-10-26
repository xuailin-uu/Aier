import { EditorState, type Transaction } from "@codemirror/state";
import { history, undo, redo } from "@codemirror/commands";
import { describe, expect, it } from "vitest";
import { preservedLineEndings } from "./preserved-line-endings";

describe("file line endings in the text editor", () => {
  it("preserves CRLF, LF and CR in untouched lines during multiple edits", () => {
    const initial = "中文\r\nsecond\nthird\rlast";
    const storage = preservedLineEndings(initial);
    let state = EditorState.create({ doc: initial, extensions: storage.extension });
    state = state.update({ changes: [{ from: 1, to: 2, insert: "字" }, { from: 10, to: 11, insert: "T" }] }).state;
    expect(storage.read(state)).toBe("中字\r\nsecond\nThird\rlast");
    expect(storage.read(state).replace(/\r\n|\r/g, "\n")).toBe(state.doc.toString());
  });
  it("uses the original first separator for inserted lines and restores exact separators on undo/redo", () => {
    const initial = "a\r\nb\nc\rd";
    const storage = preservedLineEndings(initial);
    let state = EditorState.create({ doc: initial, extensions: [history(), storage.extension] });
    const dispatch = (transaction: Transaction) => { state = transaction.state; };
    state = state.update({ changes: { from: 1, to: 6, insert: "\nnew\n" }, userEvent: "input" }).state;
    const changed = storage.read(state);
    expect(changed).toBe("a\r\nnew\r\nd");
    expect(undo({ state, dispatch })).toBe(true);
    expect(storage.read(state)).toBe(initial);
    expect(redo({ state, dispatch })).toBe(true);
    expect(storage.read(state)).toBe(changed);
  });
  it("restores the earliest raw text after grouped typing transactions", () => {
    const initial = "a\r\nb\nc";
    const storage = preservedLineEndings(initial);
    let state = EditorState.create({ doc: initial, extensions: [history(), storage.extension] });
    for (const character of ["x", "y", "z"]) state = state.update({ changes: { from: 0, insert: character }, userEvent: "input.type" }).state;
    expect(undo({ state, dispatch: transaction => { state = transaction.state; } })).toBe(true);
    expect(storage.read(state)).toBe(initial);
  });
  it("handles Unicode surrogate pairs and defaults new empty files to LF", () => {
    for (const initial of ["😀\r\nend", ""]) {
      const storage = preservedLineEndings(initial);
      let state = EditorState.create({ doc: initial, extensions: storage.extension });
      state = state.update({ changes: { from: state.doc.length, insert: "\n😀" } }).state;
      expect(storage.read(state)).toBe(initial + (initial ? "\r\n" : "\n") + "😀");
    }
  });
});
