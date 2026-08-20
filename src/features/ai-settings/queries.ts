import type { QueryClient } from "@tanstack/react-query";

export const aiProviderQueryKey = ["ai", "providers"] as const;
export const aiModelQueryKey = ["ai", "models"] as const;

export async function invalidateAiProviders(queryClient: QueryClient): Promise<void> {
  await queryClient.invalidateQueries({ queryKey: aiProviderQueryKey });
}

export async function invalidateAiModelsAndProviders(queryClient: QueryClient): Promise<void> {
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: aiModelQueryKey }),
    queryClient.invalidateQueries({ queryKey: aiProviderQueryKey }),
  ]);
}
