import { describe, expect, it } from "vitest";

import { groupModelsByProvider, selectableChatModels } from "./model-options";

const models = [
  { id: "text-a", category: "text" as const, providerName: "供应商 A" },
  { id: "vision-a", category: "multimodal" as const, providerName: "供应商 A" },
  { id: "image-b", category: "image" as const, providerName: "供应商 B" },
  { id: "embedding-b", category: "embedding" as const, providerName: "供应商 B" },
  { id: "text-b", category: "text" as const, providerName: "供应商 B" },
];

describe("聊天模型选择器选项", () => {
  it("只保留文本和多模态模型", () => {
    expect(selectableChatModels(models).map((model) => model.id)).toEqual([
      "text-a",
      "vision-a",
      "text-b",
    ]);
  });

  it("按供应商分组并保持模型顺序", () => {
    const grouped = groupModelsByProvider(selectableChatModels(models));
    expect(grouped.map(([provider, values]) => [
      provider,
      values.map((model) => model.id),
    ])).toEqual([
      ["供应商 A", ["text-a", "vision-a"]],
      ["供应商 B", ["text-b"]],
    ]);
  });
});
