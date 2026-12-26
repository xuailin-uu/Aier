import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { AiEntityIcon, lobeIconVariant, modelIcon } from "./AiEntityIcon";

describe("模型图标", () => {
  it.each([
    ["gpt-5.5", "OpenAI"],
    ["openai/o3-mini", "OpenAI"],
    ["gateway/anthropic/claude-sonnet-4", "Claude"],
    ["OPENROUTER/deepseek/deepseek-v3", "DeepSeek"],
    ["models/gemini-2.5-flash", "Gemini"],
    ["Qwen/Qwen3-32B", "Qwen"],
    ["moonshotai/kimi-k2", "Kimi"],
    ["meta-llama/llama-3", "Meta"],
    ["z-ai/glm-5", "ZAI"],
    ["minimax-m2.5", "Minimax"],
    ["custom/unknown", undefined],
  ])("%s 通过真实 ID 匹配可加载的品牌", (modelId, brand) => {
    const result = modelIcon(modelId);
    expect(result?.value).toBe(brand);
    if (brand) expect(lobeIconVariant(brand)).not.toBeNull();
  });

  it("显式图标不改写，匹配结果优先于供应商，缺失时回退到供应商", () => {
    const provider = { source: "lobe", value: "OpenRouter" } as const;
    const saved = { source: "svg", value: "<svg />" } as const;
    expect(modelIcon("gpt-5", saved, provider)).toEqual(saved);
    expect(modelIcon("gpt-5", provider)).toEqual(provider);
    expect(modelIcon("gpt-5", null, provider)).toEqual({ source: "lobe", value: "OpenAI" });
    expect(modelIcon("my-private-v1", null, provider)).toEqual(provider);
  });

  it("未知模型用模型名首字母，避免显示通用机器人", () => {
    const html = renderToStaticMarkup(<AiEntityIcon kind="model" modelId="gateway/my-private-v1" icon={null} />);
    expect(html).toContain(">M</span>");
    expect(html).not.toContain("lucide-bot");
  });
});
