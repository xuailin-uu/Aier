import type {
  WebSearchApiKeyChange,
  WebSearchProviderConfig,
  WebSearchProviderKind,
} from "../../lib/ipc/bindings";

export const webSearchProviderMetadata: ReadonlyArray<{
  provider: WebSearchProviderKind;
  label: string;
  description: string;
}> = [
  {
    provider: "tavily",
    label: "Tavily",
    description: "面向 AI 应用的通用网页搜索。",
  },
  {
    provider: "serpApi",
    label: "SerpApi",
    description: "使用 Google 引擎返回自然搜索结果。",
  },
  {
    provider: "exa",
    label: "Exa",
    description: "语义搜索并使用 highlights 生成摘要。",
  },
  {
    provider: "duckDuckGo",
    label: "DuckDuckGo",
    description: "通过 DuckDuckGo HTML 搜索网页，无需 API Key。",
  },
];

export function providerLabel(provider: WebSearchProviderKind): string {
  return webSearchProviderMetadata.find((item) => item.provider === provider)?.label ?? provider;
}

export function providerRequiresApiKey(provider: WebSearchProviderKind): boolean {
  return provider !== "duckDuckGo";
}

export function canEnableProvider(provider: WebSearchProviderConfig): boolean {
  return !providerRequiresApiKey(provider.provider) ||
    (provider.hasApiKey && provider.testStatus === "success");
}

export function isProviderEligible(provider: WebSearchProviderConfig): boolean {
  return provider.enabled && canEnableProvider(provider);
}

export function eligibleDefaultProviders(
  providers: WebSearchProviderConfig[],
): WebSearchProviderConfig[] {
  return providers.filter(isProviderEligible);
}

export function apiKeyChangeForDraft(draft: string): WebSearchApiKeyChange {
  const value = draft.trim();
  return value ? { type: "replace", value } : { type: "unchanged" };
}

export function parseBoundedInteger(
  value: string,
  minimum: number,
  maximum: number,
): number | null {
  if (!/^\d+$/.test(value.trim())) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= minimum && parsed <= maximum
    ? parsed
    : null;
}
