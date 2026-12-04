import { DEFAULT_CHAT_CONTEXT_WINDOW, type AiChatUsage, type AiModel } from "../../lib/ipc/bindings";

export function chatUsageTokens(usage: AiChatUsage): number | null {
  const estimate = usage.breakdown && Object.values(usage.breakdown).reduce((sum, count) => sum + count, 0);
  const input = usage.inputTokens ?? estimate;
  if (input == null && usage.outputTokens === null) return null;
  return (input ?? 0) + (usage.outputTokens ?? 0);
}

type SelectableModelFields = Pick<AiModel, "category" | "providerName">;
type ModelCapabilities = AiModel["config"]["capabilities"];

export type ModelCapabilityKind =
  | "vision"
  | "functionCalling"
  | "structuredOutput"
  | "text";

export function modelCapabilityKinds(
  capabilities: ModelCapabilities,
): ModelCapabilityKind[] {
  const kinds: ModelCapabilityKind[] = [];
  if (capabilities.supportsVision) kinds.push("vision");
  if (capabilities.supportsFunctionCalling) kinds.push("functionCalling");
  if (capabilities.supportsStructuredOutput) kinds.push("structuredOutput");
  return kinds.length > 0 ? kinds : ["text"];
}

export function selectableChatModels<T extends SelectableModelFields>(models: readonly T[]): T[] {
  return models.filter(
    (model) => model.category === "text" || model.category === "multimodal",
  );
}

export function groupModelsByProvider<T extends SelectableModelFields>(
  models: readonly T[],
): Array<[string, T[]]> {
  const groups = new Map<string, T[]>();
  for (const model of models) {
    const values = groups.get(model.providerName) ?? [];
    values.push(model);
    groups.set(model.providerName, values);
  }
  return [...groups.entries()];
}

export function chatContextLimit(model: { config: Pick<AiModel["config"], "contextWindow"> } | null | undefined, historical?: number | null) {
  return model ? model.config.contextWindow ?? DEFAULT_CHAT_CONTEXT_WINDOW : historical ?? null;
}
