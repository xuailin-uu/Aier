import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import {
  AI_SETTINGS_PAGE_SIZE,
  pageItems,
} from "./ai-settings-pagination";

const paginationSource = readFileSync(
  new URL("./AiSettingsPagination.tsx", import.meta.url),
  "utf8",
);

describe("AI 设置分页", () => {
  const items = Array.from({ length: 21 }, (_, index) => index + 1);

  it("固定每页十条并截取对应页", () => {
    expect(AI_SETTINGS_PAGE_SIZE).toBe(10);
    expect(pageItems(items, 1).items).toEqual(items.slice(0, 10));
    expect(pageItems(items, 2).items).toEqual(items.slice(10, 20));
    expect(pageItems(items, 3).items).toEqual([21]);
  });

  it("将越界页码收敛到有效范围", () => {
    expect(pageItems(items, 99)).toMatchObject({ currentPage: 3, pageCount: 3 });
    expect(pageItems(items, 0)).toMatchObject({ currentPage: 1, pageCount: 3 });
    expect(pageItems([], 2)).toEqual({ currentPage: 1, pageCount: 1, items: [] });
  });

  it("使用 Element Pagination 且不启用页容量选择器", () => {
    expect(paginationSource).toContain("<ElementPagination");
    expect(paginationSource).toContain('layout="prev, pager, next, total"');
    expect(paginationSource).not.toContain("showSizeChanger");
    expect(paginationSource).not.toContain('from "antd"');
  });
});
