import type { AiApiFormat, AiIcon, OAuthService } from "../../lib/ipc/bindings";

export type ProviderPreset = {
  name: string;
  baseUrl: string;
  docs: string;
  apiFormat: AiApiFormat;
  icon: AiIcon | null;
  service?: OAuthService;
};

function platform(
  name: string,
  brand: string,
  baseUrl: string,
  docs: string,
  apiFormat: AiApiFormat = "chatCompletions",
  service?: OAuthService,
): ProviderPreset {
  return { name, baseUrl, docs, apiFormat, icon: { source: "lobe", value: brand }, ...(service && { service }) };
}

export const providerPresets: ProviderPreset[] = [
  platform("DeepSeek", "DeepSeek", "https://api.deepseek.com", "https://api-docs.deepseek.com/zh-cn/"),
  platform("Kimi", "Kimi", "https://api.moonshot.cn/v1", "https://platform.moonshot.cn/docs/quickstart"),
  platform(
    "智谱 GLM",
    "Zhipu",
    "https://open.bigmodel.cn/api/paas/v4",
    "https://docs.bigmodel.cn/cn/guide/start/introduction",
  ),
  platform(
    "MiniMax",
    "Minimax",
    "https://api.minimax.cn/v1",
    "https://platform.minimax.cn/docs/api-reference/text-openai-api",
  ),
  platform(
    "阿里百炼",
    "Bailian",
    "https://dashscope.aliyuncs.com/compatible-mode/v1",
    "https://help.aliyun.com/zh/model-studio/base-url",
  ),
  platform(
    "火山引擎",
    "Volcengine",
    "https://ark.cn-beijing.volces.com/api/v3",
    "https://www.volcengine.com/docs/82379/1399008",
  ),
  platform(
    "腾讯混元",
    "Hunyuan",
    "https://api.hunyuan.cloud.tencent.com/v1",
    "https://cloud.tencent.com/document/product/1729/111007",
  ),
  platform(
    "魔搭社区",
    "ModelScope",
    "https://api-inference.modelscope.cn/v1",
    "https://www.modelscope.cn/headlines/article/436665",
  ),
  platform(
    "OpenAI",
    "OpenAI",
    "https://api.openai.com/v1",
    "https://platform.openai.com/docs/api-reference/responses",
    "responses",
    "codex",
  ),
  platform(
    "Claude",
    "Claude",
    "https://api.anthropic.com/v1",
    "https://platform.claude.com/docs/en/build-with-claude/working-with-messages",
    "anthropicMessages",
    "claude",
  ),
  platform(
    "Gemini",
    "Gemini",
    "https://generativelanguage.googleapis.com/v1beta",
    "https://ai.google.dev/gemini-api/docs/text-generation",
    "gemini",
    "antigravity",
  ),
  platform(
    "Grok",
    "Grok",
    "https://api.x.ai/v1",
    "https://docs.x.ai/developers/rest-api-reference/inference/responses",
    "responses",
    "xai",
  ),
  platform(
    "OpenRouter",
    "OpenRouter",
    "https://openrouter.ai/api/v1",
    "https://openrouter.ai/developers",
    "chatCompletions",
    "openrouter",
  ),
  { name: "自定义", icon: null, baseUrl: "", docs: "", apiFormat: "chatCompletions" },
];

export function isCustomProviderBaseUrl(baseUrl: string): boolean {
  const normalized = baseUrl.trim().replace(/\/+$/, "").toLocaleLowerCase();
  if (!normalized) return true;
  return !providerPresets.some(
    (preset) => preset.baseUrl && preset.baseUrl.replace(/\/+$/, "").toLocaleLowerCase() === normalized,
  );
}
