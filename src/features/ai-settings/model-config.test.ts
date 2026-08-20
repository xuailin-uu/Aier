import { describe, expect, it } from "vitest";

import {
  categoryPurpose,
  changeExtraBodyParameterType,
  configuredRemoteModelIds,
  createDefaultModelConfig,
  createRemoteModelRequest,
  extraBodyDraftToParameter,
  extraBodyParameterToDraft,
  modelOrderAfterDrop,
  newExtraBodyParameterDraft,
  parseDimensions,
} from "./model-config";

describe("AI 模型配置", () => {
  it("将文本和多模态模型归入同一对话场景", () => {
    expect(categoryPurpose("text")).toBe("chat");
    expect(categoryPurpose("multimodal")).toBe("chat");
    expect(categoryPurpose("embedding")).toBe("embedding");
  });

  it("解析并排序去重向量维度", () => {
    expect(parseDimensions("1536, 768，1536 1024")).toEqual([768, 1024, 1536]);
    expect(() => parseDimensions("0, 768")).toThrow("正整数");
  });

  it("按类型生成 extra_body 参数默认值", () => {
    const base = newExtraBodyParameterDraft();
    expect(extraBodyDraftToParameter({ ...base, key: "mode", defaultText: "fast" })).toEqual({
      key: "mode",
      description: "",
      valueType: "text",
      options: [],
      defaultValue: "fast",
    });
    expect(extraBodyDraftToParameter({ ...base, key: "top_k", valueType: "number", defaultText: "40" }).defaultValue).toBe(40);
    expect(extraBodyDraftToParameter({ ...base, key: "enabled", valueType: "boolean", defaultBoolean: true }).defaultValue).toBe(true);
    expect(extraBodyDraftToParameter({ ...base, key: "thinking", valueType: "json", defaultText: '{"budget":4096}' }).defaultValue).toEqual({ budget: 4096 });
    expect(extraBodyDraftToParameter({ ...base, key: "effort", valueType: "singleSelect", optionsText: "low\nhigh", defaultText: "high" }).defaultValue).toBe("high");
    expect(extraBodyDraftToParameter({ ...base, key: "sources", valueType: "multiSelect", optionsText: "web\nnews", defaultMulti: ["web", "news"] }).defaultValue).toEqual(["web", "news"]);
  });

  it("校验选项与类型切换并支持回填", () => {
    const base = newExtraBodyParameterDraft();
    expect(() => extraBodyDraftToParameter({ ...base, key: "effort", valueType: "singleSelect", optionsText: "low\nlow", defaultText: "low" })).toThrow("不能重复");
    expect(() => extraBodyDraftToParameter({ ...base, key: "top_k", valueType: "number", defaultText: "" })).toThrow("数字默认值");
    expect(changeExtraBodyParameterType({ ...base, defaultText: "old" }, "json").defaultText).toBe("{}");

    const parameter = {
      key: "reasoning_effort",
      description: "推理强度",
      valueType: "singleSelect" as const,
      options: ["low", "high"],
      defaultValue: "high",
    };
    expect(extraBodyDraftToParameter(extraBodyParameterToDraft(parameter))).toEqual(parameter);
  });

  it("远端模型一键添加为待配置的文本模型", () => {
    expect(createRemoteModelRequest("provider-1", "qwen-plus")).toEqual({
      providerId: "provider-1",
      modelId: "qwen-plus",
      displayName: "qwen-plus",
      category: "text",
      isDefault: false,
      config: createDefaultModelConfig(),
    });
  });

  it("只把同一供应商的现有模型标记为已添加", () => {
    const models = [
      { providerId: "provider-1", modelId: "shared-model" },
      { providerId: "provider-2", modelId: "other-model" },
    ];
    expect([...configuredRemoteModelIds(models, "provider-1")]).toEqual(["shared-model"]);
  });

  it("拖拽排序只调整同一使用场景的完整模型顺序", () => {
    const models = [
      { id: "chat-a", purpose: "chat" as const, sortOrder: 0 },
      { id: "image-a", purpose: "imageGeneration" as const, sortOrder: 0 },
      { id: "chat-b", purpose: "chat" as const, sortOrder: 1 },
      { id: "chat-c", purpose: "chat" as const, sortOrder: 2 },
    ];
    expect(modelOrderAfterDrop(models, "chat-a", "chat-b", "after")).toEqual({
      purpose: "chat",
      orderedModelIds: ["chat-b", "chat-a", "chat-c"],
    });
    expect(modelOrderAfterDrop(models, "chat-c", "chat-b", "before")).toEqual({
      purpose: "chat",
      orderedModelIds: ["chat-a", "chat-c", "chat-b"],
    });
    expect(modelOrderAfterDrop(models, "chat-a", "image-a", "before")).toBeNull();
    expect(modelOrderAfterDrop(models, "chat-a", "chat-b", "before")).toBeNull();
  });
});
