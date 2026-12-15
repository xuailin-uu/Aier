import { describe, expect, it } from "vitest";
import type { AiModel } from "../../lib/ipc/bindings";
import { createDefaultModelConfig } from "./model-config";
import { filterModels, normalizeFacetSelection } from "./ModelFilters";

const providers = new Map([
  ["first", { apiFormat: "responses" as const }],
  ["second", { apiFormat: "chatCompletions" as const }],
]);
const vision: AiModel = {
  id: "first-vision", providerId: "first", providerName: "本机", providerIcon: null,
  category: "multimodal", purpose: "chat", modelId: "atlas-v1", displayName: "同名模型",
  isDefault: false, icon: null, sortOrder: 0, createdAt: "", updatedAt: "",
  config: { ...createDefaultModelConfig(), contextWindow: 8192,
    capabilities: { supportsVision: true, supportsFunctionCalling: true, supportsStructuredOutput: false } },
};
const models: AiModel[] = [
  vision,
  { ...vision, id: "second-vision", providerId: "second", providerName: "远端" },
  { ...vision, id: "first-text", modelId: "atlas-text", category: "text", config: createDefaultModelConfig() },
];

type Criteria = Parameters<typeof filterModels>[2];

function matching(overrides: Partial<Criteria>) {
  return filterModels(models, providers, {
    search: "", categoryFilters: new Set(), providerFilters: new Set(), apiFormatFilters: new Set(),
    capabilityFilters: new Set(), contextWindowRange: [0, Number.MAX_SAFE_INTEGER], includeUnsetContextWindow: true,
    ...overrides,
  }).map(model => model.id);
}

describe("模型池和协作模型选择器", () => {
  it("按配置 ID 区分同名模型，搜索名称、模型 ID 或供应商", () => {
    expect(matching({ search: "同名" })).toHaveLength(3);
    expect(matching({ search: "远端" })).toEqual(["second-vision"]);
    expect(matching({ search: " ATLAS-V1 ", providerFilters: new Set(["first"]) })).toEqual(["first-vision"]);
  });

  it("类型和协议可与供应商、能力、上下文范围组合", () => {
    const filters: Partial<Criteria> = {
      categoryFilters: new Set(["multimodal"]), apiFormatFilters: new Set(["responses"]),
      capabilityFilters: new Set(["supportsVision", "supportsFunctionCalling"]), contextWindowRange: [8192, 8192],
    };
    expect(matching(filters)).toEqual(["first-vision"]);
    expect(matching({ ...filters, providerFilters: new Set(["second"]) })).toEqual([]);
    expect(matching({ ...filters, capabilityFilters: new Set(["supportsVision", "supportsStructuredOutput"]) })).toEqual([]);
  });

  it("独立控制未知窗口，选择全部后清空已选类型", () => {
    expect(matching({ contextWindowRange: [1, 8191] })).toEqual(["first-text"]);
    expect(matching({ contextWindowRange: [1, 8191], includeUnsetContextWindow: false })).toEqual([]);
    expect(normalizeFacetSelection(new Set(["text"]), ["text", "all"]).size).toBe(0);
  });
});
