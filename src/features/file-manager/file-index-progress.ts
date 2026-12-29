import type { FileIndexPhase, FileIndexStatus } from "../../lib/ipc/bindings";

export const labels: Record<FileIndexPhase, string> = {
  queued: "等待扫描",
  loadingSnapshot: "加载快照",
  replayingJournal: "核对磁盘变更",
  enumeratingMft: "枚举文件记录",
  scanning: "扫描目录",
  saving: "写入索引快照",
  ready: "已完成",
  partial: "部分范围未覆盖",
  failed: "构建失败",
};

const phaseOrder: readonly FileIndexPhase[] = [
  "saving", "loadingSnapshot", "replayingJournal", "enumeratingMft", "scanning", "queued",
];

export function describeFileIndex(status: FileIndexStatus): { label: string; detail: string; ready: boolean; estimate?: number } {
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
      : !volumes.length ? "未找到可访问的本机磁盘"
      : status.indexed ? "可检索 · 部分范围未覆盖" : "部分范围未覆盖";
    return { label: `本地索引 · ${result} · ${files}${skipped}`, detail, ready };
  }
  if (!volumes.length) {
    return { label: "本地索引 · 正在识别磁盘…", detail, ready };
  }

  const phase = phaseOrder.find((pending) => volumes.some((volume) => volume.phase === pending));
  const stage = phase === "scanning" && status.indexed > 0
    ? `核对目录 · 已可检索 ${files}` : phase ? labels[phase] : "构建中";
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
  const estimate = total ? Math.min(99, Math.floor((done / total) * 100)) : 0;
  const percent = canEstimate
    ? `约 ${estimate}%`
    : diskCompletion;
  return { ...(canEstimate ? { estimate } : {}), label: `本地索引 · ${stage} · ${percent} · 已扫描 ${scanned.toLocaleString()} 个目录`, detail, ready };
}

const count = (value: number) => value.toLocaleString("zh-CN");

export function indexDetails(status: FileIndexStatus) {
  const { volumes, building, skipped } = status;
  const progress = describeFileIndex(status);
  const ready = progress.ready;
  const estimate = volumes.some((disk) => disk.phase === "scanning") ? progress.estimate : undefined;
  const sum = (field: "scannedDirectories" | "pendingDirectories" | "savedDirectories" | "catalogDirectories") =>
    volumes.reduce((total, disk) => total + disk[field], 0);
  const rebuilding = volumes.some((disk) => disk.rebuilding);
  const failed = volumes.some((disk) => disk.phase === "failed");
  const saving = volumes.filter((disk) => disk.phase === "saving");
  const phase = phaseOrder.find((step) => volumes.some((disk) => disk.phase === step));
  const title = rebuilding ? "正在重建索引" : building ? "正在更新索引"
    : failed ? "索引未完成" : ready ? "索引已就绪" : status.indexed ? "索引部分可用" : "索引不可用";
  const pending = sum("pendingDirectories");
  const scanned = count(sum("scannedDirectories"));
  const saved = sum("savedDirectories");
  const saveError = volumes.some((disk) => disk.saveFailed);
  const committed = !saveError && !saving.length && saved > 0
    && volumes.every((disk) => disk.savedDirectories === disk.catalogDirectories);
  const written = saving.reduce((total, disk) => total + disk.writingDirectories, 0);
  const writingTotal = saving.reduce((total, disk) => total + disk.catalogDirectories, 0);
  const writePercent = !saveError && writingTotal ? Math.min(100, Math.floor(written * 100 / writingTotal)) : undefined;
  const save = saveError ? "保存失败" : saving.length
    ? (writingTotal ? `正在写入 ${count(written)} / ${count(writingTotal)} 个目录` : "正在写入")
    : saved ? `已保存 ${count(saved)} 个目录` : "等待保存";
  return {
    title, estimate, writePercent, ready, rebuilding, committed, save, saveError,
    canAuthorize: !status.administrator && (skipped > 0 || volumes.some((disk) => disk.phase === "scanning")),
    items: `已索引 ${count(status.indexed)} 项`,
    update: rebuilding ? "重建中" : phase === "scanning" && status.indexed && !saving.length
      ? "核对目录变更" : phase ? labels[phase] : title,
    rebuild: rebuilding ? `已扫描 ${scanned} 个目录` : "未在重建",
    read: estimate != null ? `约 ${estimate}% · 已扫描 ${scanned} 个目录` : `已扫描 ${scanned} 个目录`,
    pending: pending ? `待处理 ${count(pending)} 个扫描任务` : undefined,
    skipped: skipped && failed ? `${count(skipped)} 个目录未完整读取。` : skipped ? `${count(skipped)} 个目录未完整读取，已跳过，稍后自动重试。` : undefined,
  };
}
