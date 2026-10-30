import { lazy, memo, Suspense } from "react";

import { workspaceEmptyPath } from "../lib/workspace-navigation";
import { loadPromptFeature } from "../lib/workspace-preload";
import { WorkspaceEmptyPage } from "../routes";

const ApiCapturePage = lazy(() => import("../features/api-capture").then(module => ({ default: module.ApiCapturePage })));

const DatabasePage = lazy(() => import("../features/database").then((module) => ({ default: module.DatabasePage })));

const LocalTerminalPage = lazy(() =>
  import("../features/local-terminal").then((module) => ({
    default: module.LocalTerminalPage,
  })),
);

const AiChatPage = lazy(() =>
  import("../features/ai-chat").then((module) => ({ default: module.AiChatPage })),
);

const KnowledgeLibraryPage = lazy(() =>
  import("../features/knowledge").then((module) => ({ default: module.KnowledgeLibraryPage })),
);

const PromptLibraryPage = lazy(() =>
  loadPromptFeature().then((module) => ({ default: module.PromptLibraryPage })),
);

const FileManagerPage = lazy(() =>
  import("../features/file-manager").then((module) => ({
    default: module.FileManagerPage,
  })),
);

const QuickDraftPage = lazy(() =>
  import("../features/cloud-documents").then((module) => ({
    default: module.CloudDocumentsEntry,
  })),
);

const PortProcessesPage = lazy(() =>
  import("../features/port-processes").then((module) => ({
    default: module.PortProcessesPage,
  })),
);

const NetworkPage = lazy(() =>
  import("../features/network").then((module) => ({
    default: module.NetworkPage,
  })),
);

const EnvironmentVariablesPage = lazy(() =>
  import("../features/environment-variables").then((module) => ({
    default: module.EnvironmentVariablesPage,
  })),
);

type WorkspaceRouteViewProps = {
  path: string;
};

export const WorkspaceRouteView = memo(function WorkspaceRouteView({ path }: WorkspaceRouteViewProps) {
  switch (path) {
    case "/api":
      return <Suspense fallback={<div className="route-loading">正在加载接口…</div>}><ApiCapturePage /></Suspense>;
    case "/database":
      return <Suspense fallback={<div className="route-loading">正在加载数据库…</div>}><DatabasePage /></Suspense>;
    case "/ai/chat":
      return (
        <Suspense fallback={<div className="route-loading">正在加载 AI 对话…</div>}>
          <AiChatPage />
        </Suspense>
      );
    case "/ai/knowledge":
      return (
        <Suspense fallback={<div className="route-loading">正在加载知识库…</div>}>
          <KnowledgeLibraryPage />
        </Suspense>
      );
    case "/ai/prompt":
      return (
        <Suspense fallback={<div className="route-loading">正在加载提示词…</div>}>
          <PromptLibraryPage />
        </Suspense>
      );
    case "/terminal/local":
      return (
        <Suspense fallback={<div className="route-loading">正在加载终端资产…</div>}>
          <LocalTerminalPage />
        </Suspense>
      );
    case "/files/explorer":
      return (
        <Suspense fallback={<div className="route-loading">正在加载文件管理…</div>}>
          <FileManagerPage />
        </Suspense>
      );
    case "/files/drafts":
      return (
        <Suspense fallback={<div className="route-loading">正在加载云文档…</div>}>
          <QuickDraftPage />
        </Suspense>
      );
    case "/system/ports":
      return (
        <Suspense fallback={<div className="route-loading">正在加载端口与进程…</div>}>
          <PortProcessesPage />
        </Suspense>
      );
    case "/system/network":
      return (
        <Suspense fallback={<div className="route-loading">正在加载网络工具…</div>}>
          <NetworkPage />
        </Suspense>
      );
    case "/system/environment":
      return (
        <Suspense fallback={<div className="route-loading">正在加载环境变量…</div>}>
          <EnvironmentVariablesPage />
        </Suspense>
      );
    case workspaceEmptyPath:
      return <WorkspaceEmptyPage />;
    default:
      return null;
  }
});
