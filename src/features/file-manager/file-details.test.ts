import { describe, expect, it, vi } from "vitest";
import type { DirectoryEntry } from "../../lib/ipc/bindings";
import { fileWorkQueue, sizeSummary } from "./file-details";
import { fileTypeLabel, formatModifiedAt, sortFileEntries } from "./model";

const item: DirectoryEntry = {
  entryRef: "file",
  name: "main.ts",
  displayPath: "D:\\main.ts",
  isDirectory: false,
  isHidden: false,
  isSymlink: false,
  modifiedAt: null,
  sizeBytes: 15,
  permissions: null,
  userId: null,
  groupId: null,
};

describe("file directory metadata", () => {
  it("uses local calendar dates for today, yesterday and the new year", () => {
    const now = new Date(2026, 0, 1, 0, 1);
    expect(formatModifiedAt("2026-01-01T00:00:00", now)).toBe("今天 00:00");
    expect(formatModifiedAt("2025-12-31T11:05:00", now)).toBe("昨天 11:05");
    expect(formatModifiedAt("2025-12-30T22:17:00", now)).toBe("2025年12月30日");
    expect(formatModifiedAt("2026-01-02T02:20:00", new Date(2026, 9, 1))).toBe("1月2日");
    expect(formatModifiedAt("invalid", now)).toBe("—");
    expect(formatModifiedAt(null, now)).toBe("—");
  });

  it("prefers the Shell label and falls back cleanly for unknown or extensionless files", () => {
    expect(fileTypeLabel(item, "TypeScript 源文件")).toBe("TypeScript 源文件");
    expect(fileTypeLabel(item)).toBe("TS 文件");
    expect(fileTypeLabel({ ...item, name: ".env" })).toBe("文件");
    expect(fileTypeLabel({ ...item, isSymlink: true })).toBe("链接");
    expect(fileTypeLabel({ ...item, isDirectory: true })).toBe("文件夹");
  });

  it("keeps pending folder sizes last and sorts completed folders without disturbing file order", () => {
    const entries = ["x", "a", "b"].map((entryRef) => ({ ...item, entryRef, isDirectory: true, sizeBytes: null }));
    const sizes = new Map([
      ["a", 400],
      ["b", 300],
    ]);
    expect(sortFileEntries([...entries, item], "sizeAsc", sizes).map((e) => e.entryRef)).toEqual(["b", "a", "x", "file"]);
    expect(sortFileEntries(entries, "sizeDesc", sizes).map((e) => e.entryRef)).toEqual(["a", "b", "x"]);
  });

  it("distinguishes empty, partially scanned and unreadable directories", () => {
    expect(sizeSummary({ sizeBytes: 0, skippedEntries: 0 }).text).toBe("0 B");
    expect(sizeSummary({ sizeBytes: 0, skippedEntries: 1 }).bytes).toBeNull();
    expect(sizeSummary({ sizeBytes: 1024, skippedEntries: 2 }).text).toBe("≥ 1.0 KB");
  });

  it("removes stale queued scans without releasing the in-flight worker early", async () => {
    const queue = fileWorkQueue(1);
    const running = new AbortController();
    const pending = new AbortController();
    const next = new AbortController();
    let release = () => {};
    const first = queue(
      running.signal,
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    const skipped = vi.fn(async () => 2);
    const work = vi.fn(async () => 3);
    const second = queue(pending.signal, skipped);
    const third = queue(next.signal, work);
    running.abort();
    pending.abort();
    await expect(second).rejects.toMatchObject({ name: "AbortError" });
    expect(work).not.toHaveBeenCalled();
    release();
    await first;
    await expect(third).resolves.toEqual(3);
    expect(skipped).not.toHaveBeenCalled();
  });

  it("continues processing after a worker fails", async () => {
    const queue = fileWorkQueue(1);
    const { signal } = new AbortController();
    const failure = queue(signal, async () => {
      throw new Error("拒绝访问");
    });
    const success = queue(signal, async () => 42);
    await expect(failure).rejects.toThrow("拒绝访问");
    await expect(success).resolves.toBe(42);
  });
});
