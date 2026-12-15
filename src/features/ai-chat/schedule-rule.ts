import type { AiScheduleRule } from "../../lib/ipc/bindings";

export const weekdays = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
export const pad = (n: number) => String(n).padStart(2, "0");
export function localDate(value: Date) {
  return [value.getFullYear(), pad(value.getMonth() + 1), pad(value.getDate())].join("-");
}
export function ruleLabel(rule: AiScheduleRule) {
  switch (rule.kind) {
    case "once": return `${rule.date} ${rule.time}（仅一次）`;
    case "hourly": return `每小时 ${pad(rule.minute)} 分`;
    case "daily": return `每天 ${rule.time}`;
    case "workdays": return `工作日 ${rule.time}`;
    case "weekly": return `每周${rule.weekdays.map(day => weekdays[day - 1]?.slice(1)).join("、")} ${rule.time}`;
    case "monthly": return `每月 ${rule.day} 日 ${rule.time}`;
    case "yearly": return `每年 ${rule.month} 月 ${rule.day} 日 ${rule.time}`;
  }
}
export function nextLabel(iso: string, now = new Date()) {
  const date = new Date(iso);
  const tomorrow = new Date(now);
  tomorrow.setDate(now.getDate() + 1);
  const day = localDate(date);
  const label = day === localDate(now) ? "今天" : day === localDate(tomorrow) ? "明天" : day;
  return `${label} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
