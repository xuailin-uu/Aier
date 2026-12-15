import { describe, expect, it } from "vitest";

import { lobeIconOptions, lobeIconVariant, serviceBrand } from "./AiEntityIcon";

describe("LobeHub icon catalog", () => {
  it("discovers the complete installed brand icon set", () => {
    expect(lobeIconOptions).toHaveLength(321);
    expect(lobeIconOptions).toEqual(
      expect.arrayContaining(["Ace", "Anthropic", "OpenAI", "YouMind", "Zhipu"]),
    );
  });

  it("matches provider and MCP names without guessing a brand from a substring", () => {
    expect(serviceBrand("Open AI")).toBe("OpenAI");
    expect(serviceBrand("DeepSeek")).toBe("DeepSeek");
    expect(serviceBrand("GitHub MCP Server", true)).toBe("Github");
    expect(serviceBrand("开发工具", true)).toBe("MCP");
    expect(serviceBrand("自建 OpenAI 兼容服务")).toBeUndefined();
  });

  it("prefers Color and falls back to a colored Avatar", () => {
    expect(lobeIconVariant("Google")).toBe("color");
    expect(lobeIconVariant("DeepSeek")).toBe("color");
    expect(lobeIconVariant("OpenAI")).toBe("avatar");
    expect(lobeIconVariant("missing-icon")).toBeNull();
  });
});
