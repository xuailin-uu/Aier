import { memo, Suspense, useEffect, useState, type ReactNode } from "react";

import { lazyThemedFeature } from "../components/shell/lazy-themed-feature";
import { RoutePerformance } from "../components/shell/RoutePerformance";
import { workspaceEmptyPath } from "../lib/workspace-navigation";
import { loadedOverview, loadOverviewBundle, workspaceFeatureLoaders } from "../lib/workspace-preload";
import { useWorkspaceVisible } from "../lib/workspace-resources";
import { WorkspaceEmptyPage } from "../routes/WorkspaceEmptyPage";

const RetryOverview = lazyThemedFeature(loadOverviewBundle, module => module.OverviewPage);
const ApiCapturePage = lazyThemedFeature(workspaceFeatureLoaders["/api"], module => module.ApiCapturePage);
const DatabasePage = lazyThemedFeature(workspaceFeatureLoaders["/database"], module => module.DatabasePage);
const SchedulePage = lazyThemedFeature(workspaceFeatureLoaders["/schedule"], module => module.SchedulePage);
const LocalTerminalPage = lazyThemedFeature(workspaceFeatureLoaders["/terminal/local"], module => module.LocalTerminalPage);
const AiChatPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/chat"], module => module.AiChatPage);
const KnowledgeLibraryPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/knowledge"], module => module.KnowledgeLibraryPage);
const PromptLibraryPage = lazyThemedFeature(workspaceFeatureLoaders["/ai/prompt"], module => module.PromptLibraryPage);
const FileManagerPage = lazyThemedFeature(workspaceFeatureLoaders["/files/explorer"], module => module.FileManagerPage);
const QuickDraftPage = lazyThemedFeature(workspaceFeatureLoaders["/files/drafts"], module => module.CloudDocumentsEntry);
const SystemWorkspace = lazyThemedFeature(() => import("./SystemWorkspace"), module => module.SystemWorkspace);

function loadingState(message: string) {
  return <div className="route-loading loading-state loading-state--fill" role="status">{message}</div>;
}

// The first Suspense retry can wait behind React's fallback throttle even
// after both modules have arrived. Mount the real route at their resolution.
// Until then the status is outside RoutePerformance and owns no queries.
function OverviewRoute() {
  const active = useWorkspaceVisible();
  const [bundle, setBundle] = useState<ReturnType<typeof loadedOverview> | "retry">(
    () => active ? loadedOverview() : undefined,
  );
  useEffect(() => {
    if (!active || bundle) return;
    let disposed = false;
    void loadOverviewBundle().then(
      value => { if (!disposed) setBundle(value); },
      () => { if (!disposed) setBundle("retry"); },
    );
    return () => { disposed = true; };
  }, [active, bundle]);
  const loading = "正在加载概览…";
  if (!bundle) return loadingState(loading);
  if (bundle === "retry") return featureContent("/overview", <RetryOverview />, loading);
  const { OverviewPage, Theme } = bundle;
  return featureContent("/overview", <Theme><OverviewPage /></Theme>, loading);
}

function featureContent(path: string, content: ReactNode, loading: string) {
  return <Suspense fallback={loadingState(loading)}>
    <RoutePerformance path={path}>{content}</RoutePerformance>
  </Suspense>;
}

type WorkspaceRouteViewProps = {
  path: string;
};

export const WorkspaceRouteView = memo(function WorkspaceRouteView({ path }: WorkspaceRouteViewProps) {
  switch (path) {
    case "/overview":
      return <OverviewRoute />;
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
    case "/schedule":
      return featureContent(path, <SchedulePage />, "正在加载日程…");
    case "/terminal/local":
      return featureContent(path, <LocalTerminalPage />, "正在加载终端资产…");
    case "/files/explorer":
      return featureContent(path, <FileManagerPage />, "正在加载文件管理…");
    case "/files/drafts":
      return featureContent(path, <QuickDraftPage />, "正在加载云文档…");
    case "/system/ports":
    case "/system/network":
    case "/system/environment":
      return <Suspense fallback={<div className="route-loading loading-state loading-state--fill" role="status">正在加载系统工具…</div>}><SystemWorkspace /></Suspense>;
    case workspaceEmptyPath:
      return <RoutePerformance path={path}><WorkspaceEmptyPage /></RoutePerformance>;
    default:
      return null;
  }
});
