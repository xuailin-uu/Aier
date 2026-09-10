import { describe, expect, it } from "vitest";

import type { McpConfigField } from "../../lib/ipc/bindings";
import { pluginTestTone, pluginUpdateValues } from "./mcp-plugin-editor";

const secretField: McpConfigField = {
  id: "API_KEY",
  label: "API Key",
  description: null,
  kind: "secret",
  pathKind: null,
  required: true,
  secret: true,
  advanced: false,
  defaultValue: null,
  placeholder: null,
  choices: [],
};

describe("MCP 插件凭据编辑", () => {
  it("未修改的掩码和空凭据不会作为新凭据提交", () => {
    const preview = "sk-pro******8X2a";
    const plugin = { fields: [secretField], secretPreviews: { API_KEY: preview } };
    expect(pluginUpdateValues(plugin, { API_KEY: preview })).toEqual({});
    expect(pluginUpdateValues(plugin, { API_KEY: "  " })).toEqual({});
  });

  it("用户输入的新凭据会替换原值", () => {
    const plugin = {
      fields: [secretField],
      secretPreviews: { API_KEY: "sk-pro******8X2a" },
    };
    expect(pluginUpdateValues(plugin, { API_KEY: "sk-new-value" })).toEqual({
      API_KEY: "sk-new-value",
    });
  });

  it("按一秒边界为最近测试结果选择语义色", () => {
    expect(pluginTestTone("healthy", 1_000)).toBe("healthy");
    expect(pluginTestTone("healthy", 1_001)).toBe("warning");
    expect(pluginTestTone("failed", 120)).toBe("failed");
    expect(pluginTestTone("untested", null)).toBe("untested");
  });
});
