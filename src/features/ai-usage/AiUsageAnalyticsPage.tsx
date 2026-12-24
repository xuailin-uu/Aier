import { useState } from "react";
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

import {
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import {
  formatTokenTotal,
  formatUsageRate,
  modelCallBreakdown,
  formatExactCount,
  formatLatencyMs,
  formatPercent,
  formatTokenCount,
  usageRangeOptions,
  useAiUsageAnalytics,
  useAiUsageLogs,
  type AiUsageLogItem,
  type AiUsageLogQuery,
  type AiUsageAnalyticsResponse,
} from "./analytics-data";
import {
  LatencyTrendChart,
  ModelShareChart,
  ProjectShareChart,
  TokenTrendChart,
  ToolRankingChart,
} from "./usage-charts";
import { UsageLogDetailModal } from "./UsageLogDetailModal";
import { UsageLogTable } from "./UsageLogTable";
import "./usage-analytics.css";

export function AiUsageAnalyticsPage() {
  const desktop = isTauri();
  const [selectedLog, setSelectedLog] = useState<AiUsageLogItem | null>(null);
  const [logQuery, setLogQuery] = useState<AiUsageLogQuery>({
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

  const { range, projectGroupId } = logQuery;
  const analyticsQuery = useAiUsageAnalytics({ range, model: null, projectGroupId, outcome: null });
  const logsQuery = useAiUsageLogs(logQuery);
  const data = analyticsQuery.data;

  const refresh = () => {
    void analyticsQuery.refetch();
    void logsQuery.refetch();
  };

  const handleRangeChange = (next: string) => {
    if (next === "today" || next === "days7" || next === "days30" || next === "all") {
      setLogQuery((prev) => ({ ...prev, range: next, page: 1 }));
    }
  };

  return (
    <section className="ai-usage-page" data-ready={analyticsQuery.isSuccess && logsQuery.isSuccess} aria-labelledby="ai-usage-heading">
      <div className="usage-page-header">
        <div>
          <h2 id="ai-usage-heading">使用分析</h2>
          <p>AI 调用与性能遥测</p>
        </div>
        <div className="usage-header-controls">
          <ToggleGroup
            type="single"
            className="usage-range-group"
            aria-label="统计时间范围"
            value={range}
            onValueChange={handleRangeChange}
          >
            {usageRangeOptions.map((opt) => (
              <ToggleGroupItem key={opt.value} value={opt.value}>
                {opt.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>

          {desktop && (
            <Select
              value={projectGroupId ?? "__all__"}
              onValueChange={(value) => {
                const next = value === "__all__" ? null : value;
                setLogQuery((prev) => ({ ...prev, projectGroupId: next, page: 1 }));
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
            className="usage-refresh-btn"
            disabled={!desktop || analyticsQuery.isFetching || logsQuery.isFetching}
            onClick={refresh}
          >
            <RefreshCw size={14} aria-hidden="true" />
            刷新
          </Button>
        </div>
      </div>

      {!desktop ? (
        <div className="usage-env-banner" role="status">请在桌面端查看本机的使用记录。</div>
      ) : analyticsQuery.isPending && (
        <div className="usage-env-banner" role="status">正在读取使用分析…</div>
      )}

      {analyticsQuery.isError && (
        <div className="usage-env-banner is-error" role="alert">
          读取使用分析数据失败：{analyticsQuery.error.message}
        </div>
      )}

      {data && <UsageSummary data={data} />}

      {desktop && (
        <UsageLogTable
          items={logsQuery.data?.items ?? []}
          total={logsQuery.data?.total ?? 0}
          loading={logsQuery.isPending}
          error={logsQuery.error?.message}
          query={logQuery}
          models={data?.filters.models ?? []}
          onQueryChange={(patch) => setLogQuery((prev) => ({ ...prev, ...patch }))}
          onSelectDetail={setSelectedLog}
        />
      )}

      <UsageLogDetailModal item={selectedLog} onClose={() => setSelectedLog(null)} />
    </section>
  );
}

function UsageSummary({ data }: { data: AiUsageAnalyticsResponse }) {
  const s = data.summary;
  return (
    <>
      <div className="usage-kpi-grid" aria-label="核心使用指标">
        <KpiCard
          tone="blue"
          icon={<Bot size={18} aria-hidden="true" />}
          label="Agent 执行次数"
          value={formatExactCount(s.agentRuns)}
          meta={`${s.agentRunning} 运行中 · ${s.agentCancelled} 取消`}
        />
        <KpiCard
          tone="green"
          icon={<CheckCircle2 size={18} aria-hidden="true" />}
          label="Agent 成功率"
          value={formatPercent(s.agentSuccessRate)}
          meta={`${s.agentCompleted} 成功 / ${s.agentFailed} 失败`}
        />
        <KpiCard
          tone="purple"
          icon={<Cpu size={18} aria-hidden="true" />}
          label="模型调用次数"
          value={formatExactCount(s.modelCalls)}
          meta={modelCallBreakdown(data)}
        />
        <KpiCard
          tone="cyan"
          icon={<Wrench size={18} aria-hidden="true" />}
          label="工具执行次数"
          value={formatExactCount(s.toolCalls)}
          meta={`${s.uniqueToolCount} 种工具参与执行`}
        />
        <KpiCard
          tone="amber"
          icon={<Activity size={18} aria-hidden="true" />}
          label="消耗 Token 总量"
          value={formatTokenTotal(s.totalInputTokens, s.totalOutputTokens)}
          meta={`入 ${formatTokenCount(s.totalInputTokens)} / 出 ${formatTokenCount(s.totalOutputTokens)}`}
        />
        <KpiCard
          tone="rose"
          icon={<Clock size={18} aria-hidden="true" />}
          label="平均首字延迟 (TTFT)"
          value={formatLatencyMs(s.avgFirstTokenMs)}
          meta={s.avgTotalDurationMs !== null ? `平均总耗时 ${formatLatencyMs(s.avgTotalDurationMs)}` : "暂无耗时记录"}
        />
        <KpiCard
          tone="blue"
          icon={<Gauge size={18} aria-hidden="true" />}
          label="吞吐指标"
          value={formatUsageRate(s.rpm, "RPM")}
          meta={s.tpm !== null ? `${formatUsageRate(s.tpm, "TPM")}${s.avgOutputTps !== null ? ` · ${s.avgOutputTps.toFixed(1)} tok/s` : ""}` : "需要更多时间样本"}
        />
        <KpiCard
          tone="green"
          icon={<KeyRound size={18} aria-hidden="true" />}
          label="已配置资源"
          value={`${s.modelCount} 模型`}
          meta={`${s.providerCount} 供应商 · ${s.apiKeyCount} Key · ${s.enabledMcpCount} MCP`}
        />
      </div>

      <div className="usage-charts-grid">
        <article className="usage-card usage-card--wide">
          <header className="usage-card__header">
            <h3>Token 使用趋势</h3>
          </header>
          <TokenTrendChart data={data.trend} height={185} />
        </article>

        <article className="usage-card">
          <header className="usage-card__header">
            <h3>模型使用占比</h3>
          </header>
          <ModelShareChart data={data.modelShares} height={132} />
        </article>

        <article className="usage-card">
          <header className="usage-card__header">
            <h3>项目会话数占比</h3>
          </header>
          <ProjectShareChart data={data.projectShares} height={132} />
        </article>

        <article className="usage-card">
          <header className="usage-card__header">
            <h3>工具执行排行</h3>
          </header>
          <ToolRankingChart data={data.toolRanking} height={184} />
        </article>

        <article className="usage-card">
          <header className="usage-card__header">
            <h3>首字延迟与总耗时趋势</h3>
          </header>
          <LatencyTrendChart data={data.trend} height={184} />
        </article>
      </div>
    </>
  );
}

function KpiCard({
  tone,
  icon,
  label,
  value,
  meta,
}: {
  tone: "blue" | "green" | "purple" | "cyan" | "amber" | "rose";
  icon: React.ReactNode;
  label: string;
  value: string;
  meta: string;
}) {
  return (
    <article className="usage-kpi-card">
      <div className="usage-kpi-card__icon" data-tone={tone} aria-hidden="true">
        {icon}
      </div>
      <div className="usage-kpi-card__body">
        <span className="usage-kpi-card__label">{label}</span>
        <strong className="usage-kpi-card__value">{value}</strong>
        <span className="usage-kpi-card__meta">{meta}</span>
      </div>
    </article>
  );
}
