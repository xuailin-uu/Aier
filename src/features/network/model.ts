import type {
  NetworkAdapterSnapshot,
  NetworkAdapterKind,
  NetworkAdapterStatus,
  SpeedTestResult,
} from "../../lib/ipc/bindings";

export type TrafficPoint = {
  sampledAt: string;
  upload: number;
  download: number;
};

export function appendTrafficPoint(
  points: readonly TrafficPoint[],
  point: TrafficPoint,
  limit = 600,
): TrafficPoint[] {
  if (points.at(-1)?.sampledAt === point.sampledAt) return [...points];
  return [...points.slice(-(Math.max(1, limit) - 1)), point];
}

export function trafficPointsForRange(
  points: readonly TrafficPoint[],
  seconds: number,
): TrafficPoint[] {
  return points.slice(-Math.max(1, seconds));
}

export function trafficVolumeForRange(points: readonly TrafficPoint[]): {
  upload: number;
  download: number;
} {
  return points.reduce(
    (total, point) => ({
      upload: total.upload + Math.max(0, point.upload),
      download: total.download + Math.max(0, point.download),
    }),
    { upload: 0, download: 0 },
  );
}

export function trafficPath(
  points: readonly TrafficPoint[],
  key: "upload" | "download",
  width: number,
  height: number,
  maximum?: number,
): string {
  if (points.length === 0 || width <= 0 || height <= 0) return "";
  const max = Math.max(
    1,
    maximum ?? Math.max(...points.flatMap((point) => [point.upload, point.download])),
  );
  const denominator = Math.max(1, points.length - 1);
  const coordinates = points.map((point, index) => ({
    x: (index / denominator) * width,
    y: height - (Math.max(0, point[key]) / max) * height,
  }));
  const first = coordinates[0];
  if (!first) return "";
  if (coordinates.length === 1) {
    return `M${first.x.toFixed(2)} ${first.y.toFixed(2)}`;
  }

  const tension = 0.18;
  return coordinates.slice(1).reduce((path, point, sliceIndex) => {
    const index = sliceIndex + 1;
    const previous = coordinates[index - 1];
    if (!previous) return path;
    const before = coordinates[index - 2] ?? previous;
    const after = coordinates[index + 1] ?? point;
    const controlOneX = previous.x + (point.x - before.x) * tension;
    const controlOneY = previous.y + (point.y - before.y) * tension;
    const controlTwoX = point.x - (after.x - previous.x) * tension;
    const controlTwoY = point.y - (after.y - previous.y) * tension;
    return `${path} C${controlOneX.toFixed(2)} ${controlOneY.toFixed(2)} ${controlTwoX.toFixed(2)} ${controlTwoY.toFixed(2)} ${point.x.toFixed(2)} ${point.y.toFixed(2)}`;
  }, `M${first.x.toFixed(2)} ${first.y.toFixed(2)}`);
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"] as const;
  const exponent = Math.max(0, Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1));
  const value = bytes / 1024 ** exponent;
  return `${value.toFixed(value >= 100 || exponent === 0 ? 0 : value >= 10 ? 1 : 2)} ${units[exponent]}`;
}

export function formatRate(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

export function trafficTimeLabel(sampledAt: string): string {
  const date = new Date(sampledAt);
  if (Number.isNaN(date.getTime())) return "—";
  return date.toLocaleTimeString("zh-CN", { hour12: false });
}

export function formatBitsPerSecond(bitsPerSecond: number | null): string {
  if (!bitsPerSecond || bitsPerSecond <= 0) return "未知";
  const units = ["bps", "Kbps", "Mbps", "Gbps", "Tbps"] as const;
  const exponent = Math.min(
    Math.floor(Math.log(bitsPerSecond) / Math.log(1000)),
    units.length - 1,
  );
  const value = bitsPerSecond / 1000 ** exponent;
  return `${value.toFixed(value >= 100 || exponent === 0 ? 0 : value >= 10 ? 1 : 2)} ${units[exponent]}`;
}

export function formatLinkSpeed(receive: number | null, transmit: number | null): string {
  const mbps = (value: number | null) => value !== null && Number.isFinite(value) && value > 0
    ? String(Math.round(value / 1_000_000 * 100) / 100)
    : "未知";
  return `${mbps(receive)}/${mbps(transmit)} (Mbps)`;
}

export function adapterAddresses(adapter: NetworkAdapterSnapshot): {
  ipv4: string[];
  ipv6: string[];
} {
  const useful = adapter.addresses.filter((value) => {
    const address = value.split("/")[0]?.toLowerCase();
    return address !== "127.0.0.1" && address !== "::1";
  });
  return {
    ipv4: useful.filter((value) => !value.includes(":")),
    ipv6: useful.filter((value) => value.includes(":")),
  };
}

export function riskScoreLabel(score: number | null): string {
  if (score === null) return "暂无数据";
  if (score <= 20) return "低风险";
  if (score <= 40) return "较低风险";
  if (score <= 60) return "中等风险";
  if (score <= 80) return "较高风险";
  return "高风险";
}

export function adapterKindLabel(kind: NetworkAdapterKind): string {
  switch (kind) {
    case "ethernet":
      return "以太网";
    case "wifi":
      return "Wi-Fi";
    case "virtual":
      return "虚拟网卡";
    case "tunnel":
      return "隧道";
    case "other":
      return "其他";
  }
}

export function adapterStatusLabel(status: NetworkAdapterStatus): string {
  switch (status) {
    case "up":
      return "已连接";
    case "down":
      return "已断开";
    case "dormant":
      return "等待中";
    case "unknown":
      return "未知";
  }
}

export const speedHistoryLimit = 8;
export const speedQualityLabels = {
  excellent: "优",
  good: "良",
  slow: "慢",
  unavailable: "超时",
} as const;

export function speedQuality(result: SpeedTestResult): keyof typeof speedQualityLabels {
  if (!result.success || result.latencyMs === null) return "unavailable";
  if (result.latencyMs <= 100) return "excellent";
  if (result.latencyMs <= 300) return "good";
  return "slow";
}

export function appendSpeedResult(
  history: readonly SpeedTestResult[],
  result: SpeedTestResult,
): SpeedTestResult[] {
  return [...history.slice(-(speedHistoryLimit - 1)), result];
}

export function speedResultLabel(result: SpeedTestResult | undefined): string {
  if (!result) return "待测试";
  if (result.timedOut) return "超时";
  if (!result.success || result.latencyMs === null) return "失败";
  return `${result.latencyMs}ms`;
}

export function speedSampleDescription(result: SpeedTestResult): string {
  const quality = result.success ? speedQualityLabels[speedQuality(result)] : "";
  const message = result.message?.replace(/(?: · )?请求至响应头（含 DNS、连接与 TLS）$/, "");
  return [quality, speedResultLabel(result), message].filter(Boolean).join(" · ");
}
