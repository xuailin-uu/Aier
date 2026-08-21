import type { AiApiFormat, AiIcon, AiProvider } from "../../lib/ipc/bindings";

export type ProviderFormValue = {
  name: string;
  icon: AiIcon | null;
  baseUrl: string;
  apiFormat: AiApiFormat;
  apiKey: string;
};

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
