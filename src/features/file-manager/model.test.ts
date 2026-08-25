import { describe, expect, it } from "vitest";

import {
  EVERYTHING_SEARCH_DEBOUNCE_MS,
  FORCED_GRID_ENTRY_LIMIT,
  LARGE_ICON_ENTRY_LIMIT,
  acceptsEverythingResponse,
  canLoadMoreEverything,
  fileExtension,
  formatFileSize,
  nextEverythingOffset,
  pathBreadcrumbs,
  resolveFileView,
} from "./model";

describe("file manager model", () => {
  it("uses large icons only for small directories in automatic mode", () => {
    expect(resolveFileView("auto", LARGE_ICON_ENTRY_LIMIT)).toBe("grid");
    expect(resolveFileView("auto", LARGE_ICON_ENTRY_LIMIT + 1)).toBe("list");
  });

  it("bounds a forced grid before it becomes an unbounded DOM list", () => {
    expect(resolveFileView("grid", FORCED_GRID_ENTRY_LIMIT)).toBe("grid");
    expect(resolveFileView("grid", FORCED_GRID_ENTRY_LIMIT + 1)).toBe("list");
  });

  it("formats names and sizes for dense file rows", () => {
    expect(fileExtension("archive.tar.gz")).toBe("gz");
    expect(fileExtension("README")).toBe("");
    expect(formatFileSize(1_536)).toBe("1.5 KB");
    expect(formatFileSize(null)).toBe("—");
  });

  it("builds full-width clickable Windows path segments", () => {
    expect(pathBreadcrumbs("C:\\Users\\Codex\\Documents")).toEqual([
      { label: "C:", path: "C:\\" },
      { label: "Users", path: "C:\\Users" },
      { label: "Codex", path: "C:\\Users\\Codex" },
      { label: "Documents", path: "C:\\Users\\Codex\\Documents" },
    ]);
    expect(pathBreadcrumbs("\\\\server\\share\\folder")).toEqual([
      { label: "\\\\server\\share", path: "\\\\server\\share" },
      { label: "folder", path: "\\\\server\\share\\folder" },
    ]);
  });

  it("uses the required debounce and ignores stale Everything responses", () => {
    expect(EVERYTHING_SEARCH_DEBOUNCE_MS).toBe(150);
    expect(acceptsEverythingResponse(4, 4)).toBe(true);
    expect(acceptsEverythingResponse(3, 4)).toBe(false);
  });

  it("keeps virtual pagination within the 40-page item budget", () => {
    const page = {
      requestId: "request",
      items: Array.from({ length: 256 }, (_, index) => ({
        driveId: "C",
        name: `item-${index}`,
        displayPath: `C:\\item-${index}`,
        parentPath: "C:\\",
        isDirectory: false,
        isSymlink: false,
        sizeBytes: null,
        modifiedAt: null,
      })),
      totalCount: 1_000,
      offset: 512,
      hasMore: true,
      elapsedMs: 4,
    };

    expect(nextEverythingOffset(page)).toBe(768);
    expect(canLoadMoreEverything(page, false)).toBe(true);
    expect(canLoadMoreEverything(page, true)).toBe(false);
    expect(canLoadMoreEverything({ ...page, items: Array(10_240).fill(page.items[0]) }, false)).toBe(false);
  });
});
