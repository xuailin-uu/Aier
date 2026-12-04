import { describe, expect, it } from "vitest";

import type { ExtraBodyParameter } from "../../lib/ipc/bindings";
import {
  activeExtraBodyControls,
  buildExtraBodySelections,
  effectiveExtraBodySelectedItemIds,
  extraBodyControlSummary,
} from "./extra-body-controls";

const parameters: ExtraBodyParameter[] = [{
  key: "tools",
  description: "工具",
  value: {
    valueType: "array",
    arrayItemType: "object",
    arraySelectionMode: "multiple",
    arrayControlId: "tools-control",
    arrayItems: [
      {
        valueType: "object",
        itemId: "web",
        itemLabel: "联网搜索",
        itemDescription: "访问公开网页",
        itemDefaultSelected: true,
        objectItems: [{
          key: "domains",
          value: {
            valueType: "array",
            itemDescription: "网站范围",
            arrayItemType: "string",
            arraySelectionMode: "single",
            arrayControlId: "domains-control",
            arrayItems: [
              { valueType: "string", stringValue: "all", itemId: "all", itemLabel: "全部网站", itemDescription: "全部网站", itemDefaultSelected: true },
              { valueType: "string", stringValue: "docs", itemId: "docs", itemLabel: "文档站", itemDescription: "文档站" },
            ],
          },
        }],
      },
      {
        valueType: "object",
        itemId: "code",
        itemLabel: "代码执行",
        itemDescription: "运行代码",
        objectItems: [],
      },
    ],
  },
}];

describe("聊天 extra_body 动态控件", () => {
  it("只递归展示当前选中分支中的嵌套数组", () => {
    expect(activeExtraBodyControls(parameters, {}).map(({ controlId, label }) => ({ controlId, label }))).toEqual([
      { controlId: "tools-control", label: "工具" },
      { controlId: "domains-control", label: "网站范围" },
    ]);
    expect(activeExtraBodyControls(parameters, { "tools-control": ["code"] }).map((control) => control.controlId)).toEqual([
      "tools-control",
    ]);
  });

  it("缺少描述时用参数名、Object 键和实际选项值区分控件", () => {
    const source = structuredClone(parameters[0]!);
    source.description = "";
    const [first, second] = source.value.arrayItems!;
    delete first!.itemDescription;
    delete second!.itemDescription;
    delete second!.itemLabel;
    const nested = first!.objectItems![0]!.value;
    delete nested.itemDescription;
    for (const item of nested.arrayItems!) {
      delete item.itemDescription;
      delete item.itemLabel;
    }
    const controls = activeExtraBodyControls([source], {});
    expect(controls.map((control) => control.label)).toEqual(["tools", "domains"]);
    expect(controls.map((control) => control.options.map((option) => option.label))).toEqual([
      ["联网搜索", "元素 2"], ["all", "docs"],
    ]);
  });

  it("使用默认值生成发送快照并过滤过期选项", () => {
    const controls = activeExtraBodyControls(parameters, {});
    expect(buildExtraBodySelections(controls, {})).toEqual([
      { controlId: "tools-control", selectedItemIds: ["web"] },
      { controlId: "domains-control", selectedItemIds: ["all"] },
    ]);
    expect(effectiveExtraBodySelectedItemIds(controls[0]!, ["missing", "code", "code"])).toEqual(["code"]);
    expect(controls[0]?.options.map((option) => option.label)).toEqual(["访问公开网页", "运行代码"]);
    expect(extraBodyControlSummary(controls[0]!, ["web", "code"])).toBe("访问公开网页、运行代码");
  });
});
