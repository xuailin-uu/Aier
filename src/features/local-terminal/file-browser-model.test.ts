import { describe, expect, it } from "vitest";

import type { DirectoryEntry } from "../../lib/ipc/bindings";
import {
  displayBrowserPath,
  formatFileSize,
  sortDirectoryEntries,
  summarizeDirectory,
} from "./file-browser-model";

const entries: DirectoryEntry[] = [
  { entryRef: "b", name: "b.txt", displayPath: "/b.txt", isDirectory: false, isSymlink: false, sizeBytes: 1024, modifiedAt: "2026-01-02T00:00:00Z" },
  { entryRef: "folder", name: "src", displayPath: "/src", isDirectory: true, isSymlink: false, sizeBytes: null, modifiedAt: "2026-01-03T00:00:00Z" },
  { entryRef: "a", name: "a.txt", displayPath: "/a.txt", isDirectory: false, isSymlink: false, sizeBytes: 20, modifiedAt: "2026-01-01T00:00:00Z" },
];

describe("文件浏览表格模型", () => {
  it("目录始终优先并支持列排序", () => {
    expect(sortDirectoryEntries(entries, "sizeBytes", "descending").map((entry) => entry.entryRef)).toEqual([
      "folder",
      "b",
      "a",
    ]);
  });

  it("统计当前目录的文件、文件夹和直接文件大小", () => {
    expect(summarizeDirectory(entries)).toEqual({ fileCount: 2, directoryCount: 1, totalBytes: 1044 });
    expect(formatFileSize(119.2 * 1024)).toBe("119.2KB");
  });

  it("将 WSL UNC 转换为用户可读路径", () => {
    expect(displayBrowserPath(String.raw`\\wsl.localhost\Ubuntu\root\project`, "wsl")).toBe("/root/project");
    expect(displayBrowserPath(String.raw`C:\work`, "windows")).toBe(String.raw`C:\work`);
    expect(displayBrowserPath("/home/user/project", "ssh")).toBe("/home/user/project");
  });
});
