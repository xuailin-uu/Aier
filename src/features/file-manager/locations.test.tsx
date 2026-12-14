import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { FileDrive } from "../../lib/ipc/bindings";
import { FileLocationOverview, FileSidebar } from "./FileLocations";
import { diskSpace, favoriteLocations } from "./locations";

const gb = 1024 ** 3;
const disk: FileDrive = {
  kind: "disk",
  id: "D",
  label: "Data (D:)",
  displayPath: "D:\\",
  freeBytes: 113 * gb,
  totalBytes: 652 * gb,
};
const wsl: FileDrive = {
  kind: "wsl",
  id: "wsl:Ubuntu",
  label: "Ubuntu",
  displayPath: "\\\\wsl.localhost\\Ubuntu",
  freeBytes: null,
  totalBytes: null,
};
const desktop: FileDrive = { ...wsl, kind: "favorite", id: "desktop", label: "桌面", displayPath: "D:\\Desktop" };
const user: FileDrive = { ...wsl, kind: "profile", id: "profile", label: "Alice", displayPath: "C:\\Users\\Alice" };
const drives = [disk, user, desktop, wsl];
const props = {
  section: "home" as const,
  drives,
  currentPath: undefined,
  favorites: favoriteLocations(drives, [desktop.displayPath]),
  showHidden: false,
  onOpen: vi.fn(),
  onSection: vi.fn(),
  onRemove: vi.fn(),
};

describe("file manager home and navigation", () => {
  it("displays available space and measures the used portion", () => {
    expect(diskSpace(disk)?.summary).toBe("113 GB 可用，共 652 GB");
    expect(diskSpace(disk)?.used).toBeCloseTo(82.67, 2);
    expect(diskSpace({ ...disk, freeBytes: 0 })?.used).toBe(100);
    expect(diskSpace({ ...disk, freeBytes: disk.totalBytes })?.used).toBe(0);
  });
  it("does not invent a capacity for unavailable, empty or invalid volumes", () => {
    for (const value of [wsl, { ...disk, kind: "wsl" as const }, { ...disk, totalBytes: 0 }, { ...disk, freeBytes: -1 }, { ...disk, totalBytes: 5 }]) {
      expect(diskSpace(value)).toBeNull();
    }
  });
  it("orders the four navigation sections and exposes expand controls without opening a folder", () => {
    const html = renderToStaticMarkup(<FileSidebar {...props} />);
    const indexes = ["主页", "收藏夹", "回收站", "此电脑", "Alice", "Data (D:)", "Ubuntu"].map((value) =>
      html.indexOf(value),
    );
    expect(indexes.every((index) => index >= 0)).toBe(true);
    expect(indexes).toEqual([...indexes].sort((a, b) => a - b));
    expect(html).toContain('aria-label="展开Data (D:)"');
    expect(props.onOpen).not.toHaveBeenCalled();
  });
  it("shows WSL and local drives on home and the user profile on This PC", () => {
    const home = renderToStaticMarkup(<FileLocationOverview {...props} />);
    expect(home).toContain("桌面");
    expect(home).toContain("Data (D:)");
    expect(home).toContain("Ubuntu");
    expect(home).not.toContain("Alice");
    const computer = renderToStaticMarkup(<FileLocationOverview {...props} section="computer" />);
    expect(computer).toContain("Alice");
    expect(computer).not.toContain("桌面");
  });
  it("preserves distinct same-named directories and deduplicates the standard locations", () => {
    const items = favoriteLocations(drives, ["D:\\Desktop", "D:\\A\\项目", "D:\\B\\项目", "d:\\desktop\\"]);
    expect(items.map((item) => item.label)).toEqual(["桌面", "项目", "项目"]);
  });
  it("only offers pinned directories on known drives and preserves WSL case", () => {
    expect(favoriteLocations(drives, [])).toEqual([]);
    const pins = [
      "\\\\wsl$\\Ubuntu\\home\\A",
      "\\\\wsl.localhost\\Ubuntu\\home\\a",
      "D:\\work",
      "\\\\server\\share",
      "X:\\work",
      "\\\\wsl$\\Ubuntu2\\home",
    ];
    expect(favoriteLocations(drives, pins).map((item) => [item.driveId, item.label])).toEqual([
      ["wsl:Ubuntu", "A"],
      ["wsl:Ubuntu", "a"],
      ["D", "work"],
    ]);
  });
});
