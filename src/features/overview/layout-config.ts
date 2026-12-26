import { z } from "zod";

export const OVERVIEW_LAYOUT_STORAGE_KEY = "developer-toolbox.overview-layout.v1";

export type OverviewWidgetSpan = 3 | 4 | 6 | 8 | 12;

export type OverviewWidgetType = z.infer<typeof widgetTypeSchema>;

export type OverviewWidgetCategory = "指标卡片" | "图表分析" | "日程与工作台" | "快捷操作";

export type OverviewWidgetMeta = {
  type: OverviewWidgetType;
  title: string;
  description: string;
  category: OverviewWidgetCategory;
  defaultSpan: OverviewWidgetSpan;
  allowedSpans: readonly OverviewWidgetSpan[];
};

export const OVERVIEW_WIDGET_CATALOG: readonly OverviewWidgetMeta[] = [
  {
    type: "kpi-agent-runs",
    title: "Agent 执行次数",
    description: "统计当前时间范围内的 Agent 任务次数、成功/失败数与成功率。",
    category: "指标卡片",
    defaultSpan: 3,
    allowedSpans: [3, 4, 6],
  },
  {
    type: "kpi-model-calls",
    title: "模型调用次数",
    description: "展示总调用次数及 Agent / 对话 / 摘要调用拆解。",
    category: "指标卡片",
    defaultSpan: 3,
    allowedSpans: [3, 4, 6],
  },
  {
    type: "kpi-tool-calls",
    title: "工具执行次数",
    description: "汇总 Agent 工具调用总量与参与工具种类。",
    category: "指标卡片",
    defaultSpan: 3,
    allowedSpans: [3, 4, 6],
  },
  {
    type: "kpi-tokens",
    title: "Token 消耗总览",
    description: "汇总输入与输出 Token 总量及吞吐速率。",
    category: "指标卡片",
    defaultSpan: 3,
    allowedSpans: [3, 4, 6],
  },
  {
    type: "kpi-ttft",
    title: "首字延迟 (TTFT)",
    description: "显示平均首字延迟、总耗时与平均输出速率。",
    category: "指标卡片",
    defaultSpan: 3,
    allowedSpans: [3, 4, 6],
  },
  {
    type: "chart-token-trend",
    title: "Token 使用趋势",
    description: "折线面积图，支持切换 Input、Output、缓存与命中率。",
    category: "图表分析",
    defaultSpan: 8,
    allowedSpans: [6, 8, 12],
  },
  {
    type: "chart-model-share",
    title: "模型使用占比",
    description: "环形图与明细表，支持按 Token 或调用次数切换。",
    category: "图表分析",
    defaultSpan: 4,
    allowedSpans: [4, 6, 8, 12],
  },
  {
    type: "chart-project-share",
    title: "项目会话数占比",
    description: "环形图展示各项目与分组的会话及 Agent 执行占比。",
    category: "图表分析",
    defaultSpan: 4,
    allowedSpans: [4, 6, 8],
  },
  {
    type: "chart-tool-ranking",
    title: "工具执行排行",
    description: "对比核心工具的成功与失败次数，排除 MCP 和沙箱等内部操作。",
    category: "图表分析",
    defaultSpan: 6,
    allowedSpans: [4, 6, 8, 12],
  },
  {
    type: "chart-mcp-tool-ranking",
    title: "MCP 工具调用排行",
    description: "按 MCP 工具对比调用成功和失败次数。",
    category: "图表分析",
    defaultSpan: 6,
    allowedSpans: [4, 6, 8, 12],
  },
  {
    type: "chart-skill-ranking",
    title: "技能使用排行",
    description: "按技能激活次数统计，重复读取技能文件不重复计数。",
    category: "图表分析",
    defaultSpan: 6,
    allowedSpans: [4, 6, 8, 12],
  },
  {
    type: "chart-latency-trend",
    title: "延迟与耗时趋势",
    description: "双轴柱折图展示首字延迟 (TTFT) 与平均总耗时。",
    category: "图表分析",
    defaultSpan: 6,
    allowedSpans: [6, 8, 12],
  },
  {
    type: "widget-today-todos",
    title: "今日待办事项",
    description: "读取日程模块今日真实任务，支持直接勾选完成与快速跳转。",
    category: "日程与工作台",
    defaultSpan: 4,
    allowedSpans: [4, 6, 8],
  },
  {
    type: "widget-workspace-assets",
    title: "工具箱资产概况",
    description: "汇总模型供应商、MCP 插件、提示词、知识库、云文档、数据库与接口数据。",
    category: "日程与工作台",
    defaultSpan: 4,
    allowedSpans: [4, 6, 8, 12],
  },
  {
    type: "widget-recent-logs",
    title: "最近 AI 调用动态",
    description: "展示最新模型与 Agent 请求记录，点击详情打开诊断模态框。",
    category: "日程与工作台",
    defaultSpan: 8,
    allowedSpans: [6, 8, 12],
  },
  {
    type: "widget-quick-actions",
    title: "快捷工作台入口",
    description: "一键直达 AI 对话、终端、数据库、接口、云文档与使用分析设置页。",
    category: "快捷操作",
    defaultSpan: 4,
    allowedSpans: [4, 6, 8, 12],
  },
];

