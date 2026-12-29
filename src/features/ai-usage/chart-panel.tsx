import { memo } from "react";
import { useQuery } from "@tanstack/react-query";
import ConfigProvider from "antd/es/config-provider";
import Skeleton from "antd/es/skeleton";

import { ToggleGroup, ToggleGroupItem } from "../../components/ui/ToggleGroup";
import { skillDisplayName } from "../../lib/agent/skill-display";
import type { AiUsageAnalyticsResponse } from "./analytics-data";

export const chartPanels = [
  { type: "chart-token-trend", title: "Token 使用趋势" },
  { type: "chart-model-share", title: "模型使用占比" },
  { type: "chart-project-share", title: "项目会话数占比" },
  { type: "chart-tool-ranking", title: "工具执行排行" },
  { type: "chart-latency-trend", title: "首字延迟与总耗时趋势" },
  { type: "chart-mcp-tool-ranking", title: "MCP 工具调用排行" },
  { type: "chart-skill-ranking", title: "技能使用排行" },
] as const;

export type UsageChartType = typeof chartPanels[number]["type"];
export type ModelShareMetric = "tokens" | "calls";

export function isUsageChart(type: string): type is UsageChartType {
  return chartPanels.some((panel) => panel.type === type);
}

export function useUsageCharts(enabled: boolean) {
  return useQuery({
    queryKey: ["ai-usage-chart-module"],
    queryFn: () => import("./usage-charts"),
    staleTime: Infinity,
    networkMode: "always",
    enabled,
  });
}

export function ModelShareSwitch({ metric, onChange }: {
  metric: ModelShareMetric;
  onChange: (value: ModelShareMetric) => void;
}) {
  return (
    <ToggleGroup
      type="single"
      aria-label="模型占比统计口径"
      value={metric}
      onValueChange={(value) => {
        if (value === "tokens" || value === "calls") onChange(value);
      }}
    >
      <ToggleGroupItem value="tokens">按 Token</ToggleGroupItem>
      <ToggleGroupItem value="calls">按调用次数</ToggleGroupItem>
    </ToggleGroup>
  );
}

const skeletonTheme = {
  components: {
    Skeleton: {
      gradientFromColor: "var(--usage-skeleton-background)",
      gradientToColor: "var(--border)",
    },
  },
};

export function UsageSkeleton({ height, label, share = false }: { height: number; label: string; share?: boolean }) {
  return (
    <ConfigProvider theme={skeletonTheme}>
      <div className="usage-skeleton" style={{ height }} role="status" aria-busy="true">
        <span className="sr-only">{label}</span>
        {share ? (
          <div className="usage-donut-layout" aria-hidden="true">
            <Skeleton.Avatar active size={108} />
            <Skeleton active title={false} paragraph={{ rows: 3, width: ["90%", "75%", "85%"] }} />
          </div>
        ) : (
          <Skeleton.Node active styles={{
            root: { width: "100%", height: "100%" },
            content: { width: "100%", height: "100%" },
          }} />
        )}
      </div>
    </ConfigProvider>
  );
}

export const UsageChart = memo(function UsageChart({ type, charts, data, metric, overview = false, compact = false }: {
  type: UsageChartType;
  charts: typeof import("./usage-charts") | undefined;
  data: AiUsageAnalyticsResponse | undefined;
  metric: ModelShareMetric;
  overview?: boolean;
  compact?: boolean;
}) {
  const trendHeight = overview ? 208 : 185;
  const height = overview ? 220 : 184;
  const shareHeight = 132;
  if (!data || !charts) {
    const share = type === "chart-model-share" || type === "chart-project-share";
    const pendingHeight = type === "chart-token-trend" ? trendHeight + 34 : share ? shareHeight : height;
    return <UsageSkeleton label="正在加载图表" height={pendingHeight} share={share} />;
  }

  switch (type) {
    case "chart-token-trend":
      return <charts.TokenTrendChart data={data.trend} height={trendHeight} />;
    case "chart-model-share":
      return <charts.ModelShareChart data={data.modelShares} height={shareHeight} compact={compact} metric={metric} />;
    case "chart-project-share":
      return <charts.ProjectShareChart data={data.projectShares} height={shareHeight} />;
    case "chart-tool-ranking":
      return <charts.ToolRankingChart data={data.toolRanking} height={height} label="工具执行" />;
    case "chart-mcp-tool-ranking":
      return <charts.ToolRankingChart data={data.mcpToolRanking} height={height} label="MCP 工具调用" />;
    case "chart-skill-ranking":
      return <charts.ToolRankingChart
        data={data.skillRanking.map((item) => ({ ...item, toolName: skillDisplayName(item.toolName) }))}
        height={height}
        label="技能使用"
      />;
    case "chart-latency-trend":
      return <charts.LatencyTrendChart data={data.trend} height={height} />;
  }
});
