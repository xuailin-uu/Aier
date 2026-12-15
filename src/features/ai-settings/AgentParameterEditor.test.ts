import { describe, expect, it } from "vitest";
import catalog from "../../../agent-runtime/src/runtime-parameters.json";
import { parameterSummary, parseParameters } from "./AgentParameterEditor";

describe("Agent 运行参数", () => {
  it("只保存改动值，逐项检查默认值和上下界", () => {
    for (const [key, spec] of Object.entries(catalog)) {
      expect(parseParameters({ [key]: String(spec.default) })).toEqual({ values: {}, errors: {} });
      for (const value of [spec.min - 1, spec.max + 1, "", "1.1", "1e1"]) {
        expect(parseParameters({ [key]: String(value) }).errors[key], key).toContain(spec.title);
      }
      for (const value of [spec.min, spec.max]) {
        const draft = { STANDARD_TASK_CHARS: "1", ADVANCED_TASK_CHARS: "6000", [key]: String(value) };
        expect(parseParameters(draft).errors, key).toEqual({});
      }
    }
  });

  it("拒绝倒置的协作模型阈值", () => {
    expect(parseParameters({ STANDARD_TASK_CHARS: "1700" }).errors.ADVANCED_TASK_CHARS).toBeTruthy();
  });

  it("摘要按实际并发上限显示并区分关闭委派和不限时", () => {
    expect(parameterSummary()).toContain("整轮不限时");
    expect(parameterSummary({ MAX_SUBAGENTS: 1 })).toContain("并行 1 个");
    expect(parameterSummary({ MAX_SUBAGENTS: 0, TASK_TIMEOUT_S: 120 })).toContain("已关闭委派");
    expect(parameterSummary({ MAX_SUBAGENTS: 0, TASK_TIMEOUT_S: 120 })).toContain("整轮 120 秒");
  });
});
