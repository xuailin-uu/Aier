import { afterEach, describe, expect, it, vi } from "vitest";
import { commands, type DirectoryEntry } from "../../lib/ipc/bindings";
import { emptyExplorerPosition, entryStamp, needsResolution, resolveExplorer } from "./handoff";

const item: DirectoryEntry = {
  entryRef: "entry-a", name: "private.txt", displayPath: "private-path", isDirectory: false, isSymlink: false,
  isHidden: false, sizeBytes: 5, modifiedAt: null, permissions: null, userId: null, groupId: null,
};
const folder = { ...item, isDirectory: true, entryRef: "entry-b" };

describe("file reattachment", () => {
  afterEach(() => vi.restoreAllMocks());

  it("stores only identity and change stamps, and skips the host for an empty view", () => {
    expect(entryStamp(item)).toEqual({
      entryRef: item.entryRef, sizeBytes: 5, isDirectory: false, modifiedAt: null, createdAt: null,
    });
    expect(needsResolution(emptyExplorerPosition())).toBe(false);
  });

  it("loses only a stale transfer group without replaying a move or widening its scope", async () => {
    const checked = vi.spyOn(commands, "resolveViewEntries").mockImplementation(async entries => {
      if (entries.length > 1) throw new Error("changed");
      return { status: "ok", data: [folder] };
    });
    const move = vi.spyOn(commands, "moveEntries");
    const search = vi.spyOn(commands, "searchFiles");
    const state = emptyExplorerPosition();
    state.clipboard = { mode: "cut", entries: [entryStamp(item), entryStamp(folder)] };
    state.searchFolder = entryStamp(folder);
    const resolved = await resolveExplorer(state);
    expect(checked).toHaveBeenCalledTimes(2);
    expect(resolved.errors).toHaveLength(1);
    expect(resolved.clipboard).toBeNull();
    expect(resolved.searchFolder).toEqual(folder);
    expect(move).not.toHaveBeenCalled();
    expect(search).not.toHaveBeenCalled();
  });

  it("rechecks the entire selection and keeps anchors and order after successful resolution", async () => {
    vi.spyOn(commands, "resolveViewEntries").mockResolvedValue({ status: "ok", data: [folder, item] });
    const state = emptyExplorerPosition();
    state.selection = { directoryRef: "root", entries: [entryStamp(folder), entryStamp(item)], anchor: item.entryRef };
    expect(needsResolution(state)).toBe(true);
    expect((await resolveExplorer(state)).selection).toEqual({ ...state.selection, entries: [folder, item] });
  });
});
