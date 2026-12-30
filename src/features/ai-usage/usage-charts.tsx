import { useCallback, useMemo, useState } from "react";
import dayjs from "dayjs";
import type { BarSeriesOption, EChartsOption } from "echarts";

import { EChartBox, type ChartPalette } from "../../components/charts/EChartBox";
import { AiEntityIcon } from "../ai-settings/identity";
import type { ModelShareMetric } from "./chart-panel";
import type { AiUsageAnalyticsResponse } from "./analytics-data";
import { formatLatencyMs, formatPercent, formatTokenCount, formatUsageRate } from "./analytics-data";

const sparkMetrics = {
  agentRuns: ["Agent 执行次数", "blue"],
  successRate: ["Agent 成功率", "green"],
  modelCalls: ["模型调用次数", "purple"],
  toolCalls: ["工具执行次数", "cyan"],
  tokens: ["Token 总量", "amber"],
  avgFirstTokenMs: ["平均首字延迟", "rose"],
  rpm: ["每分钟请求数", "blue"],
  modelsAdded: ["现有模型新增数", "green"],
} as const;

type SparkMetric = keyof typeof sparkMetrics;
type SparkData = Pick<AiUsageAnalyticsResponse, "trend" | "activity" | "range" | "generatedAt">;
type Sample = [number, number | null];

// The host sends local calendar labels. Plot them on a uniform calendar scale,
// so a local day still occupies one interval across DST changes.
function calendarTime(bucket: string) {
  return Date.parse(bucket.length === 10 ? bucket + "T00:00Z" : bucket.replace(" ", "T") + "Z");
}

function hourlyRange(range: SparkData["range"]) {
  return range === "today" || (typeof range === "object" && range.custom.start === range.custom.end);
}

export function sparkSamples(data: SparkData, metric: SparkMetric): Sample[] {
  const { range } = data;
  const custom = typeof range === "string" ? null : range.custom;
  const hourly = hourlyRange(range);
  const step = hourly ? 3_600_000 : 86_400_000;
  const missing = metric === "successRate" || metric === "avgFirstTokenMs" || metric === "rpm" ? null : 0;
  const values: Sample[] = metric === "tokens" || metric === "avgFirstTokenMs"
    ? data.trend.map(p => {
      const tokens = p.inputTokens === null || p.outputTokens === null ? null : p.inputTokens + p.outputTokens;
      return [calendarTime(p.bucket), metric === "tokens" ? tokens : p.avgFirstTokenMs];
    })
    : data.activity.map(p => [calendarTime(p.bucket), p[metric]]);
  const samples = values.filter(([time]) => Number.isFinite(time));
  if (!samples.length) return [];

  const now = dayjs(data.generatedAt);
  const today = calendarTime(now.format("YYYY-MM-DD"));
  const start = custom ? calendarTime(custom.start) : range === "all" ? samples[0]![0]
    : range === "today" ? today : today - (range === "days7" ? 7 : 30) * step;
  const end = custom ? calendarTime(custom.end) + (hourly ? 23 * step : 0)
    : hourly ? today + now.hour() * step : today;
  if (start < samples[0]![0]) samples.unshift([start, missing]);
  if (end > samples[samples.length - 1]![0]) samples.push([end, missing]);

  // Two gap edges suffice for a flat baseline even for multi-year ranges.
  const result: Sample[] = [];
  for (const sample of samples) {
    const previous = result.at(-1);
    if (previous && sample[0] - previous[0] > step) {
      result.push([previous[0] + step, missing]);
      if (sample[0] - previous[0] > 2 * step) result.push([sample[0] - step, missing]);
    }
    result.push(sample);
  }
  return result;
}

