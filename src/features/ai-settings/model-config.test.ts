import { describe, expect, it } from "vitest";

import {
  categoryPurpose,
  categorySupportsModelTest,
  changeExtraBodyArrayBehavior,
  changeExtraBodyArrayItemType,
  changeExtraBodyArraySelectionMode,
  changeExtraBodyValueType,
  configuredRemoteModelIds,
  contextWindowInput,
  createExtraBodyJsonPreview,
  createDefaultModelConfig,
  createRemoteModelRequest,
  extraBodyDraftToParameter,
  extraBodyDraftsToParameters,
  extraBodyParameterToDraft,
  modelOrderAfterDrop,
  newExtraBodyArrayItemDraft,
  newExtraBodyObjectItemDraft,
  newExtraBodyParameterDraft,
  newExtraBodyValueDraft,
  parseDimensions,
  parseContextWindow,
} from "./model-config";

import { decodeExtraBodyClipboard, encodeExtraBodyClipboard } from "./extra-body-clipboard";

describe("extra_body 配置复制粘贴", () => {
  const parameter = {
    ...newExtraBodyParameterDraft(),
    key: "reasoning",
    value: {
      ...newExtraBodyValueDraft("object"),
      objectItems: [{
        key: "effort",
        value: {
          ...newExtraBodyValueDraft("array"),
          arraySelectionMode: "single" as const,
          singleSelectionOutput: "array" as const,
          arrayControlId: "effort",
          arrayItems: [
            { ...newExtraBodyArrayItemDraft("string"), stringValue: "high", itemDefaultSelected: true },
            { ...newExtraBodyArrayItemDraft("string"), stringValue: "low", itemDescription: "低强度" },
          ],
        },
      }],
    },
  };

  it("克隆嵌套类型、默认选项和可选描述，得到独立草稿", () => {
    const original = [parameter];
    const copy = decodeExtraBodyClipboard(encodeExtraBodyClipboard(original));
    expect(extraBodyDraftsToParameters(copy)).toEqual(extraBodyDraftsToParameters(original));
    expect(createExtraBodyJsonPreview(copy).json).toBe(JSON.stringify({ reasoning: { effort: ["high"] } }, null, 2));
    expect(copy[0]?.description).toBe("");
    copy[0]!.value.objectItems[0]!.value.arrayItems[0]!.stringValue = "medium";
    expect(original[0]?.value.objectItems[0]?.value.arrayItems[0]?.stringValue).toBe("high");
  });

  it("拒绝无关文本、损坏的节点、不支持的版本和超限内容", () => {
    const encoded = encodeExtraBodyClipboard([parameter]);
    expect(() => decodeExtraBodyClipboard('{"reasoning":"high"}')).toThrow("不是有效的");
    expect(() => decodeExtraBodyClipboard(encoded.replace('"version":1', '"version":2'))).toThrow("不是有效的");
    expect(() => decodeExtraBodyClipboard(encoded.replace('"stringValue":"high"', '"stringValue":true'))).toThrow("不是有效的");
    expect(() => decodeExtraBodyClipboard("中".repeat(24 * 1024))).toThrow("大小上限");
  });
});

