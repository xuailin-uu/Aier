import { describe, expect, it } from "vitest";

import type { FileIndexStatus } from "../../lib/ipc/bindings";
import { describeFileIndex } from "./file-index-progress";

const volumes = [
  { driveId: "C", phase: "ready", scannedDirectories: 10, estimatedDirectories: 10 },
  { driveId: "D", phase: "scanning", scannedDirectories: 30, estimatedDirectories: null },
] satisfies [FileIndexStatus["volumes"][number], FileIndexStatus["volumes"][number]];

const status: FileIndexStatus = {
  building: true,
  indexed: 12,
  skipped: 0,
  warning: null,
  revision: 1,
  volumes,
};

describe("file index progress", () => {
  it("reports completed volumes when the current scan has no known total", () => {
    const progress = describeFileIndex(status);
    expect(progress.label).toContain("磁盘完成度 50%（1/2）");
    expect(progress.label).toContain("已扫描 40 个目录");
    expect(progress.detail).toContain("D: 扫描目录 · 已扫描 30 个目录");
  });

  it("reports a directory-based estimate and caps it before saving completes", () => {
    const [first, second] = volumes;
    expect(describeFileIndex({
      ...status,
      volumes: [first, { ...second, estimatedDirectories: 90 }],
    }).label).toContain("约 40%");
    expect(describeFileIndex({
      ...status,
      volumes: [first, { ...second, phase: "saving", estimatedDirectories: 20 }],
    }).label).toContain("写入索引快照 · 约 99%");
  });

  it("shows 100% only after all volumes are ready", () => {
    const [first, second] = volumes;
    expect(describeFileIndex({
      ...status,
      building: false,
      volumes: [first, { ...second, phase: "ready" }],
    })).toMatchObject({ label: expect.stringContaining("100% · 已完成"), ready: true });
    const partial = describeFileIndex({
      ...status,
      building: false,
      skipped: 1,
      volumes: [first, { ...second, phase: "partial" }],
    });
    expect(partial.label).toContain("构建不完整");
    expect(partial.label).toContain("1 个目录未完整读取");
    expect(partial.label).not.toContain("100%");
    expect(partial.ready).toBe(false);
  });

  it("keeps an explicit failure after a disk stops scanning", () => {
    const [first, second] = volumes;
    expect(describeFileIndex({
      ...status,
      building: false,
      warning: "D: 索引达到内存预算",
      volumes: [first, { ...second, phase: "failed" }],
    })).toMatchObject({ label: expect.stringContaining("构建失败"), ready: false });
  });
});
