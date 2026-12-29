import type { SettingsPath } from "./workspace-navigation";

export function objectWithOnly(value: unknown, keys: string[]): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) &&
    Object.keys(value).every(field => keys.includes(field));
}

type Rule = (value: unknown) => boolean;
type Rules = Record<string, Rule>;

const bool: Rule = value => typeof value === "boolean";
const oneOf = (...values: string[]): Rule => value => typeof value === "string" && values.includes(value);
const optional = (rule: Rule): Rule => value => value === null || rule(value);
const unique = (rule: Rule): Rule => value =>
  Array.isArray(value) && value.every(rule) && new Set(value).size === value.length;
const natural = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const positive = (value: unknown): value is number => natural(value) && value > 0;
const hostPage = (value: unknown): value is number => positive(value) && value <= 0xffff_ffff;
const scrollTop: Rule = value => typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= Number.MAX_SAFE_INTEGER;
export const workspaceUuid = (value: unknown): value is string =>
  typeof value === "string" && /^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(value);
const object = (rules: Rules): Rule => value =>
  objectWithOnly(value, Object.keys(rules)) &&
    Object.entries(rules).every(([field, check]) => Object.hasOwn(value, field) && check(value[field]));

const isoDate = (value: unknown): value is string =>
  typeof value === "string" && /^\d{4}-\d\d-\d\d$/.test(value) &&
  Number.isFinite(Date.parse(value)) && new Date(value).toISOString().startsWith(value);
const range: Rule = value => {
  if (typeof value === "string") return oneOf("today", "days7", "days30", "all")(value);
  if (!objectWithOnly(value, ["custom"]) || !objectWithOnly(value.custom, ["start", "end"])) return false;
  const { start, end } = value.custom;
  return isoDate(start) && isoDate(end) && start <= end;
};
const apiFormats = ["chatCompletions", "responses", "anthropicMessages", "gemini"];
const common: Rules = { scrollTop, navCategory: oneOf("全部", "通用", "AI", "知识库") };

// The shell must not import lazy settings modules to build a resume record.
// Only stable IDs and constrained view metadata cross a WebView lifetime.
const pages: Record<SettingsPath, Rules> = {
  "/settings/appearance": {},
  "/settings/sync": {},
  "/settings/notifications": {},
  "/settings/about": {},
  "/settings/developer": {
    before: optional(hostPage),
    // RETAINED_EVENTS in developer_diagnostics.rs bounds the event ring.
    expandedIds: value => Array.isArray(value) && value.length <= 2_048 && unique(hostPage)(value),
  },
  "/settings/ai/general": {
    memoryScope: oneOf("all", "global", "project"),
    memoryExpanded: bool,
    // listAiMemories receives the zero-based row offset as a u32.
    memoryPage: value => natural(value) && value * 10 <= 0xffff_ffff,
  },
  "/settings/ai/agent": {},
  "/settings/ai/providers": {
    apiFormat: oneOf("all", ...apiFormats), auth: oneOf("all", "apiKey", "oauth"), page: positive,
  },
  "/settings/ai/models": {
    page: positive, providers: unique(workspaceUuid), excluded: unique(workspaceUuid), unavailableOnly: bool,
    filters: object({
      categories: unique(oneOf("text", "multimodal", "image", "embedding", "reranker")),
      formats: unique(oneOf(...apiFormats)),
      capabilities: unique(oneOf("supportsVision", "supportsStructuredOutput", "supportsFunctionCalling")),
      includeUnset: bool,
      range: value => Array.isArray(value) && value.length === 2 && natural(value[0]) && natural(value[1]) && value[0] <= value[1],
    }),
  },
  "/settings/ai/plugins": {
    detail: optional(workspaceUuid), editorTab: oneOf("overview", "capabilities", "versions", "configuration"),
    group: optional(workspaceUuid), skills: bool, skillsPage: positive, page: hostPage,
    filter: oneOf("all", "enabled", "disabled", "failed", "local", "remote"),
  },
  "/settings/ai/mcp-market": {
    fromSkills: bool, marketScrollTop: scrollTop, page: hostPage, paused: bool,
    // Domain and query limits in mcp_market/domain.rs, including MAX_PAGE_SIZE.
    pageSize: value => hostPage(value) && value <= 40,
    identifier: optional(value => typeof value === "string" && value.length <= 256 &&
      /^[@\w][@\w./-]*$/.test(value) && !value.includes("..")),
    category: oneOf("all", "developer", "productivity", "utility", "information-search", "media-generation",
      "business", "science-education", "stocks-finance", "news", "social-media", "games-entertainment",
      "lifestyle", "health-wellness", "travel-transport", "weather", "other"),
    serviceType: oneOf("all", "local", "remote", "hybrid"),
    sort: oneOf("installCount", "isValidated", "stars", "updatedAt"),
  },
  "/settings/ai/usage": {
    selection: optional(object({ id: workspaceUuid, isLegacy: bool })),
    modelKey: optional(value => typeof value === "string" && /^[a-f\d]{64}$/.test(value)),
    metric: oneOf("tokens", "calls"),
    logQuery: object({
      range, model: value => value === null, search: value => value === null,
      projectGroupId: optional(value => value === "__ungrouped__" || workspaceUuid(value)),
      outcome: optional(oneOf("completed", "failed", "cancelled")),
      statusClass: optional(oneOf("200", "429", "2xx", "4xx", "5xx", "unknown")),
      page: hostPage, pageSize: value => value === 20,
      sortBy: oneOf("createdAt", "modelName", "totalTokens", "totalDurationMs"), sortDir: oneOf("asc", "desc"),
    }),
  },
  "/settings/ai/web-search": {},
  "/settings/ai/translation": {},
  "/settings/ai/vector-databases": {},
  "/settings/ai/parser-engines": {},
};

export function settingsPositionRules(path: SettingsPath): Rules {
  return { ...common, ...pages[path] };
}
