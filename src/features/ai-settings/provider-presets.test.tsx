import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { lobeIconVariant } from "./AiEntityIcon";
import { ProviderPlatforms } from "./ProviderCatalog";
import { isCustomProviderBaseUrl, providerPresets } from "./provider-presets";

describe("新增供应商", () => {
  it("预设使用原图标库并提供根地址，自定义保持空白", () => {
    expect(providerPresets.map((preset) => preset.name)).toEqual([
      "DeepSeek",
      "Kimi",
      "智谱 GLM",
      "MiniMax",
      "阿里百炼",
      "火山引擎",
      "腾讯混元",
      "魔搭社区",
      "OpenAI",
      "Claude",
      "Gemini",
      "Grok",
      "OpenRouter",
      "自定义",
    ]);
    for (const preset of providerPresets.slice(0, -1)) {
      expect(preset.icon?.source).toBe("lobe");
      expect(lobeIconVariant(preset.icon?.value ?? "")).not.toBeNull();
      expect(new URL(preset.baseUrl).protocol).toBe("https:");
      expect(preset.baseUrl).not.toMatch(/\/(models|responses|chat\/completions|messages)\/?$/);
    }
    expect(providerPresets.at(-1)).toMatchObject({ icon: null, baseUrl: "", docs: "" });
  });

  it("Gemini 同时提供原生 API Key 和 Antigravity 授权", () => {
    const gemini = providerPresets.find((preset) => preset.name === "Gemini");
    expect(gemini).toMatchObject({ apiFormat: "gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta" });
    expect(gemini?.service).toBe("antigravity");
  });

  it("授权服务由所选平台唯一确定", () => {
    expect(providerPresets.filter((item) => item.service).map((p) => [p.name, p.service, p.apiFormat])).toEqual([
      ["OpenAI", "codex", "responses"],
      ["Claude", "claude", "anthropicMessages"],
      ["Gemini", "antigravity", "gemini"],
      ["Grok", "xai", "responses"],
      ["OpenRouter", "openrouter", "chatCompletions"],
    ]);
  });

  it("平台为互斥选项，保存时整体禁用", () => {
    const html = renderToStaticMarkup(
      <ProviderPlatforms
        active={providerPresets[0]!}
        icon={providerPresets[0]!.icon}
        disabled
        onChange={() => {}}
      />,
    );
    expect(html.match(/type="radio"/g)).toHaveLength(14);
    expect(html.match(/checked=""/g)).toHaveLength(1);
    expect(html).toContain('disabled=""');
  });

  it("仅自定义地址允许配置多个 API Key", () => {
    expect(isCustomProviderBaseUrl("")).toBe(true);
    expect(isCustomProviderBaseUrl("https://toapi.xyz/v1")).toBe(true);
    expect(isCustomProviderBaseUrl("https://api.deepseek.com")).toBe(false);
    expect(isCustomProviderBaseUrl("https://api.openai.com/v1/")).toBe(false);
  });
});
