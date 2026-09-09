import type { LucideIcon } from "lucide-react";
import {
  Briefcase,
  CloudSun,
  Code2,
  Coffee,
  DollarSign,
  Gamepad2,
  GraduationCap,
  Grid3X3,
  HeartPulse,
  Image as ImageIcon,
  ListChecks,
  Map as MapIcon,
  Newspaper,
  Search,
  Shapes,
  Users,
  Wrench,
} from "lucide-react";

import type { McpMarketSort } from "../../lib/ipc/bindings";

export const marketCategories = [
  { id: "all", label: "全部", icon: Grid3X3 },
  { id: "developer", label: "开发者技能", icon: Code2 },
  { id: "productivity", label: "效率技能", icon: ListChecks },
  { id: "utility", label: "实用技能", icon: Wrench },
  { id: "information-search", label: "信息检索", icon: Search },
  { id: "media-generation", label: "媒体生成", icon: ImageIcon },
  { id: "business", label: "商业服务", icon: Briefcase },
  { id: "science-education", label: "科学教育", icon: GraduationCap },
  { id: "stocks-finance", label: "股票金融", icon: DollarSign },
  { id: "news", label: "新闻资讯", icon: Newspaper },
  { id: "social-media", label: "社交媒体", icon: Users },
  { id: "games-entertainment", label: "游戏娱乐", icon: Gamepad2 },
  { id: "lifestyle", label: "生活方式", icon: Coffee },
  { id: "health-wellness", label: "健康养生", icon: HeartPulse },
  { id: "travel-transport", label: "旅行交通", icon: MapIcon },
  { id: "weather", label: "气象天气", icon: CloudSun },
  { id: "other", label: "其他", icon: Shapes },
] as const satisfies ReadonlyArray<{
  id: string;
  label: string;
  icon: LucideIcon;
}>;

export type MarketCategoryId = (typeof marketCategories)[number]["id"];
export type MarketCategoryCounts = Record<MarketCategoryId, number>;

export const marketSortOptions = [
  { value: "installCount", label: "安装数推荐" },
  { value: "isValidated", label: "已验证服务器" },
  { value: "stars", label: "GitHub 星标" },
  { value: "updatedAt", label: "最近更新" },
] as const satisfies ReadonlyArray<{ value: McpMarketSort; label: string }>;

export const defaultMarketSort: McpMarketSort = "installCount";

export const marketSortOrder = "desc" as const;

export const marketServiceTypes = [
  { value: "all", label: "全部类型" },
  { value: "local", label: "本地" },
  { value: "remote", label: "云端" },
  { value: "hybrid", label: "混合" },
] as const;

export type MarketServiceType = (typeof marketServiceTypes)[number]["value"];

const aliases: Record<Exclude<MarketCategoryId, "all" | "other">, readonly string[]> = {
  developer: [
    "cloud",
    "data-analytics",
    "database",
    "databases",
    "developer",
    "developer-tools",
    "development",
    "devops",
    "hardware",
    "mysql",
    "networking",
    "postgresql",
    "programming",
    "robotics",
    "security",
    "security-api",
    "security-interceptor",
    "security-operations",
    "security-scanner",
    "security-testing",
    "security-tools",
  ],
  productivity: ["communication", "efficiency", "productivity", "workflow"],
  utility: ["accessibility", "government", "legal", "services", "tools", "utility"],
  "information-search": ["information-retrieval", "jobs-search", "research", "search", "web-search"],
  "media-generation": ["media", "media-generate", "media-generation"],
  business: ["business", "commerce", "crm", "ecommerce", "marketing", "sales"],
  "science-education": [
    "education",
    "education-science",
    "education-science-education",
    "science",
    "science-education",
    "security-education",
  ],
  "stocks-finance": [
    "finance",
    "finance-copilot",
    "finance-stocks",
    "finance-stocks-finance",
    "shopping-finance",
    "sports-finance",
    "stocks",
    "stocks-finance",
    "trading",
  ],
  news: ["news", "rss"],
  "social-media": ["community", "social", "social-media"],
  "games-entertainment": [
    "entertainment",
    "entertainment-gaming",
    "gaming",
    "gaming-entertainment",
    "shopping-entertainment",
    "sports-entertainment",
  ],
  lifestyle: [
    "home-assistant",
    "home-automation",
    "lifestyle",
    "shopping",
    "shopping-assistant",
    "shopping-cart",
  ],
  "health-wellness": [
    "fitness",
    "health",
    "health-wellness",
    "healthcare",
    "medical",
    "security-wellness",
    "sports",
    "sports-data",
    "wellness",
  ],
  "travel-transport": [
    "location",
    "maps",
    "navigation",
    "shopping-transport",
    "transport",
    "travel",
    "travel-transport",
  ],
  weather: ["climate", "weather"],
};

