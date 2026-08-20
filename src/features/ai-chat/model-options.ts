import type { AiModel } from "../../lib/ipc/bindings";

type SelectableModelFields = Pick<AiModel, "category" | "providerName">;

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
