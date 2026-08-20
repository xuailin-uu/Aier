import { lazy, Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";

import { AppShell } from "../components/shell";
import {
  AppearanceSettingsPage,
  PlaceholderPage,
  SettingsPage,
  WorkbenchPage,
} from "../routes";

const LocalTerminalPage = lazy(() =>
  import("../features/local-terminal").then((module) => ({
    default: module.LocalTerminalPage,
  })),
);

const AiProvidersPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.AiProvidersPage,
  })),
);

const AiModelsPage = lazy(() =>
  import("../features/ai-settings").then((module) => ({
    default: module.AiModelsPage,
  })),
);

function SettingsRouteFallback() {
  return <div className="route-loading">正在加载设置…</div>;
}

export function App() {
  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route path="/workbench" element={<WorkbenchPage />} />
        <Route path="/ai/chat" element={<PlaceholderPage routeKey="ai-chat" />} />
        <Route path="/ai/image" element={<PlaceholderPage routeKey="ai-image" />} />
        <Route path="/ai/prompt" element={<PlaceholderPage routeKey="prompt" />} />
        <Route
          path="/terminal/local"
          element={
            <Suspense fallback={<div className="route-loading">正在加载本地终端…</div>}>
              <LocalTerminalPage />
            </Suspense>
          }
        />
        <Route path="/terminal/ssh" element={<PlaceholderPage routeKey="ssh" />} />
        <Route path="/system/ports" element={<PlaceholderPage routeKey="ports" />} />
        <Route path="/system/processes" element={<PlaceholderPage routeKey="processes" />} />
        <Route path="/settings" element={<SettingsPage />}>
          <Route index element={<Navigate to="appearance" replace />} />
          <Route path="appearance" element={<AppearanceSettingsPage />} />
          <Route
            path="ai/providers"
            element={
              <Suspense fallback={<SettingsRouteFallback />}>
                <AiProvidersPage />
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
        </Route>
      </Route>
      <Route path="*" element={<Navigate to="/workbench" replace />} />
    </Routes>
  );
}
