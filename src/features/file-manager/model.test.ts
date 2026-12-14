import { describe, expect, it } from "vitest";

import {
  EVERYTHING_SEARCH_DEBOUNCE_MS,
  FORCED_GRID_ENTRY_LIMIT,
  LARGE_ICON_ENTRY_LIMIT,
  acceptsEverythingResponse,
  canLoadMoreEverything,
  formatFileSize,
  nextEverythingOffset,
  pathBreadcrumbs,
  resolveFileView,
  sandboxedHtmlDocument,
  sortFileEntries,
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

  it("sorts files without mutating the directory-first source list", () => {
    const entries = [
      { entryRef: "small", name: "small.txt", displayPath: "C:\\small.txt", isDirectory: false, isSymlink: false, isHidden: false, sizeBytes: 10, modifiedAt: "2026-01-01T00:00:00Z", permissions: null, userId: null, groupId: null },
      { entryRef: "folder", name: "Folder", displayPath: "C:\\Folder", isDirectory: true, isSymlink: false, isHidden: false, sizeBytes: null, modifiedAt: "2025-01-01T00:00:00Z", permissions: null, userId: null, groupId: null },
      { entryRef: "large", name: "large.txt", displayPath: "C:\\large.txt", isDirectory: false, isSymlink: false, isHidden: false, sizeBytes: 20, modifiedAt: "2026-02-01T00:00:00Z", permissions: null, userId: null, groupId: null },
    ];

    expect(sortFileEntries(entries, "sizeDesc").map((entry) => entry.entryRef)).toEqual([
      "folder",
      "large",
      "small",
    ]);
    expect(sortFileEntries(entries, "modifiedAsc").map((entry) => entry.entryRef)).toEqual([
      "folder",
      "small",
      "large",
    ]);
    expect(entries.map((entry) => entry.entryRef)).toEqual(["small", "folder", "large"]);
  });

  it("injects a restrictive policy into rendered webpage previews", () => {
    const document = sandboxedHtmlDocument("<html><head><title>Preview</title></head><body>OK</body></html>");
    expect(document).toContain("Content-Security-Policy");
    expect(document).toContain("default-src 'none'");
    expect(document).toContain("form-action 'none'");
    expect(document.indexOf("Content-Security-Policy")).toBeLessThan(document.indexOf("<title>"));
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
      partial: false, elapsedMs: 4,
    };

    expect(nextEverythingOffset(page)).toBe(768);
    expect(canLoadMoreEverything(page, false)).toBe(true);
    expect(canLoadMoreEverything(page, true)).toBe(false);
    expect(canLoadMoreEverything({ ...page, items: Array(10_240).fill(page.items[0]) }, false)).toBe(false);
  });
});
