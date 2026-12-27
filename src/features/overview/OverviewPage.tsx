import { lazy, Suspense, useMemo, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { usePageValue, useWorkspaceTabLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { isTauri } from "@tauri-apps/api/core";
import { useNavigate } from "react-router-dom";
import type { DragEndEvent } from "@dnd-kit/core";
import { SortableContext, arrayMove, rectSortingStrategy } from "@dnd-kit/sortable";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { KpiCard } from "../../components/ui/KpiCard";
import { DragDropContext, DragHandle, useSortableDrag } from "../../components/ui/DragDrop";
import { Dialog } from "radix-ui";
import {
  Activity,
  BarChart3,
  BookOpen,
  Bot,
  CalendarDays,
  Check,
  Clock,
  Cpu,
  Database,
  FileText,
  LayoutGrid,
  MessageSquare,
  PanelsTopLeft,
  Plus,
  Puzzle,
  RadioTower,
  RefreshCw,
  RotateCcw,
  Terminal,
  Trash2,
  Wrench,
} from "lucide-react";

import {
  showSaveSuccessToast,
  severeToastClassName,
} from "../../components/ui/Sonner";
import {
  ModelShareSwitch,
  UsageChart,
  UsageSkeleton,
  useUsageCharts,
  isUsageChart,
  type ModelShareMetric,
  formatDateTime,
  formatExactCount,
  formatLatencyMs,
  formatPercent,
  formatTokenCount,
  sourceLabel,
  statusTone,
  UsageRangePicker,
  useAiUsageAnalytics,
  useAiUsageLogs,
  formatTokenTotal,
  modelCallBreakdown,
  type AiUsageLogItem,
  type AiUsageRange,
} from "../ai-usage/overview";
import { AiEntityIcon } from "../ai-settings/identity";
import { readTodayScheduleSnapshot, toggleTodayTodo } from "../schedule/today";
import {
  DEFAULT_OVERVIEW_LAYOUT,
  OVERVIEW_WIDGET_CATALOG,
  loadOverviewLayout,
  saveOverviewLayout,
  spanLabel,
  widgetMetaMap,
  type OverviewWidgetCategory,
  type OverviewWidgetInstance,
  type OverviewWidgetSpan,
  type OverviewWidgetType,
} from "./layout-config";
import "./overview.css";

const UsageLogDetailModal = lazy(() =>
  import("../ai-usage").then(({ UsageLogDetailModal }) => ({ default: UsageLogDetailModal })),
);

export function OverviewPage() {
  const visible = useWorkspaceVisible();
  const [editing, setEditing] = useState(false);
  const [managerOpen, setManagerOpen] = useState(false);
  useWorkspaceTabLease("/overview", editing || managerOpen);

  // Keep the edit session across pane changes without keeping chart instances,
  // analytics observers or yesterday's calendar snapshot alive.
  return visible ? <OverviewContent editing={editing} onToggleEditing={() => setEditing(value => !value)}
    managerOpen={managerOpen} setManagerOpen={setManagerOpen} /> : null;
}

function OverviewContent({ editing, onToggleEditing, managerOpen, setManagerOpen }: {
  editing: boolean;
  onToggleEditing: () => void;
  managerOpen: boolean;
  setManagerOpen: (open: boolean) => void;
}) {
  const desktop = isTauri();
  const navigate = useNavigate();
  const [range, setRange] = usePageValue<AiUsageRange>("/overview", "range", "days7");
  const [layout, setLayout] = useState<OverviewWidgetInstance[]>(loadOverviewLayout);
  const [selectedLog, setSelectedLog] = usePageValue<Pick<AiUsageLogItem, "id" | "isLegacy"> | null>("/overview", "log", null);
  const [todos, setTodos] = useState(readTodayScheduleSnapshot);

  const analyticsQuery = useAiUsageAnalytics({ range, model: null, projectGroupId: null, outcome: null });
  const [metric, setMetric] = usePageValue<ModelShareMetric>("/overview", "metric", "tokens");
  const showCharts = layout.some((item) => isUsageChart(item.type) || item.type.startsWith("kpi-"));
  const charts = useUsageCharts(desktop && showCharts);
  const showLogs = layout.some((item) => item.type === "widget-recent-logs");
  const logsQuery = useAiUsageLogs(
    {
      range,
      search: null,
      model: null,
      projectGroupId: null,
      outcome: null,
      statusClass: null,
      page: 1,
      pageSize: 6,
      sortBy: "createdAt",
      sortDir: "desc",
    },
    showLogs,
  );

  const data = analyticsQuery.data;
  const recentLogs = logsQuery.data?.items ?? [];

  const persistLayout = (next: OverviewWidgetInstance[]) => {
    if (!saveOverviewLayout(next)) {
      toast.error("未能保存概览布局", { className: severeToastClassName });
      return false;
    }
    setLayout(next);
    return true;
  };

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const oldIdx = layout.findIndex((item) => item.id === active.id);
    const newIdx = layout.findIndex((item) => item.id === over.id);
    if (oldIdx < 0 || newIdx < 0) return;
    persistLayout(arrayMove(layout, oldIdx, newIdx));
  };

  const handleResize = (id: string, nextSpan: OverviewWidgetSpan) => {
    persistLayout(layout.map((item) => (item.id === id ? { ...item, span: nextSpan } : item)));
  };

  const handleRemove = (id: string) => {
    persistLayout(layout.filter((item) => item.id !== id));
  };

  const handleAddWidget = (type: OverviewWidgetType) => {
    if (layout.some((item) => item.type === type)) return;
    const meta = widgetMetaMap.get(type);
    if (!meta) return;
    const instance: OverviewWidgetInstance = {
      id: type,
      type,
      span: meta.defaultSpan,
    };
    if (!persistLayout([...layout, instance])) return;
    showSaveSuccessToast(`已添加“${meta.title}”`);
  };

  const handleResetLayout = () => {
    const reset = DEFAULT_OVERVIEW_LAYOUT.map((item) => ({ ...item }));
    if (!persistLayout(reset)) return;
    showSaveSuccessToast("已恢复默认概览布局");
  };

  const handleToggleTodo = (itemId: string, key: string) => {
    try {
      setTodos(toggleTodayTodo(itemId, key));
    } catch {
      toast.error("未能保存待办状态", { className: severeToastClassName });
    }
  };

  const handleRefresh = () => {
    setTodos(readTodayScheduleSnapshot());
    if (!desktop) return;
    if (showCharts && charts.isError) void charts.refetch();
    void analyticsQuery.refetch();
    if (showLogs) void logsQuery.refetch();
  };

  const categories = useMemo(() => {
    const map = new Map<OverviewWidgetCategory, typeof OVERVIEW_WIDGET_CATALOG[number][]>();
    for (const item of OVERVIEW_WIDGET_CATALOG) {
      const list = map.get(item.category) ?? [];
      list.push(item);
      map.set(item.category, list);
    }
    return [...map.entries()];
  }, []);

  const activeWidgets = new Map(layout.map((item) => [item.type, item.id]));

  const renderWidgetContent = (instance: OverviewWidgetInstance): ReactNode => {
    switch (instance.type) {
      case "widget-today-todos":
        return (
          <div className="ov-todo-widget">
            <div className="ov-todo-summary">
              <span>{todos.date}</span>
              <span>已完成 {todos.completed} / {todos.total}{todos.total > 0 && ` (${Math.round(todos.completed / todos.total * 100)}%)`}</span>
            </div>
            <div className="ov-todo-progress" aria-hidden="true">
              <div
                className="ov-todo-progress__bar"
                style={{ width: `${todos.total > 0 ? Math.round((todos.completed / todos.total) * 100) : 0}%` }}
              />
            </div>
            {!todos.writable ? (
              <div role="alert">无法读取个人日程，请到日程管理检查本地数据。</div>
            ) : todos.entries.length === 0 ? (
              <div className="ov-empty-inline">今日暂无日程或待办事项</div>
            ) : (
              <ul className="ov-todo-list">
                {todos.entries.map((entry) => (
                  <li key={entry.id} className={entry.status === "done" ? "is-done" : undefined}>
                    <button
                      type="button"
                      className="ov-todo-check"
                      aria-label={entry.status === "done" ? `标记“${entry.title}”未完成` : `标记“${entry.title}”已完成`}
                      aria-pressed={entry.status === "done"}
                      onClick={() => handleToggleTodo(entry.itemId, entry.key)}
                    >
                      {entry.status === "done" && <Check size={12} aria-hidden="true" />}
                    </button>
                    <div className="ov-todo-text">
                      <span title={entry.title}>{entry.title}</span>
                      <small>{entry.groupName} · {entry.timeRange}</small>
                    </div>
                  </li>
                ))}
              </ul>
            )}
            <button type="button" className="ov-inline-link" onClick={() => navigate("/schedule")}>
              前往日程管理 →
            </button>
          </div>
        );
      case "widget-recent-logs":
        if (!desktop) return <div className="ov-empty-inline">请在桌面端查看</div>;
        if (logsQuery.isError) return <div role="alert">读取调用记录失败：{logsQuery.error.message}</div>;
        if (logsQuery.isPending) return <div className="ov-empty-inline" role="status">正在读取调用记录…</div>;
        return recentLogs.length === 0 ? (
          <div className="ov-empty-inline">暂无最近模型调用记录</div>
        ) : (
          <div className="ov-recent-logs">
            {recentLogs.map((item) => (
              <div key={`${item.isLegacy ? "m" : "l"}-${item.id}`} className="ov-log-row">
                <div className="ov-log-row__main">
                  <AiEntityIcon icon={item.modelIcon} kind="model" modelId={item.modelId ?? item.modelName} />
                  <strong>{item.modelName}</strong>
                  <span className="usage-pill" data-tone={item.source === "agent" ? "primary" : "neutral"}>
                    {sourceLabel(item.source)}
                  </span>
                  <span className="usage-status-badge" data-tone={statusTone(item.statusCode)}>
                    {item.statusCode ?? "—"}
                  </span>
                </div>
                <div className="ov-log-row__meta">
                  <span>{formatTokenTotal(item.inputTokens, item.outputTokens)} tok</span>
                  <span>{formatLatencyMs(item.firstTokenMs)}</span>
                  <span>{formatDateTime(item.createdAt).slice(5, 16)}</span>
                  <button
                    type="button"
                    className="usage-detail-link"
                    onClick={() => setSelectedLog({ id: item.id, isLegacy: item.isLegacy })}
                  >
                    详情
                  </button>
                </div>
              </div>
            ))}
            <button type="button" className="ov-inline-link" onClick={() => navigate("/settings/ai/usage")}>
              查看完整调用记录 →
            </button>
          </div>
        );
      case "widget-quick-actions":
        return (
          <div className="ov-quick-grid">
            <QuickAction icon={<MessageSquare size={16} />} label="AI 对话" onClick={() => navigate("/ai/chat")} />
            <QuickAction icon={<BarChart3 size={16} />} label="使用分析" onClick={() => navigate("/settings/ai/usage")} />
            <QuickAction icon={<CalendarDays size={16} />} label="日程规划" onClick={() => navigate("/schedule")} />
            <QuickAction icon={<Terminal size={16} />} label="本地终端" onClick={() => navigate("/terminal/local")} />
            <QuickAction icon={<Database size={16} />} label="数据库" onClick={() => navigate("/database")} />
            <QuickAction icon={<RadioTower size={16} />} label="接口调试" onClick={() => navigate("/api")} />
          </div>
        );
    }

    if (!desktop) return <div className="ov-empty-inline">请在桌面端查看</div>;
    if (!data && analyticsQuery.isError) return <div className="ov-empty-inline">读取失败</div>;
    if (isUsageChart(instance.type)) {
      if (charts.isError) return <div role="alert">图表加载失败，请刷新重试。</div>;
      return (
        <UsageChart
          type={instance.type}
          charts={charts.data}
          data={analyticsQuery.isFetching ? undefined : data}
          metric={metric}
          compact={instance.span <= 4}
          overview
        />
      );
    }

    if (!data) return <UsageSkeleton label="正在加载使用指标" height={58} />;
    const s = data.summary;
    switch (instance.type) {
      case "kpi-agent-runs":
        return (
          <KpiCard
            tone="blue"
            trend={charts.data && <charts.data.UsageSparkline data={data} metric="agentRuns" />}
            icon={<Bot size={20} aria-hidden="true" />}
            value={formatExactCount(s.agentRuns)}
            badge={s.agentSuccessRate !== null ? `成功率 ${formatPercent(s.agentSuccessRate)}` : "成功率 —"}
            meta={`${s.agentCompleted} 成功 · ${s.agentFailed} 失败${s.agentCancelled > 0 ? ` · ${s.agentCancelled} 取消` : ""}`}
          />
        );
      case "kpi-model-calls":
        return (
          <KpiCard
            tone="purple"
            trend={charts.data && <charts.data.UsageSparkline data={data} metric="modelCalls" />}
            icon={<Cpu size={20} aria-hidden="true" />}
            value={formatExactCount(s.modelCalls)}
            badge={range === "days7" || range === "days30" ? modelCallBreakdown(data) : undefined}
            meta={`Agent ${s.agentModelCalls} · 对话 ${s.chatModelCalls}`}
          />
        );
      case "kpi-tool-calls":
        return (
          <KpiCard
            tone="cyan"
            trend={charts.data && <charts.data.UsageSparkline data={data} metric="toolCalls" />}
            icon={<Wrench size={20} aria-hidden="true" />}
            value={formatExactCount(s.toolCalls)}
            badge={`${s.uniqueToolCount} 种工具`}
            meta={data.toolRanking[0] ? `高频核心工具：${data.toolRanking[0].toolName}` : "暂无核心工具执行记录"}
          />
        );
      case "kpi-tokens":
        return (
          <KpiCard
            tone="amber"
            trend={charts.data && <charts.data.UsageSparkline data={data} metric="tokens" />}
            icon={<Activity size={20} aria-hidden="true" />}
            value={formatTokenTotal(s.totalInputTokens, s.totalOutputTokens)}
            badge={s.tpm !== null ? `${formatTokenCount(s.tpm)} TPM` : undefined}
            meta={`入 ${formatTokenCount(s.totalInputTokens)} / 出 ${formatTokenCount(s.totalOutputTokens)}`}
          />
        );
      case "kpi-ttft":
        return (
          <KpiCard
            tone="rose"
            trend={charts.data && <charts.data.UsageSparkline data={data} metric="avgFirstTokenMs" />}
            icon={<Clock size={20} aria-hidden="true" />}
            value={formatLatencyMs(s.avgFirstTokenMs)}
            badge={s.avgOutputTps !== null ? `${s.avgOutputTps.toFixed(1)} tok/s` : undefined}
            meta={s.avgTotalDurationMs !== null ? `平均总耗时 ${formatLatencyMs(s.avgTotalDurationMs)}` : "暂无耗时记录"}
          />
        );
      case "widget-workspace-assets":
        return (
          <div className="ov-assets-grid">
            <AssetTile icon={<Cpu size={15} />} label="模型 / 供应商" value={`${data.assets.models} / ${data.assets.providers}`} onClick={() => navigate("/settings/ai/models")} />
            <AssetTile icon={<Puzzle size={15} />} label="MCP 插件" value={`${data.assets.mcpEnabled} / ${data.assets.mcpPlugins}`} onClick={() => navigate("/settings/ai/plugins")} />
            <AssetTile icon={<MessageSquare size={15} />} label="AI 会话" value={String(s.conversationCount)} onClick={() => navigate("/ai/chat")} />
            <AssetTile icon={<BookOpen size={15} />} label="知识库 / 文档" value={`${data.assets.knowledgeBases} / ${data.assets.knowledgeDocuments}`} onClick={() => navigate("/ai/knowledge")} />
            <AssetTile icon={<FileText size={15} />} label="提示词 / 云文档" value={`${data.assets.prompts} / ${data.assets.cloudDrafts}`} onClick={() => navigate("/ai/prompt")} />
            <AssetTile icon={<Database size={15} />} label="数据库 / 接口" value={`${data.assets.databaseConnections} / ${data.assets.apiCollections}`} onClick={() => navigate("/database")} />
            <AssetTile icon={<RadioTower size={15} />} label="接口历史" value={String(data.assets.apiRequests)} onClick={() => navigate("/api")} />
            <AssetTile icon={<Terminal size={15} />} label="终端常用命令" value={String(data.assets.terminalCommands)} onClick={() => navigate("/terminal/local")} />
          </div>
        );
    }
  };

  return (
    <div className="overview-page" data-ready={analyticsQuery.isSuccess && !analyticsQuery.isFetching && (!showCharts || charts.isSuccess) && (!showLogs || logsQuery.isSuccess)}>
      <header className="overview-header">
        <div className="overview-header__title">
          <h1>概览</h1>
        </div>
        <div className="overview-header__actions">
          <UsageRangePicker range={range} label="概览统计范围" onChange={setRange} />

          <button
            type="button"
            className="ov-btn"
            onClick={() => setManagerOpen(true)}
          >
            <PanelsTopLeft size={14} aria-hidden="true" />
            组件管理
          </button>

          <button
            type="button"
            className={`ov-btn${editing ? " is-primary" : ""}`}
            aria-pressed={editing}
            onClick={onToggleEditing}
          >
            <LayoutGrid size={14} aria-hidden="true" />
            {editing ? "完成布局" : "自定义布局"}
          </button>

          {editing && (
            <button type="button" className="ov-btn" onClick={handleResetLayout}>
              <RotateCcw size={14} aria-hidden="true" />
              恢复默认
            </button>
          )}

          <button
            type="button"
            className="ov-btn"
            title="刷新数据"
            aria-label="刷新概览数据"
            disabled={analyticsQuery.isFetching || logsQuery.isFetching || charts.isFetching}
            onClick={handleRefresh}
          >
            <RefreshCw size={14} aria-hidden="true" />
            刷新
          </button>
        </div>
      </header>

      {analyticsQuery.isError && (
        <div className="usage-env-banner is-error" role="alert">读取使用分析失败：{analyticsQuery.error.message}</div>
      )}

      {layout.length === 0 ? (
        <section className="empty-panel ov-empty-board">
          <LayoutGrid size={28} aria-hidden="true" />
          <h2>概览画布为空</h2>
          <p>添加指标、图表、今日待办或快捷入口。</p>
          <div className="ov-empty-board__actions">
            <button type="button" className="ov-btn is-primary" onClick={() => setManagerOpen(true)}>
              <PanelsTopLeft size={14} aria-hidden="true" />
              组件管理
            </button>
            <button type="button" className="ov-btn" onClick={handleResetLayout}>
              恢复默认布局
            </button>
          </div>
        </section>
      ) : (
        <DragDropContext onDragEnd={handleDragEnd}>
          <SortableContext items={layout.map((i) => i.id)} strategy={rectSortingStrategy}>
            <div className={`overview-grid${editing ? " is-editing" : ""}`}>
              {layout.map((instance) => {
                const meta = widgetMetaMap.get(instance.type);
                if (!meta) return null;
                return (
                  <SortableWidgetCard
                    key={instance.id}
                    instance={instance}
                    title={meta.title}
                    allowedSpans={meta.allowedSpans}
                    editing={editing}
                    headerAction={instance.type === "chart-model-share" && <ModelShareSwitch metric={metric} onChange={setMetric} />}
                    onResize={(nextSpan) => handleResize(instance.id, nextSpan)}
                    onRemove={() => handleRemove(instance.id)}
                  >
                    {renderWidgetContent(instance)}
                  </SortableWidgetCard>
                );
              })}
            </div>
          </SortableContext>
        </DragDropContext>
      )}

      <Dialog.Root open={managerOpen} onOpenChange={setManagerOpen}>
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="dialog-content ov-catalog-dialog">
            <header className="usage-log-dialog__header">
              <div>
                <Dialog.Title>组件管理</Dialog.Title>
                <Dialog.Description>添加或移除概览组件。每种组件只能添加一次。</Dialog.Description>
              </div>
              <DialogCloseButton aria-label="关闭组件管理" />
            </header>
            <div className="ov-catalog-body">
              {categories.map(([cat, items]) => (
                <section key={cat} className="ov-catalog-group">
                  <h3>{cat}</h3>
                  <div className="ov-catalog-grid">
                    {items.map((item) => {
                      const activeId = activeWidgets.get(item.type);
                      return (
                        <article key={item.type} className="ov-catalog-card">
                          <div>
                            <strong>
                              {item.title}
                              {activeId && <em className="usage-mini-tag">已在画布</em>}
                            </strong>
                            <p>{item.description}</p>
                          </div>
                          <button
                            type="button"
                            className={activeId ? "button button--destructive" : "button button--primary"}
                            aria-label={`${activeId ? "移除" : "添加"}${item.title}`}
                            onClick={() => activeId ? handleRemove(activeId) : handleAddWidget(item.type)}
                          >
                            {activeId ? <Trash2 size={13} aria-hidden="true" /> : <Plus size={13} aria-hidden="true" />}
                            {activeId ? "移除" : "添加"}
                          </button>
                        </article>
                      );
                    })}
                  </div>
                </section>
              ))}
            </div>
            <footer className="dialog-actions usage-log-dialog__footer">
              <Dialog.Close className="button button--secondary">关闭</Dialog.Close>
            </footer>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>

      {selectedLog && (
        <Suspense fallback={null}>
          <UsageLogDetailModal item={selectedLog} onClose={() => setSelectedLog(null)} />
        </Suspense>
      )}
    </div>
  );
}

function SortableWidgetCard({
  instance,
  title,
  allowedSpans,
  editing,
  headerAction,
  onResize,
  onRemove,
  children,
}: {
  instance: OverviewWidgetInstance;
  title: string;
  allowedSpans: readonly OverviewWidgetSpan[];
  editing: boolean;
  headerAction: ReactNode;
  onResize: (span: OverviewWidgetSpan) => void;
  onRemove: () => void;
  children: ReactNode;
}) {
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, style, dragSource } = useSortableDrag({
    id: instance.id,
    preview: { label: title },
  });

  return (
    <article
      ref={setNodeRef}
      className={`ov-widget drag-owner${editing ? " is-editing" : ""}`}
      data-span={instance.span}
      data-drag-source={dragSource}
      style={style}
    >
      <header className="ov-widget__header">
        <div className="ov-widget__title-wrap">
          <DragHandle
            ref={setActivatorNodeRef}
            aria-label={`拖拽移动 ${title}`}
            title="拖拽排序"
            {...attributes}
            {...listeners}
          />
          <h2>{title}</h2>
        </div>
        {headerAction}
        {editing && (
          <div className="ov-widget__controls">
            <div className="ui-segments" role="group" aria-label={`${title} 宽度`}>
              {allowedSpans.map((span) => (
                <button
                  key={span}
                  type="button"
                  aria-pressed={instance.span === span}
                  onClick={() => onResize(span)}
                >
                  {spanLabel(span)}
                </button>
              ))}
            </div>
            <button
              type="button"
              className="ov-remove-btn"
              title="移除组件"
              aria-label={`移除 ${title}`}
              onClick={onRemove}
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          </div>
        )}
      </header>
      <div className="ov-widget__body">{children}</div>
    </article>
  );
}

function AssetTile({
  icon,
  label,
  value,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  value: string;
  onClick: () => void;
}) {
  return (
    <button type="button" className="ov-asset-tile" onClick={onClick}>
      <span className="ov-asset-tile__icon" aria-hidden="true">{icon}</span>
      <span className="ov-asset-tile__copy">
        <small>{label}</small>
        <strong>{value}</strong>
      </span>
    </button>
  );
}

function QuickAction({
  icon,
  label,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  onClick: () => void;
}) {
  return (
    <button type="button" className="ov-quick-btn" onClick={onClick}>
      <span aria-hidden="true">{icon}</span>
      <span>{label}</span>
    </button>
  );
}
