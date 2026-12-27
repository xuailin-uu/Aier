import { useTerminalVisibility } from "./use-terminal-visibility";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { createPortal } from "react-dom";
import {
  Clock,
  Cpu,
  Gauge,
  HardDrive,
  MemoryStick,
  Monitor,
  Server,
  type LucideIcon,
  User,
} from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { commands, type SshSessionMetrics } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";
import { SshProcessPopover } from "./SshProcessPopover";

const ACTIVE_REFRESH_INTERVAL_MS = 3_000;

type UtilizationItemProps = {
  icon: LucideIcon;
  label: string;
  percent: number | null;
  usedBytes?: number | null;
  totalBytes?: number | null;
};

function boundedPercent(value: number | null | undefined): number | null {
  if (value === null || value === undefined || !Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, value));
}

function usageTone(percent: number | null): "normal" | "warning" | "critical" | "unknown" {
  if (percent === null) return "unknown";
  if (percent >= 90) return "critical";
  if (percent >= 70) return "warning";
  return "normal";
}

function capacityPercent(used: number | null, total: number | null): number | null {
  if (used === null || total === null || total <= 0) return null;
  return boundedPercent((used / total) * 100);
}

function formatBytes(value: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let amount = Math.max(0, value);
  let unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit += 1;
  }
  return `${amount >= 10 || unit === 0 ? amount.toFixed(0) : amount.toFixed(1)} ${units[unit]}`;
}

function formatUptime(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "--";
  const minutes = Math.floor(seconds / 60);
  const days = Math.floor(minutes / 1_440);
  const hours = Math.floor((minutes % 1_440) / 60);
  if (days > 0) return `${days}天 ${hours}时`;
  if (hours > 0) return `${hours}时 ${minutes % 60}分`;
  return `${minutes}分`;
}

function formatEndpoint(host: string, port: number): string {
  const displayHost = host.includes(":") && !host.startsWith("[") ? `[${host}]` : host;
  return `${displayHost}:${port}`;
}

function UtilizationItem({
  icon: Icon,
  label,
  percent,
  usedBytes = null,
  totalBytes = null,
}: UtilizationItemProps) {
  const value = boundedPercent(percent);
  const percentageLabel = value === null ? "--" : `${Math.round(value)}%`;
  const capacityLabel =
    usedBytes !== null && totalBytes !== null
      ? `${formatBytes(usedBytes)} / ${formatBytes(totalBytes)}`
      : null;
  const title = `${label}：${capacityLabel ? `${capacityLabel}（${percentageLabel}）` : percentageLabel}`;
  return (
    <span
      className={`bottom-status-bar__item ssh-session-status__metric is-${usageTone(value)}`}
      aria-label={title}
      title={title}
    >
      <Icon size={13} aria-hidden={true} />
      <span>{label}</span>
      <progress aria-label={`${label}占用率`} max={100} value={value ?? undefined} />
      <span className="ssh-session-status__metric-value">{percentageLabel}</span>
    </span>
  );
}

function SshMetricsContent({ metrics }: { metrics: SshSessionMetrics }) {
  const memoryPercent = capacityPercent(metrics.memoryUsedBytes, metrics.memoryTotalBytes);
  const diskPercent = capacityPercent(metrics.diskUsedBytes, metrics.diskTotalBytes);
  const endpoint = formatEndpoint(metrics.host, metrics.port);
  return (
    <>
      <span
        className="bottom-status-bar__item ssh-session-status__identity is-user"
        aria-label={`用户：${metrics.username}`}
        title={`用户：${metrics.username}`}
      >
        <User size={13} aria-hidden="true" />
        <span>{metrics.username}</span>
      </span>
      <span
        className="bottom-status-bar__item ssh-session-status__identity is-uptime"
        aria-label={`系统运行时间：${formatUptime(metrics.uptimeSeconds)}`}
        title={`系统运行时间：${formatUptime(metrics.uptimeSeconds)}`}
      >
        <Clock size={13} aria-hidden="true" />
        <span>{formatUptime(metrics.uptimeSeconds)}</span>
      </span>
      <span
        className="bottom-status-bar__item ssh-session-status__identity is-host"
        aria-label={`主机：${endpoint}`}
        title={`主机：${endpoint}`}
      >
        <Server size={13} aria-hidden="true" />
        <span>{endpoint}</span>
      </span>
      <span
        className="bottom-status-bar__item ssh-session-status__identity is-system"
        aria-label={`系统版本：${metrics.systemVersion ?? "未知"}`}
        title={`系统版本：${metrics.systemVersion ?? "未知"}`}
      >
        <Monitor size={13} aria-hidden="true" />
        <span>{metrics.systemVersion ?? "系统未知"}</span>
      </span>
      <span
        className="bottom-status-bar__item ssh-session-status__identity is-cores"
        aria-label={`CPU 核心数：${metrics.cpuCores ?? "未知"}`}
        title={`CPU 核心数：${metrics.cpuCores ?? "未知"}`}
      >
        <Cpu size={13} aria-hidden="true" />
        <span>{metrics.cpuCores === null ? "-- 核" : `${metrics.cpuCores} 核`}</span>
      </span>
      <UtilizationItem icon={Gauge} label="CPU" percent={metrics.cpuUsagePercent} />
      <UtilizationItem
        icon={MemoryStick}
        label="内存"
        percent={memoryPercent}
        usedBytes={metrics.memoryUsedBytes}
        totalBytes={metrics.memoryTotalBytes}
      />
      <UtilizationItem
        icon={HardDrive}
        label="磁盘"
        percent={diskPercent}
        usedBytes={metrics.diskUsedBytes}
        totalBytes={metrics.diskTotalBytes}
      />
    </>
  );
}

export function SshSessionStatus({ sessionId }: { sessionId: string }) {
  const showing = useTerminalVisibility();
  const target = useStatusBarTargets("/terminal/local", showing)?.right ?? null;
  const queryClient = useQueryClient();
  const queryKey = ["ssh-session-metrics", sessionId] as const;
  const metricsQuery = useQuery({
    queryKey,
    queryFn: async () => {
      const metrics = await commandData(commands.getSshSessionMetrics({ sessionId }));
      if (metrics.metricsAvailable) return metrics;
      return queryClient.getQueryData<SshSessionMetrics>(queryKey) ?? metrics;
    },
    enabled: target !== null,
    retry: false,
    staleTime: ACTIVE_REFRESH_INTERVAL_MS - 500,
    gcTime: Infinity,
    refetchInterval: target ? ACTIVE_REFRESH_INTERVAL_MS : false,
    refetchIntervalInBackground: false,
    refetchOnMount: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  if (!target) return null;
  return createPortal(
    <div className="ssh-session-status" data-available={metricsQuery.data?.metricsAvailable ?? false}>
      {metricsQuery.data ? (
        <SshMetricsContent metrics={metricsQuery.data} />
      ) : (
        <span
          className={`bottom-status-bar__item ssh-session-status__pending${metricsQuery.isError ? " is-error" : ""}`}
          role="status"
        >
          <Server size={13} aria-hidden="true" />
          {metricsQuery.isError ? "SSH 状态暂不可用" : "正在读取 SSH 状态…"}
        </span>
      )}
      <SshProcessPopover sessionId={sessionId} />
    </div>,
    target,
  );
}
