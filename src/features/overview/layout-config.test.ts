import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DEFAULT_OVERVIEW_LAYOUT,
  OVERVIEW_WIDGET_CATALOG,
  loadOverviewLayout,
  saveOverviewLayout,
  spanLabel,
  widgetMetaMap,
} from "./layout-config";

afterEach(() => vi.unstubAllGlobals());

describe("overview layout config", () => {
  it("round-trips a reordered layout and an intentionally empty board", () => {
    const saved = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => saved.get(key) ?? null,
      setItem: (key: string, value: string) => saved.set(key, value),
    });
    const reordered = [...DEFAULT_OVERVIEW_LAYOUT].reverse();
    expect(saveOverviewLayout(reordered)).toBe(true);
    expect(loadOverviewLayout()).toEqual(reordered);
    expect(saveOverviewLayout([])).toBe(true);
    expect(loadOverviewLayout()).toEqual([]);
  });

  it("keeps the first position and width of a repeated widget across loading and saving", () => {
    const first = { id: "first", type: "chart-model-share", span: 6 } as const;
    const other = { id: "second", type: "chart-skill-ranking", span: 4 } as const;
    const items = [first, other, { ...first, id: "duplicate", span: 8 as const }];
    let saved = JSON.stringify({ version: 1, items });
    vi.stubGlobal("localStorage", {
      getItem: () => saved,
      setItem: (_key: string, value: string) => { saved = value; },
    });
    expect(loadOverviewLayout()).toEqual([first, other]);
    expect(saveOverviewLayout(items)).toBe(true);
    expect(JSON.parse(saved).items).toEqual([first, other]);
  });

  it("reports failed writes and recovers unreadable layouts", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => "{",
      setItem: () => { throw new Error("quota"); },
    });
    expect(loadOverviewLayout()).toEqual(DEFAULT_OVERVIEW_LAYOUT);
    expect(saveOverviewLayout([])).toBe(false);
  });

  it("default layout widgets all exist in catalog with allowed spans", () => {
    for (const item of DEFAULT_OVERVIEW_LAYOUT) {
      const meta = widgetMetaMap.get(item.type);
      expect(meta, item.type).toBeDefined();
      expect(meta!.allowedSpans).toContain(item.span);
    }
  });

  it("catalog has unique types and valid span labels", () => {
    const types = new Set(OVERVIEW_WIDGET_CATALOG.map((item) => item.type));
    expect(types.size).toBe(OVERVIEW_WIDGET_CATALOG.length);
    expect(spanLabel(3)).toBe("1/4");
    expect(spanLabel(4)).toBe("1/3");
    expect(spanLabel(6)).toBe("1/2");
    expect(spanLabel(8)).toBe("2/3");
    expect(spanLabel(12)).toBe("整行");
  });
});
