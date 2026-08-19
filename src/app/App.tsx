import { lazy, Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";

import { AppShell } from "../components/shell";
import { PlaceholderPage, SettingsPage, WorkbenchPage } from "../routes";

const LocalTerminalPage = lazy(() =>
  import("../features/local-terminal").then((module) => ({
    default: module.LocalTerminalPage,
  })),
);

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
        <Route path="/settings" element={<SettingsPage />} />
      </Route>
      <Route path="*" element={<Navigate to="/workbench" replace />} />
    </Routes>
  );
}
