import { describe, expect, it } from "vitest";

import type { FileIndexStatus } from "../../lib/ipc/bindings";
import { describeFileIndex, indexDetails } from "./file-index-progress";

const base = { rebuilding: false, pendingDirectories: 0, catalogDirectories: 0, savedDirectories: 0, writingDirectories: 0, saveFailed: false };
const volumes = [
  { ...base, driveId: "C", phase: "ready", scannedDirectories: 10, estimatedDirectories: 10 },
  { ...base, driveId: "D", phase: "scanning", scannedDirectories: 30, estimatedDirectories: null },
] satisfies [FileIndexStatus["volumes"][number], FileIndexStatus["volumes"][number]];

const status: FileIndexStatus = {
  administrator: false,
  building: true,
  indexed: 12,
  skipped: 0,
  warning: null,
  revision: 1,
  volumes,
};

describe("file index progress", () => {
  it("only offers one-time elevation while scanning or retrying missed folders", () => {
    expect(indexDetails(status).canAuthorize).toBe(true);
    expect(indexDetails({ ...status, administrator: true }).canAuthorize).toBe(false);
    const idle = { ...status, building: false, volumes: [volumes[0]] };
    expect(indexDetails(idle).canAuthorize).toBe(false);
    expect(indexDetails({ ...idle, skipped: 2 }).canAuthorize).toBe(true);
  });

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
    expect(partial.label).toContain("可检索 · 部分范围未覆盖");
    expect(partial.label).not.toContain("构建失败");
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

describe("index dialog counters", () => {
  const disk = { ...volumes[1], catalogDirectories: 30, savedDirectories: 30 };
  it("only estimates the ring with known totals", () => {
    expect(indexDetails(status).estimate).toBeUndefined();
    expect(indexDetails({ ...status, volumes: [{ ...disk, estimatedDirectories: 60 }] }).estimate).toBe(50);
  });
  it("does not treat writing or a failed flush as a committed snapshot", () => {
    const writing = indexDetails({ ...status, volumes: [{ ...disk, phase: "saving", writingDirectories: 12 }] });
    expect(writing.save).toContain("12 / 30");
    expect(writing.committed).toBe(false);
    expect(writing.writePercent).toBe(40);
    expect(writing.estimate).toBeUndefined();
    expect(indexDetails({ ...status, volumes: [{ ...disk, saveFailed: true }] })).toMatchObject({ committed: false, save: "保存失败" });
  });
  it("keeps partial search, pending work and saved rows distinct", () => {
    const result = indexDetails({ ...status, building: false, skipped: 2, volumes: [{ ...disk, phase: "partial" }] });
    expect(result).toMatchObject({ committed: true, ready: false, save: "已保存 30 个目录", title: "索引部分可用" });
    expect(result.skipped).toContain("2 个目录");
    expect(indexDetails({ ...status, volumes: [{ ...disk, pendingDirectories: 4 }] }).pending).toContain("4 个");
  });
  it("separates manual rebuilding from normal updates", () => {
    expect(indexDetails(status).rebuild).toBe("未在重建");
    expect(indexDetails({ ...status, volumes: [{ ...disk, rebuilding: true }] })).toMatchObject({
      title: "正在重建索引", committed: true, save: "已保存 30 个目录", rebuild: "已扫描 30 个目录",
    });
  });
});
