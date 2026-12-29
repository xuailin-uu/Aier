import { expect, it } from "vitest";
import { partitionTabs } from "./TabOverflow";

const tabs = Array.from({ length: 16 }, (_, index) => String(index));
const layout = (available: number) => partitionTabs(tabs, "15", id => id,
  { available, minimum: 112, more: 28, gap: 4 });

it("不按数量折叠动态标签，恰好放下和扩宽时全部展示", () => {
  const width = 16 * 112 + 15 * 4;
  expect(layout(width)).toEqual({ visible: tabs, hidden: [] });
  expect(layout(width - 0.25).hidden).toEqual(["14"]);
  expect(layout(width + 1)).toEqual({ visible: tabs, hidden: [] });
});

it("仅在溢出时为更多菜单预留空间，并始终保留当前标签", () => {
  expect(layout(0).visible).toEqual(["15"]);
  const width = 10 * 112 + 10 * 4 + 28;
  const { visible, hidden } = layout(width);
  expect(visible).toEqual([...tabs.slice(0, 9), "15"]);
  expect(hidden).toEqual(tabs.slice(9, 15));
  expect(layout(width - 0.25).visible).toHaveLength(9);
  expect(partitionTabs([], null, String, { available: 0, minimum: 0, more: 0, gap: 0 })).toEqual({ visible: [], hidden: [] });
});
