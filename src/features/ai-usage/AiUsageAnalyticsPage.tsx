import { useEffect, useState } from "react";
import { usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useUsageModelSelection } from "./usage-model-selection";
import { isTauri } from "@tauri-apps/api/core";
import {
  Activity,
  Bot,
  CheckCircle2,
  Clock,
  Cpu,
  Gauge,
  KeyRound,
  RefreshCw,
  Wrench,
} from "lucide-react";

import { KpiCard } from "../../components/ui/KpiCard";
import {
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import {
  formatTokenTotal,
  formatUsageRate,
  modelCallBreakdown,
  formatExactCount,
  formatLatencyMs,
  formatPercent,
  formatTokenCount,
  useAiUsageAnalytics,
  useAiUsageLogs,
  type UsageLogSelection,
  type AiUsageLogQuery,
  type AiUsageAnalyticsResponse,
} from "./analytics-data";
import {
  chartPanels,
  ModelShareSwitch,
  UsageChart,
  UsageSkeleton,
  useUsageCharts,
  type ModelShareMetric,
} from "./chart-panel";
import { UsageRangePicker } from "./UsageRangePicker";
import { UsageLogDetailModal } from "./UsageLogDetailModal";
import { UsageLogTable } from "./UsageLogTable";
import "./usage-analytics.css";

export function AiUsageAnalyticsPage() {
  const desktop = isTauri();
  const path = "/settings/ai/usage";
  const visible = useWorkspaceVisible();
  const [selecting, setSelecting] = useState(false);
  const [search, setSearch] = useState<string | null>(null);
  const [selectedLog, setSelectedLog] = usePageValue<UsageLogSelection | null>(path, "selection", null);
  const [query, setQuery] = usePageValue<AiUsageLogQuery>(path, "logQuery", {
    range: "days7",
    search: null,
    model: null,
    projectGroupId: null,
    outcome: null,
    statusClass: null,
    page: 1,
    pageSize: 20,
    sortBy: "createdAt",
    sortDir: "desc",
  });

  useSettingsResidency(path, selecting ? "selecting" : "clean");
  useWorkspaceLease(path, search !== null, "dirty");
  const { range, projectGroupId } = query;
  const analyticsQuery = useAiUsageAnalytics({ range, model: null, projectGroupId, outcome: null }, visible);
  const data = analyticsQuery.data;
  const [model, selectModel] = useUsageModelSelection(analyticsQuery.isFetching ? undefined : data?.filters.models);
  const logQuery = { ...query, search, model: model ?? null };
  const logsQuery = useAiUsageLogs(logQuery, visible && model !== undefined);
  const charts = useUsageCharts(desktop && visible);
  const [metric, setMetric] = usePageValue<ModelShareMetric>(path, "metric", "tokens");
  const loading = analyticsQuery.isFetching || charts.isFetching;
  const patchQuery = ({ search: text, model: value, ...patch }: Partial<AiUsageLogQuery>) => {
    if (text !== undefined) setSearch(text);
    if (value !== undefined) selectModel(value);
    setQuery(prev => ({ ...prev, ...patch }));
  };
  useEffect(() => {
    if (!logsQuery.data || logsQuery.isFetching) return;
    const last = Math.max(1, Math.ceil(logsQuery.data.total / logsQuery.data.pageSize));
    if ((query.page ?? 1) > last) setQuery(prev => ({ ...prev, page: last }));
  }, [logsQuery.data, logsQuery.isFetching, query.page, setQuery]);

  const refresh = () => {
    if (charts.isError) void charts.refetch();
    void analyticsQuery.refetch();
    if (model !== undefined) void logsQuery.refetch();
  };

  return (
    <section className="ai-usage-page" data-ready={analyticsQuery.isSuccess && logsQuery.isSuccess && charts.isSuccess && !loading} aria-labelledby="ai-usage-heading">
      <div className="usage-page-header">
        <div>
          <h2 id="ai-usage-heading">使用分析</h2>
          <p>AI 调用与性能遥测</p>
        </div>
        <div className="usage-header-controls">
          <UsageRangePicker range={range} label="统计时间范围" onOpenChange={setSelecting}
            onChange={next => patchQuery({ range: next, page: 1 })} />

          {desktop && (
            <Select
              value={projectGroupId ?? "__all__"}
              onValueChange={(value) => {
                const next = value === "__all__" ? null : value;
                patchQuery({ projectGroupId: next, page: 1 });
              }}
            >
              <SelectTrigger className="usage-filter-select" aria-label="按项目或分组筛选">
                <SelectValue placeholder="全部项目" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="__all__">全部项目</SelectItem>
                <SelectItem value="__ungrouped__">未分组会话</SelectItem>
                {data?.filters.projects.map((p) => (
                  <SelectItem key={p.id} value={p.id}>
                    {p.name}{p.isProject ? " (项目)" : ""}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}

          <Button
            className="settings-action"
            size="small"
            nativeType="button"
            disabled={!desktop || loading || logsQuery.isFetching}
            onClick={refresh}
          >
            <RefreshCw size={14} aria-hidden="true" />
            刷新
          </Button>
        </div>
      </div>

      {!desktop && (
        <div className="usage-env-banner" role="status">请在桌面端查看本机的使用记录。</div>
      )}

      {analyticsQuery.isError && (
        <div className="usage-env-banner is-error" role="alert">
          读取使用分析数据失败：{analyticsQuery.error.message}
        </div>
      )}

      {charts.isError && <div className="usage-env-banner is-error" role="alert">图表加载失败，请刷新重试。</div>}

      {visible && data ? <UsageSummary data={data} charts={charts.data} /> : desktop && analyticsQuery.isPending && (
        <div className="usage-kpi-grid">
          {Array.from({ length: 8 }, (_, index) => (
            <UsageSkeleton key={index} height={92} label="正在加载使用指标" />
          ))}
        </div>
      )}

      {desktop && visible && (data || analyticsQuery.isPending) && !charts.isError && (
        <div className="usage-charts-grid">
          {chartPanels.map(({ type, title }) => (
            <article key={type} className={type === "chart-token-trend" ? "usage-card usage-card--wide" : "usage-card"}>
              <header className="usage-card__header">
                <h3>{title}</h3>
                {type === "chart-model-share" && <ModelShareSwitch metric={metric} onChange={setMetric} />}
              </header>
              <UsageChart type={type} charts={charts.data} data={loading ? undefined : data} metric={metric} />
            </article>
          ))}
        </div>
      )}

      {desktop && (
        <UsageLogTable
          items={logsQuery.data?.items ?? []}
          total={logsQuery.data?.total ?? 0}
          loading={logsQuery.isPending}
          error={logsQuery.error?.message}
          query={logQuery}
          models={data?.filters.models ?? []}
          shares={data?.modelShares ?? []}
          onQueryChange={patchQuery}
          onSelectorChange={setSelecting}
          onSelectDetail={({ id, isLegacy }) => setSelectedLog({ id, isLegacy })}
        />
      )}

      {visible && <UsageLogDetailModal item={selectedLog} onClose={() => setSelectedLog(null)} />}
    </section>
  );
}

function UsageSummary({ data, charts }: {
  data: AiUsageAnalyticsResponse;
  charts: ReturnType<typeof useUsageCharts>["data"];
}) {
  const s = data.summary;
  return (
    <div className="usage-kpi-grid" aria-label="核心使用指标">
      <KpiCard
        tone="blue"
        trend={charts && <charts.UsageSparkline data={data} metric="agentRuns" />}
        icon={<Bot size={18} aria-hidden="true" />}
        label="Agent 执行次数"
        value={formatExactCount(s.agentRuns)}
        meta={`${s.agentRunning} 运行中 · ${s.agentCancelled} 取消`}
      />
      <KpiCard
        tone="green"
        trend={charts && <charts.UsageSparkline data={data} metric="successRate" />}
        icon={<CheckCircle2 size={18} aria-hidden="true" />}
        label="Agent 成功率"
        value={formatPercent(s.agentSuccessRate)}
        meta={`${s.agentCompleted} 成功 / ${s.agentFailed} 失败`}
      />
      <KpiCard
        tone="purple"
        trend={charts && <charts.UsageSparkline data={data} metric="modelCalls" />}
        icon={<Cpu size={18} aria-hidden="true" />}
        label="模型调用次数"
        value={formatExactCount(s.modelCalls)}
        meta={modelCallBreakdown(data)}
      />
      <KpiCard
        tone="cyan"
        trend={charts && <charts.UsageSparkline data={data} metric="toolCalls" />}
        icon={<Wrench size={18} aria-hidden="true" />}
        label="工具执行次数"
        value={formatExactCount(s.toolCalls)}
        meta={`${s.uniqueToolCount} 种工具参与执行`}
      />
      <KpiCard
        tone="amber"
        trend={charts && <charts.UsageSparkline data={data} metric="tokens" />}
        icon={<Activity size={18} aria-hidden="true" />}
        label="消耗 Token 总量"
        value={formatTokenTotal(s.totalInputTokens, s.totalOutputTokens)}
        meta={`入 ${formatTokenCount(s.totalInputTokens)} / 出 ${formatTokenCount(s.totalOutputTokens)}`}
      />
      <KpiCard
        tone="rose"
        trend={charts && <charts.UsageSparkline data={data} metric="avgFirstTokenMs" />}
        icon={<Clock size={18} aria-hidden="true" />}
        label="平均首字延迟 (TTFT)"
        value={formatLatencyMs(s.avgFirstTokenMs)}
        meta={s.avgTotalDurationMs !== null ? `平均总耗时 ${formatLatencyMs(s.avgTotalDurationMs)}` : "暂无耗时记录"}
      />
      <KpiCard
        tone="blue"
        trend={charts && <charts.UsageSparkline data={data} metric="rpm" />}
        icon={<Gauge size={18} aria-hidden="true" />}
        label="吞吐指标"
        value={formatUsageRate(s.rpm, "RPM")}
        meta={s.tpm !== null ? `${formatUsageRate(s.tpm, "TPM")}${s.avgOutputTps !== null ? ` · ${s.avgOutputTps.toFixed(1)} tok/s` : ""}` : "需要更多时间样本"}
      />
      <KpiCard
        tone="green"
        trend={charts && <charts.UsageSparkline data={data} metric="modelsAdded" />}
        icon={<KeyRound size={18} aria-hidden="true" />}
        label="已配置资源"
        value={`${s.modelCount} 模型`}
        meta={`${s.providerCount} 供应商 · ${s.apiKeyCount} Key · ${s.enabledMcpCount} MCP`}
      />
    </div>
  );
}
