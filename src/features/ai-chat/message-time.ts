const recentDayLimit = 7;
const millisecondsPerDay = 86_400_000;

export function formatElapsedDuration(startedAt: number, now: number): string {
  const elapsed = Number.isFinite(startedAt) && Number.isFinite(now)
    ? Math.max(0, Math.floor((now - startedAt) / 1_000))
    : 0;
  return `${Math.floor(elapsed / 60)}分钟${elapsed % 60}秒`;
}

export function formatProcessedDuration(duration: string): string {
  return `已处理 ${duration}`;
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
