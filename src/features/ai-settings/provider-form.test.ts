import { describe, expect, it } from "vitest";

import type { AiProvider } from "../../lib/ipc/bindings";
import {
  filterProviders,
  providerApiFormatLabel,
  providerFormInitialValue,
  validateProviderForm,
} from "./provider-form";

describe("供应商表单初始化", () => {
  it("编辑时回填非敏感供应商字段", () => {
    expect(providerFormInitialValue({
      name: "示例供应商",
      icon: { source: "lobe", value: "OpenAI" },
      baseUrl: "https://api.example.com/v1",
      apiFormat: "responses",
    })).toEqual({
      name: "示例供应商",
      icon: { source: "lobe", value: "OpenAI" },
      baseUrl: "https://api.example.com/v1",
      apiFormat: "responses",
      apiKey: "",
    });
  });

  it("保留 Gemini 原生协议", () => {
    expect(providerFormInitialValue({
      name: "Google", icon: null, baseUrl: "https://generativelanguage.googleapis.com/v1beta", apiFormat: "gemini",
    }).apiFormat).toBe("gemini");
  });

  it("保留 Anthropic Messages 协议", () => {
    expect(providerFormInitialValue({
      name: "Anthropic",
      icon: null,
      baseUrl: "https://api.anthropic.com/v1",
      apiFormat: "anthropicMessages",
    }).apiFormat).toBe("anthropicMessages");
  });

  it("新增时使用空白默认值", () => {
    expect(providerFormInitialValue("new")).toEqual({
      name: "",
      icon: null,
      baseUrl: "",
      apiFormat: "chatCompletions",
      apiKey: "",
    });
  });
});

const providers: AiProvider[] = [
  {
    id: "openai",
    name: "OpenAI",
    icon: null,
    baseUrl: "https://api.openai.com/v1",
    apiFormat: "responses",
    oauthService: null,
    modelPrefix: null,
    hasApiKey: true,
    apiKeys: [],
    modelCount: 2,
    hasTestableModel: true,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  },
  {
    id: "anthropic",
    name: "Claude",
    icon: null,
    baseUrl: "https://api.anthropic.com/v1",
    apiFormat: "anthropicMessages",
    oauthService: "claude",
    modelPrefix: null,
    hasApiKey: false,
    apiKeys: [],
    modelCount: 1,
    hasTestableModel: true,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  },
];

describe("供应商筛选", () => {
  it("按名称或 API 根地址搜索", () => {
    expect(filterProviders(providers, "openai", "all").map((provider) => provider.id)).toEqual([
      "openai",
    ]);
    expect(filterProviders(providers, "anthropic.com", "all").map((provider) => provider.id)).toEqual([
      "anthropic",
    ]);
  });

  it("按 API 格式筛选并提供统一标签", () => {
    expect(filterProviders(providers, "", "anthropicMessages").map((provider) => provider.id)).toEqual([
      "anthropic",
    ]);
    expect(providerApiFormatLabel("responses")).toBe("OpenAI Responses API");
  });

  it("按鉴权方式筛选 OAuth 和 API Key", () => {
    expect(filterProviders(providers, "", "all", "all").map((provider) => provider.id)).toEqual([
      "openai",
      "anthropic",
    ]);
    expect(filterProviders(providers, "", "all", "apiKey").map((provider) => provider.id)).toEqual([
      "openai",
    ]);
    expect(filterProviders(providers, "", "all", "oauth").map((provider) => provider.id)).toEqual([
      "anthropic",
    ]);
  });
});

describe("供应商必填校验", () => {
  it("新增时为每个缺失的必填输入返回字段级提示", () => {
    expect(validateProviderForm(providerFormInitialValue("new"), true)).toEqual({
      name: "请输入供应商名称",
      baseUrl: "请输入 API 根地址",
      apiKey: "请输入 API Key",
    });
  });

  it("编辑时允许 API Key 留空以保持原值", () => {
    expect(validateProviderForm({
      name: "OpenAI",
      icon: null,
      baseUrl: "https://api.openai.com/v1",
      apiFormat: "responses",
      apiKey: "",
    }, false)).toEqual({});
  });
});
