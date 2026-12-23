import type { FileIndexPhase, FileIndexStatus } from "../../lib/ipc/bindings";

const labels: Record<FileIndexPhase, string> = {
  queued: "等待扫描",
  loadingSnapshot: "加载快照",
  replayingJournal: "核对磁盘变更",
  enumeratingMft: "枚举文件记录",
  scanning: "扫描目录",
  saving: "写入索引快照",
  ready: "已完成",
  partial: "数据不完整",
  failed: "构建失败",
};

const phaseOrder: readonly FileIndexPhase[] = [
  "saving", "loadingSnapshot", "replayingJournal", "enumeratingMft", "scanning", "queued",
];

export function describeFileIndex(status: FileIndexStatus): { label: string; detail: string; ready: boolean } {
  const volumes = status.volumes;
  const files = `${status.indexed.toLocaleString()} 项`;
  const skipped = status.skipped ? ` · ${status.skipped.toLocaleString()} 个目录未完整读取` : "";
  const detail = volumes.map((volume) => {
    const scanned = volume.scannedDirectories.toLocaleString();
    const estimate = volume.estimatedDirectories?.toLocaleString();
    const count = estimate ? `${scanned} / 约 ${estimate} 个目录` : `已扫描 ${scanned} 个目录`;
    return `${volume.driveId}: ${labels[volume.phase]} · ${count}`;
  }).join("\n");
  const readyCount = volumes.filter((volume) => volume.phase === "ready").length;
  const ready = volumes.length > 0 && readyCount === volumes.length;
  const diskCompletion = volumes.length
    ? `磁盘完成度 ${Math.floor((readyCount / volumes.length) * 100)}%（${readyCount}/${volumes.length}）`
    : "";

  if (!status.building) {
    const result = ready ? "100% · 已完成"
      : volumes.some((volume) => volume.phase === "failed") ? "构建失败"
      : volumes.length ? "构建不完整" : "未找到可访问的本机磁盘";
    const completion = !ready && diskCompletion ? ` · ${diskCompletion}` : "";
    return { label: `本地索引 · ${result}${completion} · ${files}${skipped}`, detail, ready };
  }
  if (!volumes.length) {
    return { label: "本地索引 · 正在识别磁盘…", detail, ready };
  }

  const phase = phaseOrder.find((pending) => volumes.some((volume) => volume.phase === pending));
  const stage = phase ? labels[phase] : "构建中";
  const scanned = volumes.reduce((sum, volume) => sum + volume.scannedDirectories, 0);
  let total = 0;
  let done = 0;
  let canEstimate = true;
  for (const volume of volumes) {
    const estimate = volume.estimatedDirectories;
    if (volume.phase === "ready") {
      const count = Math.max(1, volume.scannedDirectories, estimate ?? 0);
      total += count;
      done += count;
    } else if (estimate != null && estimate > 0) {
      total += estimate;
      done += Math.min(volume.scannedDirectories, estimate);
    } else {
      canEstimate = false;
    }
  }
  const percent = canEstimate
    ? `约 ${Math.min(99, Math.floor((done / total) * 100))}%`
    : diskCompletion;
  return { label: `本地索引 · ${stage} · ${percent} · 已扫描 ${scanned.toLocaleString()} 个目录`, detail, ready };
}
