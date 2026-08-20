import type { AiApiFormat, AiProvider } from "../../lib/ipc/bindings";

export type ProviderFormValue = {
  name: string;
  baseUrl: string;
  apiFormat: AiApiFormat;
  apiKey: string;
};

type ProviderFormSource = Pick<AiProvider, "name" | "baseUrl" | "apiFormat"> | "new" | null;

export function providerFormInitialValue(provider: ProviderFormSource): ProviderFormValue {
  const existing = provider && provider !== "new" ? provider : null;
  return {
    name: existing?.name ?? "",
    baseUrl: existing?.baseUrl ?? "",
    apiFormat: existing?.apiFormat ?? "chatCompletions",
    apiKey: "",
  };
}