const aliasToCategory = new Map<string, MarketCategoryId>(
  Object.entries(aliases).flatMap(([id, values]) =>
    values.map((value) => [value, id as MarketCategoryId] as const),
  ),
);

function normalizeRawCategory(value: string): string {
  return value
    .trim()
    .toLocaleLowerCase("en-US")
    .replace(/&/g, " and ")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

export function mapMarketCategory(value: string | null | undefined): MarketCategoryId {
  if (!value) return "other";
  return aliasToCategory.get(normalizeRawCategory(value).replace(/-and-/g, "-")) ?? "other";
}

export function marketCategoryLabel(value: string | null | undefined): string {
  const id = mapMarketCategory(value);
  return marketCategories.find((category) => category.id === id)?.label ?? "其他";
}

export function normalizeMarketServiceType(
  value: string | null | undefined,
): Exclude<MarketServiceType, "all"> | null {
  return value === "local" || value === "remote" || value === "hybrid" ? value : null;
}

export function marketServiceTypeLabel(value: string | null | undefined): string | null {
  const normalized = normalizeMarketServiceType(value);
  return normalized === "local" ? "本地" : normalized === "remote" ? "云端" : normalized === "hybrid" ? "混合" : null;
}

export function emptyMarketCategoryCounts(): MarketCategoryCounts {
  return Object.fromEntries(marketCategories.map(({ id }) => [id, 0])) as MarketCategoryCounts;
}

export function aggregateMarketCategoryCounts(
  source: ReadonlyArray<{ category: string; count: number }>,
  totalCount: number,
): MarketCategoryCounts {
  const counts = emptyMarketCategoryCounts();
  let categorizedCount = 0;
  for (const entry of source) {
    if (!Number.isSafeInteger(entry.count) || entry.count < 0) continue;
    counts[mapMarketCategory(entry.category)] += entry.count;
    categorizedCount += entry.count;
  }
  counts.other += Math.max(0, totalCount - categorizedCount);
  counts.all = totalCount;
  return counts;
}

const marketDate = new Intl.DateTimeFormat("zh-CN", {
  year: "numeric",
  month: "short",
  day: "2-digit",
});

const marketReleaseDate = new Intl.DateTimeFormat("zh-CN", {
  year: "numeric",
  month: "long",
  day: "numeric",
});

const marketReleaseWeekday = new Intl.DateTimeFormat("zh-CN", {
  weekday: "long",
});

export function formatMarketCount(value: number | null | undefined): string | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) return null;
  return value > 1000 ? `${(value / 1000).toFixed(1)}k` : String(value);
}

export function formatMarketDate(value: string | null | undefined): string | null {
  if (!value) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : marketDate.format(date);
}

export function formatMarketReleaseDate(value: string | null | undefined): string | null {
  if (!value) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? null
    : `${marketReleaseDate.format(date)} ${marketReleaseWeekday.format(date)}`;
}

export function safeMarketUrl(value: string | null | undefined): string | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}
