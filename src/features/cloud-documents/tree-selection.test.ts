import { describe, expect, it } from "vitest";
import type { CloudDocumentMeta } from "../../lib/ipc/bindings";
import { selectionState, toggleSelection } from "./tree-selection";
const meta = (id: string): CloudDocumentMeta => ({ id, revision: id, name: id, parentId: null, kind: "folder", schemaVersion: 1, baseRevision: null, contentHash: "", contentBytes: 0, encoding: "utf8", copiedFrom: null, lastOperation: null, pinned: false, deleted: false, createdAt: "", updatedAt: "" });
describe("cloud tree selection across unloaded pages", () => {
  it("inherits folder selections, excludes children and re-includes grandchildren", () => {
    let rules = toggleSelection(meta("root"), [], new Map());
    expect(selectionState("unloaded", ["root"], rules)).toBe(true);
    rules = toggleSelection(meta("child"), ["root"], rules);
    expect(selectionState("root", [], rules)).toBe("indeterminate");
    expect(selectionState("child", ["root"], rules)).toBe(false);
    expect(selectionState("sibling", ["root"], rules)).toBe(true);
    rules = toggleSelection(meta("leaf"), ["root", "child"], rules);
    expect(selectionState("child", ["root"], rules)).toBe("indeterminate");
    expect(selectionState("leaf", ["root", "child"], rules)).toBe(true);
    rules = toggleSelection(meta("root"), [], rules);
    expect(rules.size).toBe(1);
    expect(selectionState("leaf", ["root", "child"], rules)).toBe(true);
  });
  it("collapses descendants into the highest selected root and toggles off", () => {
    let rules = toggleSelection(meta("leaf"), ["root"], new Map());
    expect(selectionState("root", [], rules)).toBe("indeterminate");
    rules = toggleSelection(meta("root"), [], rules);
    expect([...rules.keys()]).toEqual(["root"]);
    rules = toggleSelection(meta("root"), [], rules);
    expect(rules.size).toBe(0);
  });
  it("enforces a bounded rule set without changing the previous selection", () => {
    let rules = new Map();
    for (let n = 0; n < 200; n++) rules = new Map(toggleSelection(meta(String(n)), [], rules));
    expect(() => toggleSelection(meta("overflow"), [], rules)).toThrow(/200/);
    expect(rules.size).toBe(200);
  });
});