describe("AI 模型配置", () => {
  it("将文本和多模态模型归入同一对话场景", () => {
    expect(categoryPurpose("text")).toBe("chat");
    expect(categoryPurpose("multimodal")).toBe("chat");
    expect(categoryPurpose("embedding")).toBe("embedding");
  });

  it("允许对话、向量和重排序模型执行对应协议测试", () => {
    expect(categorySupportsModelTest("text")).toBe(true);
    expect(categorySupportsModelTest("multimodal")).toBe(true);
    expect(categorySupportsModelTest("embedding")).toBe(true);
    expect(categorySupportsModelTest("reranker")).toBe(true);
    expect(categorySupportsModelTest("image")).toBe(false);
  });

  it("解析并排序去重向量维度", () => {
    expect(parseDimensions("1536, 768，1536 1024")).toEqual([768, 1024, 1536]);
    expect(() => parseDimensions("0, 768")).toThrow("正整数");
  });

  it("按 K/M 换算上下文窗口", () => {
    expect(contextWindowInput(128_000)).toEqual({ amount: "128", unit: "k" });
    expect(contextWindowInput(2_000_000)).toEqual({ amount: "2", unit: "m" });
    expect(parseContextWindow("128", "k")).toBe(128_000);
    expect(parseContextWindow("1.5", "m")).toBe(1_500_000);
    expect(parseContextWindow("1.001", "k")).toBe(1_001);
    expect(parseContextWindow("1.000001", "m")).toBe(1_000_001);
    expect(() => parseContextWindow("1.0005", "k")).toThrow("正整数");
    expect(() => parseContextWindow("0", "k")).toThrow("正整数");
  });

  it("按六种类型生成 extra_body 参数值", () => {
    const base = newExtraBodyParameterDraft();
    expect(extraBodyDraftToParameter({
      ...base,
      key: "mode",
      value: { ...base.value, stringValue: "fast" },
    })).toEqual({
      key: "mode",
      description: "",
      value: { valueType: "string", stringValue: "fast" },
    });
    expect(extraBodyDraftToParameter({ ...base, key: "top_k", value: { ...newExtraBodyValueDraft("integer"), integerText: "40" } }).value).toEqual({ valueType: "integer", integerValue: 40 });
    expect(extraBodyDraftToParameter({ ...base, key: "temperature", value: { ...newExtraBodyValueDraft("number"), numberText: "0.25" } }).value).toEqual({ valueType: "number", numberValue: 0.25 });
    expect(extraBodyDraftToParameter({ ...base, key: "enabled", value: { ...newExtraBodyValueDraft("boolean"), booleanValue: true } }).value).toEqual({ valueType: "boolean", booleanValue: true });

    const objectValue = newExtraBodyValueDraft("object");
    objectValue.objectItems = [
      { key: "budget", value: { ...newExtraBodyValueDraft("integer"), integerText: "4096" } },
    ];
    expect(extraBodyDraftToParameter({ ...base, key: "thinking", value: objectValue }).value).toEqual({
      valueType: "object",
      objectItems: [{ key: "budget", value: { valueType: "integer", integerValue: 4096 } }],
    });

    const arrayValue = changeExtraBodyArrayItemType(newExtraBodyValueDraft("array"), "string");
    arrayValue.arrayItems = [
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "web" },
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "news" },
    ];
    expect(extraBodyDraftToParameter({ ...base, key: "sources", value: arrayValue }).value).toEqual({
      valueType: "array",
      arrayItemType: "string",
      arraySelectionMode: "fixed",
      arrayItems: [
        { valueType: "string", stringValue: "web", itemId: expect.any(String) },
        { valueType: "string", stringValue: "news", itemId: expect.any(String) },
      ],
    });
  });

  it("校验数值、嵌套深度并支持递归回填", () => {
    const base = newExtraBodyParameterDraft();
    expect(() => extraBodyDraftToParameter({ ...base, key: "top_k", value: newExtraBodyValueDraft("integer") })).toThrow("integer 值");
    expect(() => extraBodyDraftToParameter({ ...base, key: "top_k", value: { ...newExtraBodyValueDraft("integer"), integerText: "1.5" } })).toThrow("安全整数");
    expect(changeExtraBodyValueType({ ...base.value, stringValue: "old" }, "object")).toEqual(newExtraBodyValueDraft("object"));

    const parameter = {
      key: "thinking",
      description: "思考配置",
      value: {
        valueType: "object" as const,
        objectItems: [{
          key: "budget",
          value: { valueType: "integer" as const, integerValue: 4096 },
        }],
      },
    };
    expect(extraBodyDraftToParameter(extraBodyParameterToDraft(parameter))).toEqual(parameter);

    const level1 = newExtraBodyValueDraft("object");
    const level2 = newExtraBodyObjectItemDraft();
    level2.key = "level2";
    level2.value = newExtraBodyValueDraft("object");
    const level3 = newExtraBodyObjectItemDraft();
    level3.key = "level3";
    level3.value = newExtraBodyValueDraft("object");
    const level4 = newExtraBodyObjectItemDraft();
    level4.key = "level4";
    level4.value = newExtraBodyValueDraft("object");
    const level5 = newExtraBodyObjectItemDraft();
    level5.key = "level5";
    level5.value = { ...newExtraBodyValueDraft("string"), stringValue: "too deep" };
    level4.value.objectItems = [level5];
    level3.value.objectItems = [level4];
    level2.value.objectItems = [level3];
    level1.objectItems = [level2];
    expect(() => extraBodyDraftToParameter({ ...base, key: "nested", value: level1 })).toThrow("4 层");
  });

  it("生成与最终请求字段一致的 extra_body JSON 预览", () => {
    const thinking = newExtraBodyValueDraft("object");
    thinking.objectItems = [
      { key: "enabled", value: { ...newExtraBodyValueDraft("boolean"), booleanValue: true } },
      { key: "budget", value: { ...newExtraBodyValueDraft("integer"), integerText: "4096" } },
    ];
    const sources = changeExtraBodyArrayItemType(newExtraBodyValueDraft("array"), "string");
    sources.arrayItems = [
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "web" },
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "news" },
    ];
    const drafts = [
      { ...newExtraBodyParameterDraft(), key: "thinking", value: thinking },
      { ...newExtraBodyParameterDraft(), key: "sources", value: sources },
    ];

    expect(createExtraBodyJsonPreview(drafts)).toEqual({
      json: JSON.stringify({
        thinking: { enabled: true, budget: 4096 },
        sources: ["web", "news"],
      }, null, 2),
      error: null,
    });
  });

  it("JSON 预览与保存共用根参数去重和数值校验", () => {
    const duplicateDrafts = [
      { ...newExtraBodyParameterDraft(), key: "mode" },
      { ...newExtraBodyParameterDraft(), key: " mode " },
    ];
    expect(() => extraBodyDraftsToParameters(duplicateDrafts)).toThrow("参数键不能重复：mode");
    expect(createExtraBodyJsonPreview(duplicateDrafts)).toEqual({
      json: null,
      error: "extra_body 参数键不能重复：mode",
    });

    const invalidInteger = {
      ...newExtraBodyParameterDraft(),
      key: "top_k",
      value: newExtraBodyValueDraft("integer"),
    };
    expect(createExtraBodyJsonPreview([invalidInteger])).toEqual({
      json: null,
      error: "参数 top_k 需要设置 integer 值",
    });
  });

  it("配置数组单选和多选默认值并生成默认 JSON", () => {
    const fixed = newExtraBodyValueDraft("array");
    fixed.arrayItems = [
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "web", itemLabel: "网页", itemDescription: "网页来源" },
      { ...newExtraBodyArrayItemDraft("string"), stringValue: "news", itemLabel: "新闻", itemDescription: "新闻来源" },
    ];
    const multiple = changeExtraBodyArraySelectionMode(fixed, "multiple");
    expect(multiple.arrayControlId).not.toBe("");
    expect(multiple.arrayItems.every((item) => item.itemDefaultSelected)).toBe(true);

    const single = changeExtraBodyArraySelectionMode(multiple, "single");
    expect(single.arrayItems.map((item) => item.itemDefaultSelected)).toEqual([true, false]);
    expect(createExtraBodyJsonPreview([{
      ...newExtraBodyParameterDraft(),
      key: "sources",
      description: "搜索来源",
      value: single,
    }])).toEqual({
      json: JSON.stringify({ sources: "web" }, null, 2),
      error: null,
    });

    const singleArray = changeExtraBodyArrayBehavior(single, "singleArray");
    expect(createExtraBodyJsonPreview([{
      ...newExtraBodyParameterDraft(),
      key: "tools",
      description: "工具",
      value: singleArray,
    }])).toEqual({
      json: JSON.stringify({ tools: ["web"] }, null, 2),
      error: null,
    });

    const legacyTools = extraBodyParameterToDraft({
      key: "tools",
      description: "工具",
      value: {
        valueType: "array",
        arrayItemType: "string",
        arraySelectionMode: "single",
        arrayControlId: "tools-control",
        arrayItems: [{
          valueType: "string",
          stringValue: "web",
          itemId: "web",
          itemDescription: "网页搜索",
          itemDefaultSelected: true,
        }],
      },
    });
    expect(legacyTools.value.singleSelectionOutput).toBe("array");
    expect(extraBodyDraftToParameter(legacyTools).value.singleSelectionOutput).toBe("array");

    const invalid = {
      ...single,
      arrayItems: single.arrayItems.map((item) => ({ ...item, itemDefaultSelected: false })),
    };
    expect(createExtraBodyJsonPreview([{
      ...newExtraBodyParameterDraft(),
      key: "sources",
      description: "搜索来源",
      value: invalid,
    }]).error).toContain("必须且只能设置一个默认选项");
  });

  it("远端模型默认 1M 多模态，不预设生成上限", () => {
    expect(createRemoteModelRequest("provider-1", "qwen-plus")).toEqual({
      providerId: "provider-1",
      apiKeyId: null,
      modelId: "qwen-plus",
      displayName: "qwen-plus",
      icon: null,
      category: "multimodal",
      isDefault: false,
      config: {
        ...createDefaultModelConfig(),
        capabilities: { supportsVision: true, supportsStructuredOutput: true, supportsFunctionCalling: true },
        contextWindow: 1_000_000,
      },
    });
    expect(createRemoteModelRequest("provider-1", "qwen-max", null, "key-2").apiKeyId).toBe("key-2");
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

it("加入模型池时保留网关账号路由，只从显示名去除对应前缀", () => {
  const model = createRemoteModelRequest("example", "dt-abc/vendor/model", "dt-abc/");
  expect(model.modelId).toBe("dt-abc/vendor/model");
  expect(model.displayName).toBe("vendor/model");
  expect(createRemoteModelRequest("example", "vendor/model", null).displayName).toBe("vendor/model");
});
