import { lazy, memo, Suspense } from "react";

import { workspaceEmptyPath } from "../lib/workspace-navigation";
import { PlaceholderPage, WorkbenchPage, WorkspaceEmptyPage } from "../routes";

const LocalTerminalPage = lazy(() =>
  import("../features/local-terminal").then((module) => ({
    default: module.LocalTerminalPage,
  })),
);

const AiChatPage = lazy(() =>
  import("../features/ai-chat").then((module) => ({ default: module.AiChatPage })),
);

const PromptLibraryPage = lazy(() =>
  import("../features/prompts").then((module) => ({ default: module.PromptLibraryPage })),
);

type WorkspaceRouteViewProps = {
  path: string;
};

export const WorkspaceRouteView = memo(function WorkspaceRouteView({ path }: WorkspaceRouteViewProps) {
  switch (path) {
    case "/workbench":
      return <WorkbenchPage />;
    case "/ai/chat":
      return (
        <Suspense fallback={<div className="route-loading">正在加载 AI 对话…</div>}>
          <AiChatPage />
        </Suspense>
      );
    case "/ai/image":
      return <PlaceholderPage routeKey="ai-image" />;
    case "/ai/prompt":
      return (
        <Suspense fallback={<div className="route-loading">正在加载提示词…</div>}>
          <PromptLibraryPage />
        </Suspense>
      );
    case "/terminal/local":
      return (
        <Suspense fallback={<div className="route-loading">正在加载本地终端…</div>}>
          <LocalTerminalPage />
        </Suspense>
      );
    case "/terminal/ssh":
      return <PlaceholderPage routeKey="ssh" />;
    case "/system/ports":
      return <PlaceholderPage routeKey="ports" />;
    case "/system/processes":
      return <PlaceholderPage routeKey="processes" />;
    case workspaceEmptyPath:
      return <WorkspaceEmptyPage />;
    default:
      return null;
  }
});
