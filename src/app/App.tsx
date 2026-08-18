import { Navigate, Route, Routes } from "react-router-dom";

import { AppShell } from "../components/shell";
import { PlaceholderPage, SettingsPage, WorkbenchPage } from "../routes";

export function App() {
  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route path="/workbench" element={<WorkbenchPage />} />
        <Route path="/ai/chat" element={<PlaceholderPage routeKey="ai-chat" />} />
        <Route path="/ai/image" element={<PlaceholderPage routeKey="ai-image" />} />
        <Route path="/ai/prompt" element={<PlaceholderPage routeKey="prompt" />} />
        <Route path="/terminal/local" element={<PlaceholderPage routeKey="local-terminal" />} />
        <Route path="/terminal/ssh" element={<PlaceholderPage routeKey="ssh" />} />
        <Route path="/system/ports" element={<PlaceholderPage routeKey="ports" />} />
        <Route path="/system/processes" element={<PlaceholderPage routeKey="processes" />} />
        <Route path="/settings" element={<SettingsPage />} />
      </Route>
      <Route path="*" element={<Navigate to="/workbench" replace />} />
    </Routes>
  );
}
