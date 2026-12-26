import { DEFAULT_CHAT_CONTEXT_WINDOW, type AiChatUsage, type AiModel } from "../../lib/ipc/bindings";

export function chatUsageTokens(usage: AiChatUsage): number | null {
  const estimate = usage.breakdown && Object.values(usage.breakdown).reduce((sum, count) => sum + count, 0);
  const input = usage.inputTokens ?? estimate;
  if (input == null && usage.outputTokens === null) return null;
  return (input ?? 0) + (usage.outputTokens ?? 0);
}

export function selectableChatModels<T extends Pick<AiModel, "category">>(models: readonly T[]): T[] {
  return models.filter(
    (model) => model.category === "text" || model.category === "multimodal",
  );
}

export function chatContextLimit(model: { config: Pick<AiModel["config"], "contextWindow"> } | null | undefined, historical?: number | null) {
  return model ? model.config.contextWindow ?? DEFAULT_CHAT_CONTEXT_WINDOW : historical ?? null;
}
