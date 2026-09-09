import { describe, expect, it } from "vitest";

import {
  aggregateMarketCategoryCounts,
  formatMarketCount,
  formatMarketReleaseDate,
  mapMarketCategory,
  marketCategories,
  marketServiceTypeLabel,
  marketSortOptions,
} from "./mcp-market-config";

describe("MCP market configuration", () => {
  it.each([
    [0, "0"], [999, "999"], [1000, "1000"], [1001, "1.0k"],
    [1500, "1.5k"], [2000, "2.0k"], [3854, "3.9k"], [10000, "10.0k"],
    [1000000, "1000.0k"],
  ])("formats count %s as %s", (value, expected) => {
    expect(formatMarketCount(value)).toBe(expected);
  });
  it.each([null, undefined, -1, NaN, Infinity])("omits invalid count %s", (value) => {
    expect(formatMarketCount(value)).toBeNull();
  });

  it("formats version release dates with the local weekday", () => {
    const localNoon = new Date(2026, 4, 24, 12).toISOString();
    expect(formatMarketReleaseDate(localNoon)).toContain("2026");
    expect(formatMarketReleaseDate(localNoon)).toContain("5月24日");
    expect(formatMarketReleaseDate(localNoon)).toContain("星期日");
    expect(formatMarketReleaseDate("invalid")).toBeNull();
  });

  it("labels install-count sorting without implying recommendation", () => {
    expect(marketSortOptions[0]).toEqual({ value: "installCount", label: "安装数" });
  });

  it("keeps the image categories fixed, with all and fallback entries", () => {
    expect(marketCategories.map(({ label }) => label)).toEqual([
      "全部",
      "开发者技能",
      "效率技能",
      "实用技能",
      "信息检索",
      "媒体生成",
      "商业服务",
      "科学教育",
      "股票金融",
      "新闻资讯",
      "社交媒体",
      "游戏娱乐",
      "生活方式",
      "健康养生",
      "旅行交通",
      "气象天气",
      "其他",
    ]);
  });

  it("maps database examples into the forced developer category", () => {
    expect(mapMarketCategory("Database")).toBe("developer");
    expect(mapMarketCategory("MySQL")).toBe("developer");
    expect(mapMarketCategory("PostgreSQL")).toBe("developer");
    expect(mapMarketCategory("Health & Wellness")).toBe("health-wellness");
    expect(mapMarketCategory("new-unmapped-category")).toBe("other");
  });

  it("aggregates raw counts and assigns uncategorized services to other", () => {
    const counts = aggregateMarketCategoryCounts(
      [
        { category: "developer", count: 20 },
        { category: "Database", count: 3 },
        { category: "weather", count: 5 },
        { category: "unexpected", count: 2 },
      ],
      35,
    );
    expect(counts.all).toBe(35);
    expect(counts.developer).toBe(23);
    expect(counts.weather).toBe(5);
    expect(counts.other).toBe(7);
  });

  it("only labels reliable service type values", () => {
    expect(marketServiceTypeLabel("local")).toBe("本地");
    expect(marketServiceTypeLabel("remote")).toBe("云端");
    expect(marketServiceTypeLabel("hybrid")).toBe("混合");
    expect(marketServiceTypeLabel("stdio")).toBeNull();
  });
});
