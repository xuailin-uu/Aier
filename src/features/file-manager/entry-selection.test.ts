import { describe, it, expect } from "vitest";
import { copyPathLevels, operationRoots, rangeSelection, slashPath } from "./entry-selection";
import type { DirectoryEntry } from "../../lib/ipc/bindings";

const entry = (path: string, folder = false): DirectoryEntry => ({
  entryRef: path,
  displayPath: path,
  name: path,
  isDirectory: folder,
  isHidden: false,
  isSymlink: false,
  sizeBytes: null,
  modifiedAt: null,
  permissions: null,
  userId: null,
  groupId: null,
});
const rows = [
  { entry: entry("z", true) },
  { message: "loading" },
  { entry: entry("c") },
  { entry: entry("b") },
  { entry: entry("a") },
];
const initial = { entries: [entry("c")], anchor: "c" };
describe("directory selection", () => {
  it("uses displayed order and skips status rows, preserving a stable anchor", () => {
    const reverse = rangeSelection(rows, initial, 0, true, false);
    expect(reverse.entries.map((item) => item.name)).toEqual(["z", "c"]);
    expect(reverse.anchor).toBe("c");
    expect(rangeSelection(rows, reverse, 4, true, false).entries.map((item) => item.name)).toEqual(["c", "b", "a"]);
    expect(rangeSelection(rows, reverse, 4, true, true).entries.map((item) => item.name)).toEqual(["z", "c", "b", "a"]);
  });
  it("toggles individual items and resets a missing anchor", () => {
    expect(rangeSelection(rows, initial, 2, false, true).entries).toEqual([]);
    expect(rangeSelection(rows, initial, 4, false, true).entries.map((item) => item.name)).toEqual(["c", "a"]);
    expect(rangeSelection(rows, { ...initial, anchor: "lost" }, 4, true, false).entries).toEqual([entry("a")]);
  });
  it("transfers a nested directory only once and preserves WSL case", () => {
    const folder = entry("D:\\a", true),
      sibling = entry("D:\\ab");
    expect(operationRoots([entry("D:\\a\\b\\c"), folder, sibling])).toEqual([folder, sibling]);
    expect(operationRoots([entry("\\\\wsl$\\test\\A", true), entry("\\\\wsl$\\test\\a\\b")])).toHaveLength(2);
  });
  it("lists each level once up to each root", () => {
    expect(copyPathLevels("D:\\项目\\A\\a.txt")).toEqual([
      "D:\\项目\\A\\a.txt",
      "D:\\项目\\A",
      "D:\\项目",
      "D:\\",
    ]);
    expect(copyPathLevels("\\\\wsl.localhost\\Ubuntu\\home\\Me")).toEqual([
      "\\\\wsl.localhost\\Ubuntu\\home\\Me",
      "\\\\wsl.localhost\\Ubuntu\\home",
      "\\\\wsl.localhost\\Ubuntu",
    ]);
    expect(copyPathLevels("D:\\项目\\")).toEqual(["D:\\项目", "D:\\"]);
    expect(copyPathLevels("\\\\wsl$\\Ubuntu\\home\\Me").map(slashPath)).toEqual(["/home/Me", "/home", "/"]);
    expect(copyPathLevels("/home/alice")).toEqual(["/home/alice", "/home", "/"]);
  });
});
