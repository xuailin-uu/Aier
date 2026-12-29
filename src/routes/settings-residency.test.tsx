import type { ComponentType } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import * as resources from "../lib/workspace-resources";
import { WorkspaceProtectionProvider } from "../components/shell/WorkspaceProtection";
import { AppearanceSettingsPage } from "./SettingsPage";
import NotificationSettingsPage from "./NotificationSettingsPage";
import AboutSettingsPage from "./AboutSettingsPage";
import DeveloperSettingsPage from "./DeveloperSettingsPage";
import { CloudSyncSettingsPage } from "../features/cloud-documents/CloudSyncSettingsPage";
import { AiGeneralSettingsPage } from "../features/ai-settings/AiGeneralSettingsPage";
import { AiAgentSettingsPage } from "../features/ai-settings/AiAgentSettingsPage";
import { AiUsageAnalyticsPage } from "../features/ai-usage/AiUsageAnalyticsPage";
import { AiProvidersPage } from "../features/ai-settings/AiProvidersPage";
import { AiModelsPage } from "../features/ai-settings/AiModelsPage";
import { McpMarketPage } from "../features/ai-settings/McpMarketPage";
import { McpPluginsPage } from "../features/ai-settings/McpPluginsPage";
import { ParserEngineSettingsPage } from "../features/ai-settings/ParserEngineSettingsPage";
import { WebSearchSettingsPage } from "../features/ai-settings/WebSearchSettingsPage";
import { TranslationSettingsPage } from "../features/ai-settings/TranslationSettingsPage";
import { VectorDatabaseSettingsPage } from "../features/ai-settings/VectorDatabaseSettingsPage";

// useScheduleSource has no server snapshot. This is the same isolated source
// used by DeveloperSettingsPage.test.tsx.
vi.mock("../features/schedule", () => ({ useScheduleSource: () => "personal", selectSource: vi.fn() }));

const pages = {
  "/settings/appearance": AppearanceSettingsPage,
  "/settings/sync": CloudSyncSettingsPage,
  "/settings/developer": DeveloperSettingsPage,
  "/settings/notifications": NotificationSettingsPage,
  "/settings/about": AboutSettingsPage,
  "/settings/ai/general": AiGeneralSettingsPage,
  "/settings/ai/agent": AiAgentSettingsPage,
  "/settings/ai/usage": AiUsageAnalyticsPage,
  "/settings/ai/providers": AiProvidersPage,
  "/settings/ai/models": AiModelsPage,
  "/settings/ai/mcp-market": McpMarketPage,
  "/settings/ai/plugins": McpPluginsPage,
  "/settings/ai/parser-engines": ParserEngineSettingsPage,
  "/settings/ai/web-search": WebSearchSettingsPage,
  "/settings/ai/translation": TranslationSettingsPage,
  "/settings/ai/vector-databases": VectorDatabaseSettingsPage,
} satisfies Record<resources.SettingsPath, ComponentType>;

afterEach(() => { vi.restoreAllMocks(); });

it.each(Object.entries(pages))("%s 的实际设置表单在没有操作和草稿时声明可重建", (path, Page) => {
  const register = vi.spyOn(resources, "useSettingsResidency");
  const client = new QueryClient();
  try {
    renderToStaticMarkup(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <WorkspaceProtectionProvider>
            <resources.WorkspacePaneContext.Provider value={{ path, pane: "settings" }}>
              <Page />
            </resources.WorkspacePaneContext.Provider>
          </WorkspaceProtectionProvider>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(register.mock.calls.some(([owner, state, dirty]) => owner === path && state === "clean" && !dirty)).toBe(true);
    expect(register.mock.calls.every(([owner, state]) => owner === path && (!state || state === "clean"))).toBe(true);
  } finally { client.clear(); }
});
