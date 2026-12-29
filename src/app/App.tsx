import { lazy, Suspense, useEffect } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { AppShell } from "../components/shell";
import { Toaster } from "../components/ui/Sonner";
import {
  defaultHomePath,
  systemSections,
  workspaceEmptyPath,
  workspaceNavigationItems,
} from "../lib/workspace-navigation";
import {
  AiProvidersPage, AiGeneralSettingsPage, AiAgentSettingsPage, AiUsageAnalyticsPage, McpMarketPage, McpPluginsPage,
  AiModelsPage, WebSearchSettingsPage, TranslationSettingsPage,
  VectorDatabaseSettingsPage, ParserEngineSettingsPage,
} from "../features/ai-settings/pages";
import { lazyThemedFeature } from "../components/shell/lazy-themed-feature";
import { RoutePerformance } from "../components/shell/RoutePerformance";
import { WorkspaceRouteView } from "./WorkspaceRouteView";
import { traceModuleLoad } from "../lib/ui-performance";

const SettingsPage = lazyThemedFeature(() => import("../routes/SettingsPage"), module => module.SettingsPage);
const AppearanceSettingsPage = lazy(() => import("../routes/SettingsPage").then(module => ({ default: module.AppearanceSettingsPage })));
const NotificationSettingsPage = lazy(() => traceModuleLoad("/settings/notifications", () => import("../routes/NotificationSettingsPage")));
const AboutSettingsPage = lazy(() => traceModuleLoad("/settings/about", () => import("../routes/AboutSettingsPage")));
const DeveloperSettingsPage = lazy(() => traceModuleLoad("/settings/developer", () => import("../routes/DeveloperSettingsPage")));
const CloudSyncSettingsPage = lazy(() => import("../features/cloud-documents/settings").then(module => ({ default: module.CloudSyncSettingsPage })));

function SettingsRouteFallback() {
  return <div className="route-loading loading-state loading-state--fill" role="status">正在加载设置…</div>;
}

function renderWorkspaceRoute(path: string) {
  return <WorkspaceRouteView path={path} />;
}

export function App() {
  const queryClient = useQueryClient();
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listener = listen("prompt-library-imported", () => {
      void import("../features/prompts/prompt-preload").then(({ promptLibraryQueryKey }) => {
        if (!disposed) return queryClient.invalidateQueries({ queryKey: promptLibraryQueryKey });
      }).catch(() => undefined);
    });
    void listener.catch(() => undefined);
    return () => {
      disposed = true;
      void listener.then(unlisten => unlisten()).catch(() => undefined);
    };
  }, [queryClient]);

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
          {systemSections.slice(1).map(({ path }) => (
            <Route key={path} path={path} element={<WorkspaceRouteView path={path} />} />
          ))}
          <Route path="/system/processes" element={<Navigate to="/system/ports" replace />} />
          <Route path="/terminal/ssh" element={<Navigate to="/terminal/local" replace />} />
          <Route path="/terminal" element={<Navigate to="/terminal/local" replace />} />
          <Route path="/settings" element={<Suspense fallback={<SettingsRouteFallback />}><SettingsPage /></Suspense>}>
            <Route index element={<Navigate to="appearance" replace />} />
            <Route path="appearance" element={<RoutePerformance path="/settings/appearance"><AppearanceSettingsPage /></RoutePerformance>} />
            <Route path="sync" element={<Suspense fallback={<SettingsRouteFallback />}><RoutePerformance path="/settings/sync"><CloudSyncSettingsPage /></RoutePerformance></Suspense>} />
            <Route path="notifications" element={<Suspense fallback={<SettingsRouteFallback />}><RoutePerformance path="/settings/notifications"><NotificationSettingsPage /></RoutePerformance></Suspense>} />
            <Route path="about" element={<Suspense fallback={<SettingsRouteFallback />}><RoutePerformance path="/settings/about"><AboutSettingsPage /></RoutePerformance></Suspense>} />
            <Route path="developer" element={<Suspense fallback={<SettingsRouteFallback />}><RoutePerformance path="/settings/developer"><DeveloperSettingsPage /></RoutePerformance></Suspense>} />
            <Route
              path="ai/general"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/general"><AiGeneralSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/agent"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/agent"><AiAgentSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/usage"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/usage"><AiUsageAnalyticsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/providers"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/providers"><AiProvidersPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/mcp-market"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/mcp-market"><McpMarketPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/plugins"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/plugins"><McpPluginsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/models"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/models"><AiModelsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/web-search"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/web-search"><WebSearchSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/translation"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/translation"><TranslationSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/vector-databases"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/vector-databases"><VectorDatabaseSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
            <Route
              path="ai/parser-engines"
              element={
                <Suspense fallback={<SettingsRouteFallback />}>
                  <RoutePerformance path="/settings/ai/parser-engines"><ParserEngineSettingsPage /></RoutePerformance>
                </Suspense>
              }
            />
          </Route>
        </Route>
        <Route path="/" element={<Navigate to={defaultHomePath} replace />} />
        <Route path="*" element={<Navigate to={defaultHomePath} replace />} />
      </Routes>
      <Toaster />
    </>
  );
}
