import { describe, expect, it } from "vitest";
import type { DirectoryEntry, FileDrive } from "../../lib/ipc/bindings";
import { defaultTransferDrive, transferBreadcrumbs, transferEntry } from "./transfer-browser-model";

const source: DirectoryEntry = {
  entryRef: "opaque", displayPath: "D:\\1\\a.txt", name: "a.txt", isDirectory: false, isSymlink: false,
  isHidden: false, sizeBytes: 0, modifiedAt: null, permissions: null, userId: null, groupId: null,
};
const server = { directoryRef: "/srv/收 件", displayPath: "/srv/收 件" };

describe("终端双栏文件传输", () => {
  it("上传仅携带本机条目引用和远程目标目录，保留空文件", () => {
    expect(transferEntry("local", source, "remote", server)).toEqual({
      localPath: source.displayPath, localRef: "opaque", remotePath: "/srv/收 件", upload: true, name: "a.txt", sizeBytes: 0, isDirectory: false,
    });
  });
  it("下载目录使用实际服务器源路径和本机目录引用", () => {
    const folder = { ...source, name: "收 件", entryRef: server.directoryRef, isDirectory: true, sizeBytes: null };
    expect(transferEntry("remote", folder, "local", { directoryRef: "target", displayPath: "D:\\1" })).toEqual({
      localPath: "D:\\1", localRef: "target", remotePath: "/srv/收 件", upload: false, name: "收 件", sizeBytes: null, isDirectory: true,
    });
  });
  it("拒绝同栏拖动和符号链接", () => {
    expect(transferEntry("remote", source, "remote", server)).toBeNull();
    expect(transferEntry("local", { ...source, isSymlink: true }, "remote", server)).toBeNull();
  });
  it("每个面包屑指向完整路径，保留远程文件夹名中的反斜杠", () => {
    expect(transferBreadcrumbs("/")).toEqual([{ label: "/", path: "/" }]);
    expect(transferBreadcrumbs("/srv/a\\b/a\\b")).toEqual([
      { label: "/", path: "/" }, { label: "srv", path: "/srv" },
      { label: "a\\b", path: "/srv/a\\b" }, { label: "a\\b", path: "/srv/a\\b/a\\b" },
    ]);
    expect(transferBreadcrumbs("D:\\1\\目录\\").map(crumb => crumb.path)).toEqual(["D:\\", "D:\\1", "D:\\1\\目录"]);
  });
  it("优先使用下载目录，缺少常用位置时选本机磁盘", () => {
    const disk: FileDrive = { kind: "disk", id: "D", label: "D", displayPath: "D:\\", freeBytes: null, totalBytes: null };
    const downloads: FileDrive = { ...disk, kind: "favorite", id: "downloads" };
    expect(defaultTransferDrive([disk, downloads])).toBe(downloads);
    expect(defaultTransferDrive([disk])).toBe(disk);
    expect(defaultTransferDrive([{ ...disk, kind: "wsl" }])).toBeUndefined();
  });
});
