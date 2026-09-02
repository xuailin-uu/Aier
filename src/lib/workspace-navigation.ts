import type { LucideIcon } from "lucide-react";
import {
  Cable,
  Cpu,
  FileText,
  FolderSearch2,
  Image,
  LayoutDashboard,
  MessageSquare,
  Network,
  Server,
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
  id: "ai" | "files" | "terminal" | "system";
  label: string;
};

export const workbenchItem: NavigationItem = {
  icon: LayoutDashboard,
  label: "工作台",
  path: "/workbench",
};

export const navigationGroups: readonly NavigationGroup[] = [
  {
    id: "ai",
    label: "AI",
    icon: Sparkles,
    children: [
      { label: "AI 对话", path: "/ai/chat", icon: MessageSquare },
      { label: "AI 生图", path: "/ai/image", icon: Image },
      { label: "提示词", path: "/ai/prompt", icon: FileText },
    ],
  },
  {
    id: "files",
    label: "文件",
    icon: FolderSearch2,
    children: [
      { label: "快速草稿", path: "/files/drafts", icon: FileText },
      { label: "文件管理", path: "/files/explorer", icon: FolderSearch2 },
    ],
  },
  {
    id: "terminal",
    label: "终端",
    icon: Terminal,
    children: [
      { label: "本地终端", path: "/terminal/local", icon: Terminal },
      { label: "SSH", path: "/terminal/ssh", icon: Server },
    ],
  },
  {
    id: "system",
    label: "系统",
    icon: Cpu,
    children: [
      { label: "端口与进程", path: "/system/ports", icon: Cable },
      { label: "环境变量", path: "/system/environment", icon: Variable },
      { label: "网络", path: "/system/network", icon: Network },
    ],
  },
];

export const workspaceEmptyPath = "/workspace/empty";

export const workspaceNavigationItems: readonly NavigationItem[] = [
  workbenchItem,
  ...navigationGroups.flatMap((group) => group.children),
];

export function workspaceNavigationItem(path: string): NavigationItem | undefined {
  return workspaceNavigationItems.find((item) => item.path === path);
}

export const routeLabels = new Map<string, string>([
  ...workspaceNavigationItems.map((item): [string, string] => [item.path, item.label]),
  [workspaceEmptyPath, "空工作区"],
  ["/settings", "设置"],
  ["/settings/appearance", "外观设置"],
  ["/settings/ai/providers", "模型供应商"],
  ["/settings/ai/models", "模型池"],
  ["/settings/ai/web-search", "联网搜索"],
  ["/settings/ai/translation", "翻译配置"],
  ["/system/processes", "端口与进程"],
  ["/system/environment", "环境变量"],
  ["/system/network", "网络"],
]);
