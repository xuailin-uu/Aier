import { describe, expect, it } from "vitest";

import {
  chatContextLimit,
  selectableChatModels,
} from "./model-options";

const models = [
  { id: "text-a", category: "text" as const, providerName: "供应商 A" },
  { id: "vision-a", category: "multimodal" as const, providerName: "供应商 A" },
  { id: "image-b", category: "image" as const, providerName: "供应商 B" },
  { id: "embedding-b", category: "embedding" as const, providerName: "供应商 B" },
  { id: "text-b", category: "text" as const, providerName: "供应商 B" },
];

describe("聊天模型选择器选项", () => {
  it("已选择的模型按显式窗口或一百万计算，旧消息的窗口只用于无模型的历史", () => {
    expect(chatContextLimit({ config: { contextWindow: null } }, 32768)).toBe(1_000_000);
    expect(chatContextLimit({ config: { contextWindow: 64000 } })).toBe(64000);
    expect(chatContextLimit(null, 32768)).toBe(32768);
    expect(chatContextLimit(null)).toBeNull();
  });

  it("只保留文本和多模态模型", () => {
    expect(selectableChatModels(models).map((model) => model.id)).toEqual([
      "text-a",
      "vision-a",
      "text-b",
    ]);
  });

  it("空对话列表不借用其他用途的模型", () => {
    expect(selectableChatModels(models.filter(model => model.providerName === "供应商 B" && model.id !== "text-b"))).toEqual([]);
  });
});
