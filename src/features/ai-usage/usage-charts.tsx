import { useCallback, useMemo, useState } from "react";
import type { EChartsOption } from "echarts";

import { EChartBox, type ChartPalette } from "../../components/charts/EChartBox";
import type { AiUsageAnalyticsResponse } from "./analytics-data";
import { formatLatencyMs, formatPercent, formatTokenCount } from "./analytics-data";

type TrendSeriesKey = "input" | "output" | "cacheCreation" | "cacheRead" | "cacheHitRate";

const TREND_SERIES_META: readonly { key: TrendSeriesKey; label: string; colorKey: keyof ChartPalette }[] = [
  { key: "input", label: "Input", colorKey: "blue" },
  { key: "output", label: "Output", colorKey: "green" },
  { key: "cacheCreation", label: "Cache Creation", colorKey: "amber" },
  { key: "cacheRead", label: "Cache Read", colorKey: "cyan" },
  { key: "cacheHitRate", label: "Cache Hit Rate", colorKey: "purple" },
];

export function TokenTrendChart({
  data,
  height = 260,
}: {
  data: AiUsageAnalyticsResponse["trend"];
  height?: number;
}) {
  const [visible, setVisible] = useState<Record<TrendSeriesKey, boolean>>({
    input: true,
    output: true,
    cacheCreation: true,
    cacheRead: true,
    cacheHitRate: true,
  });

  const hasCache = useMemo(
    () => data.some((d) => (d.cacheCreationTokens ?? 0) > 0 || (d.cacheReadTokens ?? 0) > 0 || d.cacheHitRate !== null),
    [data],
  );

  const toggle = (key: TrendSeriesKey) => {
    setVisible((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => {
      const labels = data.map((d) => d.bucket);
      const series: EChartsOption["series"] = [];
      if (visible.input) {
        series.push({
          name: "Input",
          type: "line",
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: 6,
          data: data.map((d) => d.inputTokens),
          lineStyle: { width: 2.2, color: palette.blue },
          itemStyle: { color: palette.blue },
          areaStyle: { color: palette.blue, opacity: 0.14 },
        });
      }
      if (visible.output) {
        series.push({
          name: "Output",
          type: "line",
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: 6,
          data: data.map((d) => d.outputTokens),
          lineStyle: { width: 2, color: palette.green },
          itemStyle: { color: palette.green },
          areaStyle: { color: palette.green, opacity: 0.08 },
        });
      }
      if (visible.cacheCreation && hasCache) {
        series.push({
          name: "Cache Creation",
          type: "line",
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: 5,
          data: data.map((d) => d.cacheCreationTokens),
          lineStyle: { width: 1.8, color: palette.amber },
          itemStyle: { color: palette.amber },
        });
      }
      if (visible.cacheRead && hasCache) {
        series.push({
          name: "Cache Read",
          type: "line",
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: 5,
          data: data.map((d) => d.cacheReadTokens),
          lineStyle: { width: 1.8, color: palette.cyan },
          itemStyle: { color: palette.cyan },
        });
      }
      if (visible.cacheHitRate && hasCache) {
        series.push({
          name: "Cache Hit Rate",
          type: "line",
          yAxisIndex: 1,
          tooltip: { valueFormatter: (v) => typeof v === "number" ? formatPercent(v) : "—" },
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: 5,
          data: data.map((d) => d.cacheHitRate),
          lineStyle: { width: 1.8, type: "dashed", color: palette.purple },
          itemStyle: { color: palette.purple },
        });
      }

      return {
        backgroundColor: "transparent",
        tooltip: {
          trigger: "axis",
          renderMode: "richText",
          backgroundColor: palette.popover,
          borderColor: palette.border,
          borderWidth: 1,
          textStyle: { color: palette.popoverForeground, fontSize: 12 },
          valueFormatter: (value) => (typeof value === "number" ? formatTokenCount(value) : "—"),
        },
        grid: { left: 52, right: hasCache ? 48 : 18, top: 18, bottom: 38 },
        xAxis: {
          type: "category",
          data: labels,
          boundaryGap: false,
          axisLine: { lineStyle: { color: palette.border } },
          axisLabel: {
            color: palette.mutedForeground,
            fontSize: 12,
            rotate: labels.length > 8 ? 28 : 0,
            hideOverlap: true,
          },
        },
        yAxis: [
          {
            type: "value",
            axisLabel: {
              color: palette.mutedForeground,
              fontSize: 12,
              formatter: (v: number) => formatTokenCount(v),
            },
            splitLine: { lineStyle: { color: palette.border, opacity: 0.35, type: "dashed" } },
          },
          ...(hasCache
            ? [{
                type: "value" as const,
                min: 0,
                max: 100,
                axisLabel: {
                  color: palette.purple,
                  fontSize: 12,
                  formatter: (v: number) => `${v}%`,
                },
                splitLine: { show: false },
              }]
            : []),
        ],
        series,
      };
    },
    [data, hasCache, visible],
  );

  if (data.length === 0) {
    return <div className="usage-chart-empty">当前时间范围内暂无 Token 趋势数据</div>;
  }

  return (
    <div className="usage-trend">
      <div className="usage-legend-pills" role="group" aria-label="Token 曲线筛选">
        {TREND_SERIES_META.filter((item) => hasCache || !item.key.startsWith("cache")).map((item) => {
          const active = visible[item.key];
          return (
            <button
              key={item.key}
              type="button"
              className={`usage-legend-pill${active ? " is-active" : ""}`}
              data-series={item.colorKey}
              aria-pressed={active}
              onClick={() => toggle(item.key)}
            >
              <span className="usage-legend-pill__dot" aria-hidden="true" />
              {item.label}
            </button>
          );
        })}
      </div>
      <EChartBox buildOption={buildOption} height={height} ariaLabel="Token 使用趋势折线图" />
    </div>
  );
}

export function ModelShareChart({
  data,
  height = 220,
  compact = false,
}: {
  data: AiUsageAnalyticsResponse["modelShares"];
  height?: number;
  compact?: boolean;
}) {
  const [metric, setMetric] = useState<"tokens" | "calls">("tokens");

  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => ({
      backgroundColor: "transparent",
      title: {
        text: formatTokenCount(data.reduce((sum, item) => sum + (metric === "tokens" ? item.totalTokens ?? 0 : item.calls), 0)),
        subtext: metric === "tokens" ? "总 Token" : "调用",
        left: "center",
        top: "middle",
        itemGap: 2,
        textStyle: { color: palette.foreground, fontSize: 12 },
        subtextStyle: { color: palette.mutedForeground, fontSize: 10 },
      },
      color: palette.series,
      tooltip: {
        trigger: "item",
        renderMode: "richText",
        backgroundColor: palette.popover,
        borderColor: palette.border,
        borderWidth: 1,
        textStyle: { color: palette.popoverForeground, fontSize: 12 },
        formatter: (params: unknown) => {
          const p = params as { name: string; value: number; percent: number };
          const formatted = metric === "tokens" ? formatTokenCount(p.value) : `${p.value} 次`;
          return `${p.name}\n${formatted} (${p.percent}%)`;
        },
      },
      series: [
        {
          name: "模型占比",
          type: "pie",
          stillShowZeroSum: false,
          showEmptyCircle: false,
          radius: ["58%", "84%"],
          center: ["50%", "50%"],
          avoidLabelOverlap: true,
          itemStyle: { borderColor: palette.card, borderWidth: 2, borderRadius: 4 },
          label: { show: false },
          emphasis: { scale: true, scaleSize: 4 },
          data: data.map((item) => ({
            name: item.modelName,
            value: metric === "tokens" ? (item.totalTokens ?? 0) : item.calls,
          })),
        },
      ],
    }),
    [data, metric],
  );

  if (data.length === 0) {
    return <div className="usage-chart-empty">暂无模型调用分布数据</div>;
  }

  return (
    <div className="usage-donut-panel">
      <div className="usage-donut-panel__switch" role="group" aria-label="模型占比统计口径">
        <button
          type="button"
          className={`usage-seg-btn${metric === "tokens" ? " is-active" : ""}`}
          aria-pressed={metric === "tokens"}
          onClick={() => setMetric("tokens")}
        >
          按 Token
        </button>
        <button
          type="button"
          className={`usage-seg-btn${metric === "calls" ? " is-active" : ""}`}
          aria-pressed={metric === "calls"}
          onClick={() => setMetric("calls")}
        >
          按调用次数
        </button>
      </div>
      <div className={`usage-donut-layout${compact ? " is-compact" : ""}`}>
        <div className="usage-donut-layout__chart">
          {metric === "tokens" && !data.some((item) => item.totalTokens) ? (
            <div className="usage-chart-empty">暂无 Token 消耗</div>
          ) : (
            <EChartBox buildOption={buildOption} height={height} ariaLabel="模型使用占比环形图" />
          )}
        </div>
        <div className="usage-donut-layout__table">
          <table>
            <thead>
              <tr>
                <th>模型</th>
                <th className="is-num">请求</th>
                <th className="is-num">Token</th>
                <th className="is-num">占比</th>
              </tr>
            </thead>
            <tbody>
              {data.map((item, idx) => (
                <tr key={item.modelName}>
                  <td>
                    <span className="usage-model-name" title={`${item.providerName ? `${item.providerName} · ` : ""}${item.modelName}`}>
                      <i className="usage-color-dot" data-idx={idx % 6} aria-hidden="true" />
                      <span>{item.modelName}</span>
                    </span>
                  </td>
                  <td className="is-num">{item.calls.toLocaleString()}</td>
                  <td className="is-num">{formatTokenCount(item.totalTokens)}</td>
                  <td className="is-num is-accent">
                    {formatPercent(metric === "tokens" ? item.shareByTokens : item.shareByCalls)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}

export function ProjectShareChart({
  data,
  height = 220,
}: {
  data: AiUsageAnalyticsResponse["projectShares"];
  height?: number;
}) {
  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => ({
      backgroundColor: "transparent",
      title: {
        text: formatTokenCount(data.reduce((sum, item) => sum + item.conversations, 0)),
        subtext: "会话",
        left: "center",
        top: "middle",
        itemGap: 2,
        textStyle: { color: palette.foreground, fontSize: 12 },
        subtextStyle: { color: palette.mutedForeground, fontSize: 10 },
      },
      color: palette.series,
      tooltip: {
        trigger: "item",
        renderMode: "richText",
        backgroundColor: palette.popover,
        borderColor: palette.border,
        borderWidth: 1,
        textStyle: { color: palette.popoverForeground, fontSize: 12 },
        formatter: (params: unknown) => {
          const p = params as { name: string; value: number; percent: number };
          return `${p.name}\n${p.value} 个会话 (${p.percent}%)`;
        },
      },
      series: [
        {
          name: "项目会话占比",
          type: "pie",
          stillShowZeroSum: false,
          showEmptyCircle: false,
          radius: ["58%", "84%"],
          center: ["50%", "50%"],
          itemStyle: { borderColor: palette.card, borderWidth: 2, borderRadius: 4 },
          label: { show: false },
          data: data.map((item) => ({
            name: item.groupName,
            value: item.conversations,
          })),
        },
      ],
    }),
    [data],
  );

  if (data.length === 0) {
    return <div className="usage-chart-empty">暂无项目会话数据</div>;
  }

  return (
    <div className="usage-project-share">
      <EChartBox buildOption={buildOption} height={height} ariaLabel="项目会话占比环形图" />
      <ul className="usage-compact-list">
        {data.map((item, idx) => (
          <li key={item.groupId ?? "__ungrouped__"}>
            <span className="usage-compact-list__name">
              <i className="usage-color-dot" data-idx={idx % 6} aria-hidden="true" />
              <span title={`${item.groupName} · ${item.agentRuns} 次 Agent 执行`}>{item.groupName}</span>
            </span>
            <span className="usage-compact-list__meta">
              {item.conversations} 会话 · <strong>{formatPercent(item.shareByConversations)}</strong>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

export function ToolRankingChart({
  data,
  height = 240,
}: {
  data: AiUsageAnalyticsResponse["toolRanking"];
  height?: number;
}) {
  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => {
      const top = [...data].reverse();
      return {
        backgroundColor: "transparent",
        tooltip: {
          trigger: "axis",
          renderMode: "richText",
          axisPointer: { type: "shadow" },
          backgroundColor: palette.popover,
          borderColor: palette.border,
          borderWidth: 1,
          textStyle: { color: palette.popoverForeground, fontSize: 12 },
        },
        legend: { top: 0, right: 0, textStyle: { color: palette.mutedForeground } },
        grid: { left: 120, right: 24, top: 32, bottom: 26 },
        xAxis: {
          type: "value",
          minInterval: 1,
          axisLabel: { color: palette.mutedForeground, fontSize: 11 },
          splitLine: { lineStyle: { color: palette.border, opacity: 0.35, type: "dashed" } },
        },
        yAxis: {
          type: "category",
          data: top.map((d) => d.toolName),
          axisLine: { lineStyle: { color: palette.border } },
          axisLabel: { color: palette.foreground, fontSize: 12, width: 108, overflow: "truncate" },
        },
        series: [
          {
            name: "成功",
            type: "bar",
            stack: "total",
            barMaxWidth: 18,
            itemStyle: { color: palette.blue, borderRadius: [0, 3, 3, 0] },
            data: top.map((d) => d.completed),
          },
          {
            name: "失败",
            type: "bar",
            stack: "total",
            barMaxWidth: 18,
            itemStyle: { color: palette.rose, borderRadius: [0, 3, 3, 0] },
            data: top.map((d) => d.failed),
          },
        ],
      };
    },
    [data],
  );

  if (data.length === 0) {
    return <div className="usage-chart-empty">暂无工具执行记录</div>;
  }

  return (
    <div className="usage-ranking" style={{ maxHeight: height }}>
      <EChartBox buildOption={buildOption} height={Math.max(height, data.length * 25 + 58)} ariaLabel="工具调用排行图" />
    </div>
  );
}

export function LatencyTrendChart({
  data,
  height = 240,
}: {
  data: AiUsageAnalyticsResponse["trend"];
  height?: number;
}) {
  const hasLatency = useMemo(
    () => data.some((d) => d.avgFirstTokenMs !== null || d.avgTotalDurationMs !== null),
    [data],
  );

  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => ({
      backgroundColor: "transparent",
      tooltip: {
        trigger: "axis",
        renderMode: "richText",
        backgroundColor: palette.popover,
        borderColor: palette.border,
        borderWidth: 1,
        textStyle: { color: palette.popoverForeground, fontSize: 12 },
        valueFormatter: (value) => (typeof value === "number" ? formatLatencyMs(value) : "—"),
      },
      legend: {
        top: 0,
        left: "center",
        itemGap: 18,
        textStyle: { color: palette.mutedForeground, fontSize: 11 },
      },
      grid: { left: 54, right: 58, top: 56, bottom: 34 },
      xAxis: {
        type: "category",
        data: data.map((d) => d.bucket),
        axisLine: { lineStyle: { color: palette.border } },
        axisLabel: { color: palette.mutedForeground, fontSize: 12, hideOverlap: true },
      },
      yAxis: [
        {
          type: "value",
          name: "TTFT",
          nameGap: 12,
          nameTextStyle: { color: palette.mutedForeground, fontSize: 11 },
          axisLabel: { color: palette.mutedForeground, fontSize: 12, formatter: (v: number) => `${v}ms` },
          splitLine: { lineStyle: { color: palette.border, opacity: 0.35, type: "dashed" } },
        },
        {
          type: "value",
          name: "总耗时",
          nameGap: 12,
          nameTextStyle: { color: palette.mutedForeground, fontSize: 11 },
          axisLabel: { color: palette.mutedForeground, fontSize: 12, formatter: (v: number) => formatLatencyMs(v) },
          splitLine: { show: false },
        },
      ],
      series: [
        {
          name: "首字延迟 (TTFT)",
          type: "bar",
          barMaxWidth: 20,
          itemStyle: { color: palette.cyan, borderRadius: [4, 4, 0, 0] },
          data: data.map((d) => d.avgFirstTokenMs),
        },
        {
          name: "平均总耗时",
          type: "line",
          yAxisIndex: 1,
          smooth: true,
          lineStyle: { width: 2, color: palette.amber },
          itemStyle: { color: palette.amber },
          data: data.map((d) => d.avgTotalDurationMs),
        },
      ],
    }),
    [data],
  );

  if (!hasLatency) {
    return (
      <div className="usage-chart-empty">
        当前时间范围内暂无耗时记录
      </div>
    );
  }

  return <EChartBox buildOption={buildOption} height={height} ariaLabel="首字延迟与总耗时趋势图" />;
}
