import type { LucideIcon } from "lucide-react";
import {
  Cable,
  CalendarDays,
  RadioTower,
  Cpu,
  Database,
  FileText,
  FolderSearch2,
  BookOpen,
  LayoutDashboard,
  MessageSquare,
  Network,
  Sparkles,
  Terminal,
  Variable,
} from "lucide-react";

export type NavigationItem = {
  icon: LucideIcon;
  label: string;
  path: string;
};

export type NavigationGroup = {
  children: readonly NavigationItem[];
  icon: LucideIcon;
  id: "overview" | "ai" | "files" | "schedule" | "terminal" | "system" | "database" | "api";
  label: string;
  path?: string;
};

export const defaultHomePath = "/overview";

export const navigationGroups: readonly NavigationGroup[] = [
  { id: "overview", label: "概览", icon: LayoutDashboard, path: "/overview", children: [] },
  { id: "api", label: "接口", icon: RadioTower, path: "/api", children: [] },
  { id: "database", label: "数据库", icon: Database, path: "/database", children: [] },
  {
    id: "ai",
    label: "AI",
    icon: Sparkles,
    children: [
      { label: "AI 对话", path: "/ai/chat", icon: MessageSquare },
      { label: "知识库", path: "/ai/knowledge", icon: BookOpen },
      { label: "提示词", path: "/ai/prompt", icon: FileText },
    ],
  },
  {
    id: "files",
    label: "文件",
    icon: FolderSearch2,
    children: [
      { label: "云文档", path: "/files/drafts", icon: FileText },
      { label: "文件管理", path: "/files/explorer", icon: FolderSearch2 },
    ],
  },
  { id: "schedule", label: "日程", icon: CalendarDays, path: "/schedule", children: [] },
  {
    id: "terminal",
    label: "终端",
    icon: Terminal,
    path: "/terminal/local",
    children: [],
  },
  { id: "system", label: "系统", icon: Cpu, path: "/system/ports", children: [] },
];

export const systemSections = [
  { label: "进程与连接", path: "/system/ports", icon: Cable },
  { label: "环境变量", path: "/system/environment", icon: Variable },
  { label: "网络", path: "/system/network", icon: Network },
] as const;

export type SystemPath = typeof systemSections[number]["path"];

export function isSystemPath(path: string): path is SystemPath {
  return systemSections.some(section => section.path === path);
}

export const systemWorkspacePath = systemSections[0].path;

// Deep links and route measurements keep their own paths. A workspace has one
// lifetime for tab close, split view and unsaved PATH drafts.
export function workspaceTabPath(path: string): string {
  return isSystemPath(path) ? systemWorkspacePath : path;
}

export const workspaceEmptyPath = "/workspace/empty";

export const workspaceNavigationItems: readonly NavigationItem[] =
  navigationGroups.flatMap((group) =>
    group.path
      ? [{ icon: group.icon, label: group.label, path: group.path }]
      : group.children,
  );

export function workspaceNavigationItem(path: string): NavigationItem | undefined {
  return workspaceNavigationItems.find((item) => item.path === path);
}

const settingsRouteLabels = {
  "/settings/appearance": "外观设置",
  "/settings/sync": "同步设置",
  "/settings/notifications": "通知设置",
  "/settings/about": "关于",
  "/settings/developer": "开发者模式",
  "/settings/ai/agent": "智能体配置",
  "/settings/ai/usage": "使用分析",
  "/settings/ai/providers": "模型供应商",
  "/settings/ai/models": "模型池",
  "/settings/ai/web-search": "联网搜索",
  "/settings/ai/translation": "翻译配置",
  "/settings/ai/general": "通用",
  "/settings/ai/plugins": "插件",
  "/settings/ai/mcp-market": "MCP 市场",
  "/settings/ai/vector-databases": "向量数据库引擎",
  "/settings/ai/parser-engines": "解析引擎",
};

export type SettingsPath = keyof typeof settingsRouteLabels;

export function isSettingsPath(path: string): path is SettingsPath {
  return Object.hasOwn(settingsRouteLabels, path);
}

export const routeLabels = new Map<string, string>([
  ...workspaceNavigationItems.map((item): [string, string] => [item.path, item.label]),
  [workspaceEmptyPath, "空工作区"],
  ["/settings", "设置"],
  ...Object.entries(settingsRouteLabels),
  ["/system/processes", "进程与连接"],
  ["/system/environment", "环境变量"],
  ["/system/network", "网络"],
]);
