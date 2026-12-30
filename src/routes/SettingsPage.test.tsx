import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import { WorkspaceProtectionProvider } from "../components/shell/WorkspaceProtection";
import { SettingsPage } from "./SettingsPage";

afterEach(() => vi.unstubAllGlobals());

function settings(path: string, marker: string | null) {
  vi.stubGlobal("localStorage", { getItem: (key: string) =>
    key === "developer-toolbox.developer-entry.v1" ? marker : null });
  return renderToStaticMarkup(
    <MemoryRouter initialEntries={[path]}>
      <WorkspaceProtectionProvider>
        <Routes>
          <Route path="/settings" element={<SettingsPage />}>
            <Route path="about" element={<div>软件更新</div>} />
            <Route path="developer" element={<div>记录运行日志</div>} />
          </Route>
        </Routes>
      </WorkspaceProtectionProvider>
    </MemoryRouter>,
  );
}

it("未解锁时隐藏开发者入口并拦截直接访问及旧路由恢复", () => {
  const about = settings("/settings/about", null);
  expect(about).toContain("软件更新");
  expect(about).not.toContain("开发者模式");
  expect(settings("/settings/developer", null)).not.toContain("记录运行日志");
  expect(settings("/settings/DEVELOPER/", "invalid")).not.toContain("记录运行日志");
});

it("重建设置页后沿用已解锁入口", () => {
  const page = settings("/settings/developer", "unlocked");
  expect(page).toContain("开发者模式");
  expect(page).toContain("记录运行日志");
});
