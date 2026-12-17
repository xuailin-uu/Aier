import { describe, expect, it } from "vitest";
import { reconcilePanes } from "./EditorPanes";

describe("多标签编辑器拆分", () => {
  const pair = { direction: "horizontal" as const, first: "a", second: "b", focused: "a" };
  it("聚焦另一个已打开的窗格不交换文档位置", () => {
    expect(reconcilePanes(pair, ["a", "b"], "b")).toEqual({ ...pair, focused: "b" });
  });
  it("新标签只替换当前聚焦的窗格", () => {
    expect(reconcilePanes(pair, ["a", "b", "c"], "c")).toEqual({ ...pair, first: "c", focused: "c" });
    expect(reconcilePanes({ ...pair, focused: "b" }, ["a", "b", "c"], "c"))
      .toEqual({ ...pair, second: "c", focused: "c" });
  });
  it("关闭文件后补位，不创建同一文件的第二份可编辑副本", () => {
    expect(reconcilePanes(pair, ["b", "c"], "b")).toEqual({ ...pair, first: "c", focused: "b" });
    expect(reconcilePanes(pair, ["a"], "a")).toEqual({ ...pair, second: "" });
  });
});
