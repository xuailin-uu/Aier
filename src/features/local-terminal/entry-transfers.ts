import { Channel } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { commands, type TerminalEntryAction, type TerminalEntryProgress, type TerminalEntryTransferRequest } from "../../lib/ipc/bindings";
import { AppCommandError, commandData, errorMessage } from "./ipc";
import type { TransferEntry } from "./transfer-browser-model";

type Action = Exclude<TerminalEntryAction, "ack">;
type Phase = "queued" | "held" | "starting" | "preparing" | "running" | "paused" | "stopping" | "completed" | "cancelled" | "failed";

export type EntryTransfer = {
  request: TerminalEntryTransferRequest;
  host: string;
  name: string;
  phase: Phase;
  pending?: Action;
  localPath: string;
  outputPath?: string;
  started?: number;
  ended?: number;
  done: number;
  total: number | null;
  speed: number;
  detail?: string;
  metadataBytes: number;
  lastSample?: { time: number; bytes: number };
};

const metadataBudget = 65_536 * 40;

export function finished(job: EntryTransfer) {
  return job.ended !== undefined;
}

export function paused(job: EntryTransfer) {
  return job.phase === "paused" || job.phase === "held";
}

export function transferPaths({ request, name, localPath, outputPath }: EntryTransfer) {
  if (request.upload) {
    return { local: localPath, remote: outputPath ?? request.remotePath.replace(/\/$/, "") + "/" + name };
  }
  return { local: outputPath ?? localPath.replace(/[\\/]$/, "") + "\\" + name, remote: request.remotePath };
}

export async function openDownloadFolder(job: EntryTransfer) {
  if (job.request.upload || job.phase !== "completed") return;
  try {
    await commandData(commands.revealEntry({ entryRef: job.request.localRef, openDirectory: true }));
  } catch (error) {
    toast.error("无法打开下载文件夹", { description: errorMessage(error) });
  }
}

export class EntryTransfers {
  constructor(private readonly onCompleted?: (sessionId: string) => void) {}

  private jobs: EntryTransfer[] = [];
  private listeners = new Set<() => void>();
  private revision = 0;
  historyTrimmed = false;

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  snapshot = () => this.jobs;
  activeCount = () => this.jobs.filter(job => !finished(job)).length;
  completedRevision = () => this.revision;

  private publish() {
    this.jobs = [...this.jobs];
    for (const listener of this.listeners) listener();
  }

  enqueue(sessionId: string, host: string, entry: TransferEntry) {
    const metadataBytes = JSON.stringify([sessionId, host, entry]).length * 2 + 256;
    const used = this.jobs.reduce((sum, job) => sum + (finished(job) ? 0 : job.metadataBytes), 0);
    if (used + metadataBytes > metadataBudget) {
      toast.warning("传输队列已满，请在任务结束后重新拖入");
      return;
    }
    const { name, sizeBytes, localPath, ...paths } = entry;
    const request = { ...paths, transferId: crypto.randomUUID(), sessionId };
    this.jobs = [{ request, host, name, metadataBytes, localPath, phase: "queued", done: 0, total: sizeBytes, speed: 0 }, ...this.jobs];
    this.advance(sessionId);
  }

  private trimHistory() {
    const history = this.jobs.filter(finished).sort((a, b) => b.ended! - a.ended!);
    let bytes = 0;
    for (const [index, job] of history.entries()) {
      bytes += job.metadataBytes + (job.outputPath?.length ?? job.detail?.length ?? 0) * 2;
      if (bytes <= metadataBudget) continue;
      const removed = new Set(history.slice(index));
      this.jobs = this.jobs.filter(item => !removed.has(item));
      this.historyTrimmed = true;
      break;
    }
  }

  private startNext(sessionId: string) {
    const session = this.jobs.filter(job => job.request.sessionId === sessionId && !finished(job));
    if (session.every(job => job.phase === "queued" || job.phase === "held")) {
      const next = session.reverse().find(job => job.phase === "queued");
      if (next) void this.run(next);
    }
  }

  private advance(sessionId: string) {
    this.startNext(sessionId);
    this.publish();
  }

