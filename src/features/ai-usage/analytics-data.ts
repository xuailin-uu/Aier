import { useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { trimPageResults } from "../../lib/page-query-cache";
import { usageKey } from "./usage-cache";

import {
  commands,
  type AiUsageAnalyticsResponse,
  type AiUsageLogDetail,
  type AiUsageLogItem,
  type AiUsageLogPage,
  type AiUsageLogQuery,
  type AiUsageQuery,
  type AiUsageRange,
} from "../../lib/ipc/bindings";

export type {
  AiUsageAnalyticsResponse,
  AiUsageLogDetail,
  AiUsageLogItem,
  AiUsageLogPage,
  AiUsageLogQuery,
  AiUsageQuery,
  AiUsageRange,
};

export const usageRangeOptions: readonly { value: Extract<AiUsageRange, string>; label: string }[] = [
  { value: "today", label: "今日" },
  { value: "days7", label: "近 7 天" },
  { value: "days30", label: "近 30 天" },
  { value: "all", label: "全部" },
];

export function useAiUsageAnalytics(query: AiUsageQuery, enabled = true) {
  return useQuery({
    gcTime: 60_000,
    queryKey: usageKey("analytics", query),
    enabled: enabled && isTauri(),
    queryFn: async ({ client, queryKey }) => {
      trimPageResults(client, [queryKey[0]]);
      const result = await commands.getAiUsageAnalytics(query);
      if (result.status === "error") throw new Error(result.error.message);
      return result.data;
    },
  });
}

export function useAiUsageLogs(query: AiUsageLogQuery, enabled = true) {
  return useQuery({
    gcTime: query.search ? 0 : 60_000,
    queryKey: usageKey("logs", query),
    enabled: enabled && isTauri(),
    queryFn: async ({ client, queryKey }) => {
      trimPageResults(client, [queryKey[0]]);
      const result = await commands.listAiUsageLogs(query);
      if (result.status === "error") throw new Error(result.error.message);
      return result.data;
    },
  });
}

export type UsageLogSelection = Pick<AiUsageLogItem, "id" | "isLegacy">;

export function useAiUsageLogDetail(item: UsageLogSelection | null, enabled = true) {
  return useQuery({
    gcTime: 0,
    queryKey: ["ai-usage-log-detail", item?.id, item?.isLegacy],
    enabled: enabled && Boolean(item) && isTauri(),
    queryFn: async () => {
      if (!item) throw new Error("日志项为空");
      const result = await commands.getAiUsageLogDetail(item.id, item.isLegacy);
      if (result.status === "error") throw new Error(result.error.message);
      return result.data;
    },
  });
}

export function formatUsageRate(value: number | null, unit: "RPM" | "TPM"): string {
  if (value === null || !Number.isFinite(value)) return "—";
  if (value > 0 && value < 0.01) return `<0.01 ${unit}`;
  return `${value.toLocaleString(undefined, { maximumFractionDigits: 2 })} ${unit}`;
}

export function modelCallBreakdown({ summary, range }: AiUsageAnalyticsResponse): string {
  const days = range === "days7" ? 7 : range === "days30" ? 30 : null;
  if (days) return `日均 ${(summary.modelCalls / days).toFixed(1)} 次`;
  return `Agent ${summary.agentModelCalls} · 对话 ${summary.chatModelCalls}`;
}

export function formatTokenTotal(input: number | null, output: number | null): string {
  return formatTokenCount(input === null || output === null ? null : input + output);
}

export function formatTokenCount(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(2)}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}K`;
  return Math.round(value).toLocaleString();
}

export function formatExactCount(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return Math.round(value).toLocaleString();
}

export function formatLatencyMs(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return "—";
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)}s`;
  return `${Math.round(ms)}ms`;
}

export function formatPercent(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return `${value.toFixed(1)}%`;
}

export function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}/${pad(date.getMonth() + 1)}/${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function sourceLabel(source: string): string {
  switch (source) {
    case "agent": return "Agent";
    case "chat": return "对话";
    case "summary": return "摘要";
    case "title": return "标题";
    case "translation": return "翻译";
    case "image": return "生图";
    case "test": return "探测";
    default: return source;
  }
}

export function outcomeLabel(outcome: string): string {
  switch (outcome) {
    case "completed": return "成功";
    case "failed": return "失败";
    case "cancelled": return "已取消";
    case "streaming": return "运行中";
    default: return outcome;
  }
}

export function statusTone(status: number | null | undefined): "success" | "warning" | "error" | "muted" {
  if (status === null || status === undefined) return "muted";
  if (status >= 200 && status < 300) return "success";
  if (status === 429 || (status >= 400 && status < 500)) return "warning";
  if (status >= 500) return "error";
  return "muted";
}

export function latencyTone(ms: number | null | undefined): "good" | "warn" | "slow" | "muted" {
  if (ms === null || ms === undefined) return "muted";
  if (ms <= 1000) return "good";
  if (ms <= 2500) return "warn";
  return "slow";
}

type CallPayload = Pick<AiUsageLogDetail, "responseBody" | "failureMessage"> & {
  item: Pick<AiUsageLogItem, "isLegacy" | "outcome" | "statusCode" | "errorCode" | "inputTokens" | "outputTokens">;
};

export function usageResponseJson({ item, responseBody, failureMessage }: CallPayload): string {
  if (responseBody?.trim()) {
    try {
      return JSON.stringify(JSON.parse(responseBody), null, 2);
    } catch {
      // A truncated response is still useful. Keep it copyable as valid JSON.
    }
  }
  return JSON.stringify({
    source: item.isLegacy ? "message" : "call_log",
    status: item.outcome,
    http_status: item.statusCode,
    error: item.errorCode || failureMessage ? { code: item.errorCode, message: failureMessage } : null,
    usage: { input_tokens: item.inputTokens, output_tokens: item.outputTokens },
    ...(responseBody && { body: responseBody }),
  }, null, 2);
}