export function UsageSparkline({ data, metric }: { data: SparkData; metric: SparkMetric }) {
  const [label, tone] = sparkMetrics[metric];
  const samples = useMemo(() => sparkSamples(data, metric), [data, metric]);
  const buildOption = useCallback((palette: ChartPalette): EChartsOption => {
    const color = palette[tone];
    return {
      useUTC: true,
      animation: false,
      grid: { left: 3, right: 3, top: 4, bottom: 3 },
      xAxis: { type: "time", show: false, min: "dataMin", max: "dataMax" },
      yAxis: { type: "value", show: false, min: 0, ...(metric === "successRate" && { max: 100 }) },
      tooltip: {
        trigger: "axis", renderMode: "html", appendTo: "body",
        backgroundColor: palette.popover, borderColor: palette.border,
        textStyle: { color: palette.popoverForeground, fontSize: 12 },
        formatter(params) {
          const point = Array.isArray(params) ? params[0] : params;
          if (!point || !Array.isArray(point.value)) return "";
          const [time, value] = point.value;
          const date = new Date(Number(time)).toISOString().slice(0, 16).replace("T", " ");
          const formatted = typeof value !== "number" ? "—"
            : metric === "successRate" ? formatPercent(value)
            : metric === "avgFirstTokenMs" ? formatLatencyMs(value)
            : metric === "rpm" ? formatUsageRate(value, "RPM") : value.toLocaleString();
          return (hourlyRange(data.range) ? date : date.slice(0, 10)) + "<br/>" + label + "  " + formatted;
        },
      },
      series: [{
        type: "line", data: samples, smooth: 0.25, smoothMonotone: "x",
        showSymbol: samples.length === 1 || samples.some(([, y]) => y === null),
        symbol: "circle", symbolSize: 4, itemStyle: { color },
        lineStyle: { color, width: 2 },
        areaStyle: { color: { type: "linear", x: 0, y: 0, x2: 0, y2: 1,
          colorStops: [{ offset: 0, color }, { offset: 1, color: palette.card }],
        }, opacity: 0.28 },
      }],
    };
  }, [data.range, label, metric, samples, tone]);
  if (!samples.some(([, value]) => value !== null)) return null;
  return <EChartBox buildOption={buildOption} height="100%" ariaLabel={label + "趋势"} />;
}

const TREND_SERIES_META = [
  { key: "inputTokens", label: "Input", colorKey: "blue" },
  { key: "outputTokens", label: "Output", colorKey: "green" },
  { key: "cacheCreationTokens", label: "Cache Creation", colorKey: "amber" },
  { key: "cacheReadTokens", label: "Cache Read", colorKey: "cyan" },
  { key: "cacheHitRate", label: "Cache Hit Rate", colorKey: "purple" },
] as const;

type TrendSeriesKey = typeof TREND_SERIES_META[number]["key"];

const trendHints: Partial<Record<TrendSeriesKey, string>> = {
  cacheCreationTokens: "供应商报告的缓存写入 Token 数，未命中不一定会写入缓存",
  cacheHitRate: "缓存读取总量 ÷ 对应请求的输入总量。只统计同时上报两项且数值有效的请求，读取为 0 也计入。",
};

