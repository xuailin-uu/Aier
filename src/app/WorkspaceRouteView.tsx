import { memo, Suspense, type ReactNode } from "react";

import { lazyThemedFeature } from "../components/shell/lazy-themed-feature";
import { RoutePerformance } from "../components/shell/RoutePerformance";
import { workspaceEmptyPath } from "../lib/workspace-navigation";
import { workspaceFeatureLoaders } from "../lib/workspace-preload";
import { WorkspaceEmptyPage } from "../routes/WorkspaceEmptyPage";

const ApiCapturePage = lazyThemedFeature(workspaceFeatureLoaders["/api"], module => module.ApiCapturePage);
const DatabasePage = lazyThemedFeature(workspaceFeatureLoaders["/database"], module => module.DatabasePage);
const LocalTerminalPage = lazyThemedFeature(workspaceFeatureLoaders["/terminal/local"], module => module.LocalTerminalPage);
const AiChatPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/chat"], module => module.AiChatPage);
const KnowledgeLibraryPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/knowledge"], module => module.KnowledgeLibraryPage);
const PromptLibraryPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/prompt"], module => module.PromptLibraryPage);
const FileManagerPage = lazyThemedFeature(workspaceFeatureLoaders["/files/explorer"], module => module.FileManagerPage);
const QuickDraftPage = lazyThemedFeature(workspaceFeatureLoaders["/files/drafts"], module => module.CloudDocumentsEntry);
const PortProcessesPage = lazyThemedFeature(workspaceFeatureLoaders["/system/ports"], module => module.PortProcessesPage);
const NetworkPage = lazyThemedFeature(workspaceFeatureLoaders["/system/network"], module => module.NetworkPage);
const EnvironmentVariablesPage = lazyThemedFeature(workspaceFeatureLoaders["/system/environment"], module => module.EnvironmentVariablesPage);

function featureContent(path: string, content: ReactNode, loading: string) {
  return <Suspense fallback={<div className="route-loading">{loading}</div>}>
    <RoutePerformance path={path}>{content}</RoutePerformance>
  </Suspense>;
}

type WorkspaceRouteViewProps = {
  path: string;
};

export const WorkspaceRouteView = memo(function WorkspaceRouteView({ path }: WorkspaceRouteViewProps) {
  switch (path) {
    case "/api":
      return featureContent(path, <ApiCapturePage />, "正在加载接口…");
    case "/database":
      return featureContent(path, <DatabasePage />, "正在加载数据库…");
    case "/ai/chat":
      return featureContent(path, <AiChatPage />, "正在加载 AI 对话…");
    case "/ai/knowledge":
      return featureContent(path, <KnowledgeLibraryPage />, "正在加载知识库…");
    case "/ai/prompt":
      return featureContent(path, <PromptLibraryPage />, "正在加载提示词…");
    case "/terminal/local":
      return featureContent(path, <LocalTerminalPage />, "正在加载终端资产…");
    case "/files/explorer":
      return featureContent(path, <FileManagerPage />, "正在加载文件管理…");
    case "/files/drafts":
      return featureContent(path, <QuickDraftPage />, "正在加载云文档…");
    case "/system/ports":
      return featureContent(path, <PortProcessesPage />, "正在加载端口与进程…");
    case "/system/network":
      return featureContent(path, <NetworkPage />, "正在加载网络工具…");
    case "/system/environment":
      return featureContent(path, <EnvironmentVariablesPage />, "正在加载环境变量…");
    case workspaceEmptyPath:
      return <RoutePerformance path={path}><WorkspaceEmptyPage /></RoutePerformance>;
    default:
      return null;
  }
});
