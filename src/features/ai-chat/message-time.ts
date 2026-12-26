import type { AiChatMessage } from "../../lib/ipc/bindings";

const recentDayLimit = 7;
const millisecondsPerDay = 86_400_000;

export function formatElapsedDuration(startedAt: number, now: number): string {
  const elapsed = Number.isFinite(startedAt) && Number.isFinite(now)
    ? Math.max(0, Math.floor((now - startedAt) / 1_000))
    : 0;
  if (elapsed < 60) return `${elapsed}秒`;
  return `${Math.floor(elapsed / 60)}分钟${elapsed % 60}秒`;
}

export function formatToolDuration(durationMs: number): string {
  const elapsed = Number.isFinite(durationMs) ? Math.max(0, Math.floor(durationMs)) : 0;
  if (elapsed < 1_000) return `${elapsed}毫秒`;
  if (elapsed < 60_000) {
    return `${Number((elapsed / 1_000).toFixed(1))}秒`;
  }
  const seconds = Math.floor(elapsed / 1_000);
  return `${Math.floor(seconds / 60)}分钟${seconds % 60}秒`;
}

export function resolveToolDurationMs({
  startedAtMs,
  durationMs,
  running,
  now,
}: {
  startedAtMs: number | null | undefined;
  durationMs: number | null | undefined;
  running: boolean;
  now: number;
}): number | null {
  if (durationMs !== null && durationMs !== undefined && Number.isFinite(durationMs)) {
    return Math.max(0, durationMs);
  }
  if (running && startedAtMs !== null && startedAtMs !== undefined
    && Number.isFinite(startedAtMs) && Number.isFinite(now)) {
    return Math.max(0, now - startedAtMs);
  }
  return null;
}

export function replyGenerationStart(reply: AiChatMessage, previous?: AiChatMessage): string {
  // Older regenerations refreshed only the paired prompt. Steering inputs can arrive mid-run.
  if (previous?.role !== "user" || previous.isSteering || previous.contextCompression
    || previous.conversationId !== reply.conversationId || previous.sequence + 1 !== reply.sequence
    || previous.generationKind !== reply.generationKind || previous.createdAt === reply.createdAt) {
    return reply.createdAt;
  }
  const sentAt = Date.parse(previous.createdAt);
  return sentAt > Date.parse(reply.createdAt) && sentAt <= Date.parse(reply.updatedAt)
    ? previous.createdAt
    : reply.createdAt;
}

export function processingStartedAt(
  liveStartedAt: number | undefined,
  createdAt: string | undefined,
): number | null {
  if (liveStartedAt !== undefined && Number.isFinite(liveStartedAt)) return liveStartedAt;
  const persistedStartedAt = createdAt ? Date.parse(createdAt) : Number.NaN;
  return Number.isFinite(persistedStartedAt) ? persistedStartedAt : null;
}

export function formatProcessingDuration({
  liveStartedAt,
  createdAt,
  updatedAt,
  running,
  now,
}: {
  liveStartedAt: number | undefined;
  createdAt: string | undefined;
  updatedAt: string | undefined;
  running: boolean;
  now: number;
}): string | null {
  const startedAt = processingStartedAt(liveStartedAt, createdAt);
  if (startedAt === null) return null;
  const persistedEnd = updatedAt ? Date.parse(updatedAt) : Number.NaN;
  const endedAt = !running && Number.isFinite(persistedEnd) ? persistedEnd : now;
  return formatElapsedDuration(startedAt, endedAt);
}
const weekdayLabels = [
  "星期日",
  "星期一",
  "星期二",
  "星期三",
  "星期四",
  "星期五",
  "星期六",
] as const;

function localDayOrdinal(date: Date): number {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / millisecondsPerDay;
}

function timeLabel(date: Date): string {
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}

export function formatMessageDateTime(value: string, now: Date = new Date()): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime()) || Number.isNaN(now.getTime())) return "";

  const time = timeLabel(date);
  const dayDifference = localDayOrdinal(now) - localDayOrdinal(date);

  if (dayDifference === 0) return time;
  if (dayDifference > 0 && dayDifference <= recentDayLimit) {
    return `${weekdayLabels[date.getDay()]} ${time}`;
  }

  return `${date.getMonth() + 1}月${date.getDate()}日 ${time}`;
}