export const widgetMetaMap = new Map<OverviewWidgetType, OverviewWidgetMeta>(
  OVERVIEW_WIDGET_CATALOG.map((item) => [item.type, item]),
);

export type OverviewWidgetInstance = {
  id: string;
  type: OverviewWidgetType;
  span: OverviewWidgetSpan;
};

export const DEFAULT_OVERVIEW_LAYOUT: OverviewWidgetInstance[] = [
  { id: "w-agent", type: "kpi-agent-runs", span: 3 },
  { id: "w-models", type: "kpi-model-calls", span: 3 },
  { id: "w-tools", type: "kpi-tool-calls", span: 3 },
  { id: "w-tokens", type: "kpi-tokens", span: 3 },
  { id: "w-trend", type: "chart-token-trend", span: 8 },
  { id: "w-model-share", type: "chart-model-share", span: 4 },
  { id: "w-project-share", type: "chart-project-share", span: 4 },
  { id: "w-todos", type: "widget-today-todos", span: 4 },
  { id: "w-assets", type: "widget-workspace-assets", span: 4 },
];

const spanSchema = z.union([
  z.literal(3),
  z.literal(4),
  z.literal(6),
  z.literal(8),
  z.literal(12),
]);

const widgetTypeSchema = z.enum([
  "kpi-agent-runs",
  "kpi-model-calls",
  "kpi-tool-calls",
  "kpi-tokens",
  "kpi-ttft",
  "chart-token-trend",
  "chart-model-share",
  "chart-project-share",
  "chart-tool-ranking",
  "chart-mcp-tool-ranking",
  "chart-skill-ranking",
  "chart-latency-trend",
  "widget-today-todos",
  "widget-workspace-assets",
  "widget-recent-logs",
  "widget-quick-actions",
]);

const layoutSchema = z.object({
  version: z.literal(1),
  items: z.array(
    z.object({
      id: z.string().min(1),
      type: widgetTypeSchema,
      span: spanSchema,
    }),
  ).min(0),
});

function uniqueWidgets(items: OverviewWidgetInstance[]) {
  const seen = new Set<OverviewWidgetType>();
  return items.filter(({ type }) => {
    if (seen.has(type)) return false;
    seen.add(type);
    return true;
  });
}

export function loadOverviewLayout(): OverviewWidgetInstance[] {
  try {
    const raw = localStorage.getItem(OVERVIEW_LAYOUT_STORAGE_KEY);
    if (!raw) return DEFAULT_OVERVIEW_LAYOUT.map((item) => ({ ...item }));
    const parsed = layoutSchema.parse(JSON.parse(raw));
    return uniqueWidgets(parsed.items);
  } catch {
    return DEFAULT_OVERVIEW_LAYOUT.map((item) => ({ ...item }));
  }
}

export function saveOverviewLayout(items: OverviewWidgetInstance[]): boolean {
  try {
    localStorage.setItem(
      OVERVIEW_LAYOUT_STORAGE_KEY,
      JSON.stringify({ version: 1, items: uniqueWidgets(items) }),
    );
    return true;
  } catch {
    return false;
  }
}

export function spanLabel(span: OverviewWidgetSpan): string {
  switch (span) {
    case 3: return "1/4";
    case 4: return "1/3";
    case 6: return "1/2";
    case 8: return "2/3";
    case 12: return "整行";
  }
}
