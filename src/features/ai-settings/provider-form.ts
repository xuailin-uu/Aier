import type { AiApiFormat, AiIcon, AiProvider } from "../../lib/ipc/bindings";

export const providerApiFormatOptions = [
  { value: "chatCompletions", label: "OpenAI Chat Completions" },
  { value: "responses", label: "OpenAI Responses API" },
  { value: "gemini", label: "Gemini GenerateContent API" },
  { value: "anthropicMessages", label: "Anthropic Messages API" },
] as const satisfies readonly { value: AiApiFormat; label: string }[];

export const providerAuthFilterOptions = [
  { value: "all", label: "全部鉴权方式" },
  { value: "apiKey", label: "API Key" },
  { value: "oauth", label: "OAuth" },
] as const;

export type ProviderAuthFilter = (typeof providerAuthFilterOptions)[number]["value"];

export type ProviderApiFormatFilter = AiApiFormat | "all";

export type ProviderFormValue = {
  name: string;
  icon: AiIcon | null;
  baseUrl: string;
  apiFormat: AiApiFormat;
  apiKey: string;
};

export type ProviderFormErrors = Partial<Record<"name" | "baseUrl" | "apiKey", string>>;

type ProviderFormSource = Pick<AiProvider, "name" | "icon" | "baseUrl" | "apiFormat"> | "new" | null;

export function providerFormInitialValue(provider: ProviderFormSource): ProviderFormValue {
  const existing = provider && provider !== "new" ? provider : null;
  return {
    name: existing?.name ?? "",
    icon: existing?.icon ?? null,
    baseUrl: existing?.baseUrl ?? "",
    apiFormat: existing?.apiFormat ?? "chatCompletions",
    apiKey: "",
  };
}

export function providerApiFormatLabel(format: AiApiFormat): string {
  return providerApiFormatOptions.find((option) => option.value === format)?.label ?? format;
}

export function filterProviders(
  providers: readonly AiProvider[],
  search: string,
  apiFormat: ProviderApiFormatFilter,
  authFilter: ProviderAuthFilter = "all",
): AiProvider[] {
  const term = search.trim().toLocaleLowerCase();
  return providers.filter((provider) => {
    const matchesAuth =
      authFilter === "all" ||
      (authFilter === "oauth" ? provider.oauthService !== null : provider.oauthService === null);
    return (
      matchesAuth &&
      (apiFormat === "all" || provider.apiFormat === apiFormat) &&
      (!term ||
        provider.name.toLocaleLowerCase().includes(term) ||
        provider.baseUrl.toLocaleLowerCase().includes(term))
    );
  });
}

export function validateProviderForm(
  value: ProviderFormValue,
  requireApiKey: boolean,
): ProviderFormErrors {
  const errors: ProviderFormErrors = {};
  if (!value.name.trim()) errors.name = "请输入供应商名称";
  if (!value.baseUrl.trim()) errors.baseUrl = "请输入 API 根地址";
  if (requireApiKey && !value.apiKey.trim()) errors.apiKey = "请输入 API Key";
  return errors;
}
