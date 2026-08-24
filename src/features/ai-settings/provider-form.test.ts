import { describe, expect, it } from "vitest";

import { providerFormInitialValue } from "./provider-form";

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
