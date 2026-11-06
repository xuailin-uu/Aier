import { describe, expect, it } from "vitest";
import type { EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { pathDraftDirty, reconcilePathDrafts, reorderPathEntries } from "./path-draft";

function snapshot(userValue = "C:\\Tools;D:\\SDK", systemValue = "C:\\Windows"): EnvironmentVariableSnapshot {
  return {
    capturedAt: "2026-11-06T00:00:00Z", truncated: false, restoreAvailable: false, restoreLabel: null,
    sources: ["windowsUser", "windowsSystem"].map(scope => ({ scope: scope as "windowsUser" | "windowsSystem", distribution: null, label: scope, state: "available", editable: true, message: null })),
    rows: ["windowsUser", "windowsSystem"].map(scope => ({ scope: scope as "windowsUser" | "windowsSystem", rowId: scope, distribution: null, sourceLabel: scope, name: "Path", value: scope === "windowsUser" ? userValue : systemValue, valueKind: "expandableString", isPath: true, redacted: false, editable: true })),
  };
}

describe("PATH drafts", () => {
  it("preserves edits and original optimistic-lock values when background snapshots change", () => {
    const initial = reconcilePathDrafts(snapshot(), []);
    const user = initial[0]!;
    user.entries[0]!.value = "E:\\Changed";
    const refreshed = reconcilePathDrafts(snapshot("F:\\External", "C:\\NewWindows"), initial);
    expect(refreshed[0]).toBe(user);
    expect(refreshed[0]!.original!.value).toBe("C:\\Tools;D:\\SDK");
    expect(refreshed[1]!.entries[0]!.value).toBe("C:\\NewWindows");
    expect(pathDraftDirty(refreshed[0]!)).toBe(true);
  });

  it("does not cross source boundaries or lose row identity when reordering", () => {
    const [user, system] = reconcilePathDrafts(snapshot(), []);
    const first = user!.entries[0]!;
    const second = user!.entries[1]!;
    expect(reorderPathEntries(user!.entries, second.id, first.id)).toEqual([second, first]);
    expect(reorderPathEntries(user!.entries, first.id, system!.entries[0]!.id)).toBe(user!.entries);
    expect(reorderPathEntries(user!.entries, "missing", first.id)).toBe(user!.entries);
  });

  it("cleans a successful source while preserving a later failed source for retry", () => {
    const drafts = reconcilePathDrafts(snapshot(), []);
    drafts[0]!.entries[0]!.value = "E:\\Saved";
    drafts[1]!.entries[0]!.value = "F:\\StillUnsaved";
    const next = reconcilePathDrafts(snapshot("E:\\Saved;D:\\SDK"), drafts.filter(draft => draft.source.scope !== "windowsUser"));
    expect(pathDraftDirty(next[0]!)).toBe(false);
    expect(pathDraftDirty(next[1]!)).toBe(true);
    expect(next[1]!.original!.value).toBe("C:\\Windows");
  });

  it("keeps empty removals dirty and supports adding to an absent PATH", () => {
    const initial = snapshot();
    initial.rows = [];
    const drafts = reconcilePathDrafts(initial, []);
    expect(drafts[0]!.original).toBeNull();
    expect(pathDraftDirty(drafts[0]!)).toBe(false);
    drafts[0]!.entries.push({ id: "new", value: "" });
    expect(pathDraftDirty(drafts[0]!)).toBe(true);
    const existing = reconcilePathDrafts(snapshot(), []);
    existing[0]!.entries = [];
    expect(pathDraftDirty(existing[0]!)).toBe(true);
  });
});
