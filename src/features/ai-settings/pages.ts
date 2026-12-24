import { lazy } from "react";

// Public route entry: importing one setting must not evaluate every settings page.
export const AiProvidersPage = lazy(() => import("./AiProvidersPage").then(module => ({ default: module.AiProvidersPage })));
export const AiAgentSettingsPage = lazy(() => import("./AiAgentSettingsPage").then(module => ({ default: module.AiAgentSettingsPage })));
export const AiUsageAnalyticsPage = lazy(() => import("../ai-usage").then(module => ({ default: module.AiUsageAnalyticsPage })));
export const AiGeneralSettingsPage = lazy(() => import("./AiGeneralSettingsPage").then(module => ({ default: module.AiGeneralSettingsPage })));
export const McpMarketPage = lazy(() => import("./McpMarketPage").then(module => ({ default: module.McpMarketPage })));
export const McpPluginsPage = lazy(() => import("./McpPluginsPage").then(module => ({ default: module.McpPluginsPage })));
export const AiModelsPage = lazy(() => import("./AiModelsPage").then(module => ({ default: module.AiModelsPage })));
export const WebSearchSettingsPage = lazy(() => import("./WebSearchSettingsPage").then(module => ({ default: module.WebSearchSettingsPage })));
export const TranslationSettingsPage = lazy(() => import("./TranslationSettingsPage").then(module => ({ default: module.TranslationSettingsPage })));
export const VectorDatabaseSettingsPage = lazy(() => import("./VectorDatabaseSettingsPage").then(module => ({ default: module.VectorDatabaseSettingsPage })));
export const ParserEngineSettingsPage = lazy(() => import("./ParserEngineSettingsPage").then(module => ({ default: module.ParserEngineSettingsPage })));