export function TokenTrendChart({
  data,
  height = 260,
}: {
  data: AiUsageAnalyticsResponse["trend"];
  height?: number;
}) {
  const [hidden, setHidden] = useState<TrendSeriesKey[]>([]);
  const curves = useMemo(() => TREND_SERIES_META.map((item) => {
    const available = data.some((point) => point[item.key] !== null);
    return { ...item, available, active: available && !hidden.includes(item.key) };
  }), [data, hidden]);

  const toggle = (key: TrendSeriesKey) => {
    setHidden((prev) => prev.includes(key) ? prev.filter((item) => item !== key) : [...prev, key]);
  };

  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => {
      const labels = data.map((d) => d.bucket);
      const showRate = curves.some((item) => item.key === "cacheHitRate" && item.active);
      const series: EChartsOption["series"] = [];
      for (const { key, label, colorKey, active } of curves) {
        if (!active) continue;
        const rate = key === "cacheHitRate";
        const area = key === "inputTokens" || key === "outputTokens";
        const color = palette[colorKey];
        series.push({
          name: label,
          type: "line",
          smooth: true,
          showSymbol: data.length <= 24,
          symbolSize: area ? 6 : 5,
          data: data.map((d) => d[key]),
          lineStyle: { width: area ? 2 : 1.8, type: rate ? "dashed" : "solid", color },
          itemStyle: { color },
          ...(area && {
            areaStyle: { color, opacity: key === "inputTokens" ? 0.14 : 0.08 },
            emphasis: { areaStyle: { color } },
          }),
          ...(rate && {
            yAxisIndex: 1,
            tooltip: { valueFormatter: (v) => typeof v === "number" ? formatPercent(v) : "—" },
          }),
        });
      }

      return {
        animation: false,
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
        grid: { left: 52, right: showRate ? 48 : 18, top: 18, bottom: 38 },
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
          ...(showRate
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
    [data, curves],
  );

  return (
    <div className="usage-trend">
      <div className="usage-legend-pills" role="group" aria-label="Token 曲线筛选">
        {curves.map((item) => {
          const { active, available } = item;
          return (
            <button
              key={item.key}
              type="button"
              className={`usage-legend-pill${active ? " is-active" : ""}`}
              data-series={item.colorKey}
              aria-pressed={active}
              disabled={!available}
              title={available ? trendHints[item.key] : "当前时间范围内未采集此项"}
              onClick={() => toggle(item.key)}
            >
              <span className="usage-legend-pill__dot" aria-hidden="true" />
              {item.label}
            </button>
          );
        })}
      </div>
      {curves.some((item) => item.available) ? (
        <EChartBox buildOption={buildOption} height={height} ariaLabel="Token 使用趋势折线图" />
      ) : (
        <div className="empty-panel usage-chart-empty">当前时间范围内暂无 Token 趋势数据</div>
      )}
    </div>
  );
}

export function ModelShareChart({
  data,
  metric,
  height = 220,
  compact = false,
}: {
  data: AiUsageAnalyticsResponse["modelShares"];
  metric: ModelShareMetric;
  height?: number;
  compact?: boolean;
}) {
  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => ({
      animation: false,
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
    return <div className="empty-panel usage-chart-empty">暂无模型调用分布数据</div>;
  }

  return (
    <div className="usage-donut-panel">
      <div className={`usage-donut-layout${compact ? " is-compact" : ""}`}>
        <div className="usage-donut-layout__chart">
          {metric === "tokens" && !data.some((item) => item.totalTokens) ? (
            <div className="empty-panel usage-chart-empty">暂无 Token 消耗</div>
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
                      <AiEntityIcon kind="model" modelId={item.modelId ?? item.modelName} icon={item.modelIcon} size={15} />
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
      animation: false,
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
    return <div className="empty-panel usage-chart-empty">暂无项目会话数据</div>;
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
  label,
  height = 240,
}: {
  data: AiUsageAnalyticsResponse["toolRanking"];
  label: string;
  height?: number;
}) {
  const buildOption = useCallback(
    (palette: ChartPalette): EChartsOption => {
      const top = [...data].reverse();
      const unconfirmed = top.map((d) => d.calls - d.completed - d.failed);
      const bar = (name: string, color: string, counts: number[]): BarSeriesOption => ({
        name,
        type: "bar",
        stack: "total",
        barMaxWidth: 18,
        itemStyle: { color, borderRadius: [0, 3, 3, 0] },
        data: counts,
      });
      return {
        animation: false,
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
        grid: { left: 104, right: 18, top: 32, bottom: 26 },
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
          axisLabel: { color: palette.foreground, fontSize: 12, width: 94, overflow: "truncate", interval: 0 },
        },
        series: [
          bar("成功", palette.blue, top.map((d) => d.completed)),
          bar("失败", palette.rose, top.map((d) => d.failed)),
          ...(unconfirmed.some((n) => n > 0) ? [bar("未确认", palette.mutedForeground, unconfirmed)] : []),
        ],
      };
    },
    [data],
  );

  if (data.length === 0) {
    return <div className="empty-panel usage-chart-empty">暂无{label}记录</div>;
  }

  return (
    <div className="usage-ranking" style={{ maxHeight: height }}>
      <EChartBox buildOption={buildOption} height={Math.max(height, data.length * 25 + 58)} ariaLabel={`${label}排行图`} />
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
      animation: false,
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
      <div className="empty-panel usage-chart-empty">
        当前时间范围内暂无耗时记录
      </div>
    );
  }

  return <EChartBox buildOption={buildOption} height={height} ariaLabel="首字延迟与总耗时趋势图" />;
}
