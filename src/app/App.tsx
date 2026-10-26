import { lazy, Suspense, useEffect } from "react";
import { Navigate, Route, Routes } from "react-router-dom";

import { AppShell } from "../components/shell";
import { Toaster } from "../components/ui";
import {
  workspaceEmptyPath,
  workspaceNavigationItems,
} from "../lib/workspace-navigation";
import {
  AppearanceSettingsPage,
  SettingsPage,
} from "../routes";
import { WorkspaceRouteView } from "./WorkspaceRouteView";

const CloudSyncSettingsPage = lazy(() => import("../features/cloud-documents").then(module => ({ default: module.CloudSyncSettingsPage })));

const AiProvidersPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.AiProvidersPage,
  })),
);

const AiGeneralSettingsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.AiGeneralSettingsPage,
  })),
);

const McpMarketPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.McpMarketPage,
  })),
);

const McpPluginsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.McpPluginsPage,
  })),
);

const AiModelsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.AiModelsPage,
  })),
);

const WebSearchSettingsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.WebSearchSettingsPage,
  })),
);

const TranslationSettingsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.TranslationSettingsPage,
  })),
);

const VectorDatabaseSettingsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.VectorDatabaseSettingsPage,
  })),
);

const ParserEngineSettingsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.ParserEngineSettingsPage,
  })),
);

function SettingsRouteFallback() {
  return <div className="route-loading">正在加载设置…</div>;
}

function renderWorkspaceRoute(path: string) {
  return <WorkspaceRouteView path={path} />;
}

export function App() {
  useEffect(() => {
    const preventWebContextMenu = (event: MouseEvent) => {
      event.preventDefault();
    };

    // 应用内 Radix 菜单先在 React 根节点处理右键事件，document 再兜底屏蔽原生网页菜单。
    document.addEventListener("contextmenu", preventWebContextMenu);
    return () => {
      document.removeEventListener("contextmenu", preventWebContextMenu);
    };
  }, []);

  return (
    <>
      <Routes>
        <Route element={<AppShell renderWorkspaceRoute={renderWorkspaceRoute} />}>
          {workspaceNavigationItems.map((item) => (
            <Route
              path={item.path}
              element={<WorkspaceRouteView path={item.path} />}
              key={item.path}
            />
          ))}
          <Route
            path={workspaceEmptyPath}
            element={<WorkspaceRouteView path={workspaceEmptyPath} />}
          />
          <Route path="/system/processes" element={<Navigate to="/system/ports" replace />} />
          <Route path="/terminal/ssh" element={<Navigate to="/terminal/local" replace />} />
          <Route path="/terminal" element={<Navigate to="/terminal/local" replace />} />
          <Route path="/settings" element={<SettingsPage />}>
            <Route index element={<Navigate to="appearance" replace />} />
            <Route path="appearance" element={<AppearanceSettingsPage />} />
            <Route path="sync" element={<Suspense fallback={<SettingsRouteFallback />}><CloudSyncSettingsPage /></Suspense>} />
            <Route
              path="ai/general"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <AiGeneralSettingsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/providers"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <AiProvidersPage />
                </Suspense>
              }
            />
            <Route
              path="ai/mcp-market"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <McpMarketPage />
                </Suspense>
              }
            />
            <Route
              path="ai/plugins"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <McpPluginsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/models"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <AiModelsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/web-search"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <WebSearchSettingsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/translation"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <TranslationSettingsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/vector-databases"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <VectorDatabaseSettingsPage />
                </Suspense>
              }
            />
            <Route
              path="ai/parser-engines"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <ParserEngineSettingsPage />
                </Suspense>
              }
            />
          </Route>
        </Route>
        <Route path="*" element={<Navigate to={workspaceEmptyPath} replace />} />
      </Routes>
      <Toaster />
    </>
  );
}