  private finish(job: EntryTransfer, phase: "completed" | "cancelled" | "failed", detail?: string) {
    job.phase = phase;
    job.ended = Date.now();
    if (detail) job.detail = detail;
    delete job.pending;
    delete job.lastSample;
    if (phase === "completed") {
      this.revision++;
      this.onCompleted?.(job.request.sessionId);
    }
    this.trimHistory();
    this.advance(job.request.sessionId);
  }

  disconnect(sessionId: string) {
    const waiting = this.jobs.filter(job => job.request.sessionId === sessionId && (job.phase === "held" || job.phase === "queued"));
    if (!waiting.length) return;
    for (const job of waiting) {
      job.phase = "failed";
      job.detail = "SSH 连接已断开";
      job.ended = Date.now();
    }
    this.trimHistory();
    this.publish();
  }

  clear(job?: EntryTransfer) {
    if (!job) this.historyTrimmed = false;
    this.jobs = this.jobs.filter(item => !finished(item) || (job && item !== job));
    this.publish();
  }

  controlAll(action: Action) {
    const resume = new Set<string>();
    for (const job of this.jobs) {
      if (finished(job)) continue;
      if (job.phase !== "queued" && job.phase !== "held") {
        if (action === "cancel" || paused(job) === (action === "resume")) this.control(job, action);
      } else if (action === "cancel") {
        job.phase = "cancelled";
        job.ended = Date.now();
      } else {
        job.phase = action === "resume" ? "queued" : "held";
        if (action === "resume") resume.add(job.request.sessionId);
      }
    }
    for (const id of resume) this.startNext(id);
    if (action === "cancel") this.trimHistory();
    this.publish();
  }

  control(job: EntryTransfer, action: Action) {
    if (finished(job) || job.pending || job.phase === "stopping") return;
    if (job.phase === "queued" || job.phase === "held") {
      if (action === "cancel") return this.finish(job, "cancelled");
      job.phase = action === "pause" ? "held" : "queued";
      this.advance(job.request.sessionId);
      return;
    }
    job.pending = action;
    if (job.phase !== "starting") void this.send(job, action);
    this.publish();
  }

  private async send(job: EntryTransfer, action: Action) {
    const { sessionId, transferId } = job.request;
    try {
      await commandData(commands.controlTerminalEntry({ sessionId, transferId, action }));
      if (finished(job)) return;
      job.phase = action === "cancel" ? "stopping" : action === "pause" ? "paused" : "running";
      job.speed = 0;
      if (action === "resume") job.lastSample = { time: performance.now(), bytes: job.done };
    } catch (error) {
      if (!finished(job)) toast.error("未能控制传输", { description: errorMessage(error) });
    } finally {
      delete job.pending;
      this.publish();
    }
  }

  private async run(job: EntryTransfer) {
    job.phase = "starting";
    job.started = Date.now();
    const { sessionId, transferId } = job.request;
    job.lastSample = { time: performance.now(), bytes: 0 };
    const channel = new Channel<TerminalEntryProgress>(progress => {
      if (finished(job)) return;
      void commands.controlTerminalEntry({ sessionId, transferId, action: "ack" }).catch(() => {});
      if (job.phase === "starting") {
        job.phase = progress.totalBytes === null ? "preparing" : "running";
        if (job.pending) void this.send(job, job.pending);
      } else if (job.phase === "preparing") {
        job.phase = "running";
      }
      job.total = progress.totalBytes ?? job.total;
      job.done = progress.doneBytes;
      const now = performance.now();
      const sample = job.lastSample;
      if (sample && now - sample.time >= 250 && job.phase === "running") {
        job.speed = (job.done - sample.bytes) * 1000 / (now - sample.time);
        job.lastSample = { time: now, bytes: job.done };
      }
      this.publish();
    });
    try {
      const result = await commandData(commands.transferTerminalEntry(job.request, channel));
      job.done = job.total = result.doneBytes;
      job.outputPath = result.outputPath;
      this.finish(job, "completed");
    } catch (error) {
      const code = error instanceof AppCommandError ? error.detail.code : undefined;
      if (code === "ssh.transfer_cancelled" || code === "ssh.transfer_cancelled_cleanup_pending") {
        this.finish(job, "cancelled", code === "ssh.transfer_cancelled" ? undefined : errorMessage(error));
      } else {
        this.finish(job, "failed", errorMessage(error));
        toast.error("文件传输失败", { description: job.name + " · " + job.detail });
      }
    }
  }
}
