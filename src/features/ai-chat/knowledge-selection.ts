import { z } from "zod";
import type { AiChatMessage, KnowledgeSearchOptions, KnowledgeSelection } from "../../lib/ipc/bindings";

export function knowledgeSelectionOf(message: Pick<AiChatMessage, "toolCalls"> | undefined) {
  return message?.toolCalls.find(call => call.knowledge)?.knowledge?.selection;
}

export function removeKnowledgeBase(selection: KnowledgeSelection, id?: string): KnowledgeSelection | undefined {
  if (selection.scope.kind === "all") return;
  const ids = selection.scope.ids.filter(current => current !== id);
  if (ids.length) return { ...selection, scope: { kind: "selected", ids } };
}

export function toggleKnowledgeBase(selection: KnowledgeSelection | undefined, id: string, all: string[]): KnowledgeSelection | undefined {
  const selected = selection?.scope.kind === "all" ? all : selection?.scope.ids ?? [];
  const ids = selected.includes(id) ? selected.filter(current => current !== id) : [...selected, id];
  if (ids.length) return { scope: { kind: "selected", ids }, options: selection?.options ?? {} };
}

export function knowledgeConfigError(options: KnowledgeSearchOptions): string | null {
  const { topK, candidateCount, vectorWeight, threshold, neighborCount, rerank, rerankCount, rerankThreshold } = options;
  for (const [label, value, min] of [
    ["候选召回数", candidateCount, 1], ["Top K", topK, 1], ["相邻片段数", neighborCount, 0],
    ["参与重排数", rerank ? rerankCount : null, 1],
  ] as const) {
    if (value == null) continue;
    if (!Number.isInteger(value) || value < min)
      return label + (min === 1 ? "须为正整数。" : "须为非负整数。");
    if (value > 0xffffffff) return label + "超过接口支持的最大值 4294967295。";
  }
  if (candidateCount != null && topK != null && topK > candidateCount)
    return "Top K 不能超过候选召回数，请调高候选召回数或调低 Top K。";
  if (rerank && candidateCount != null && rerankCount != null && rerankCount > candidateCount)
    return "参与重排数不能超过候选召回数。";
  if (vectorWeight != null && !(vectorWeight >= 0 && vectorWeight <= 1))
    return "向量权重须在 0 到 1 之间。";
  if (threshold != null && !(threshold >= -1 && threshold <= 1))
    return "相似度阈值须在 -1 到 1 之间。";
  if (rerank && rerankThreshold != null && !Number.isFinite(rerankThreshold))
    return "重排阈值须为有限数值。";
  return null;
}

// Persist only IDs and search options. Null records an explicit opt-out, even
// when an older response in the conversation still contains a retrieval receipt.
const preference = z.object({
  scope: z.discriminatedUnion("kind", [
    z.object({ kind: z.literal("all") }).strict(),
    z.object({ kind: z.literal("selected"), ids: z.array(z.string().min(1)).min(1) }).strict(),
  ]),
  options: z.object({
    adaptive: z.boolean().nullish(), deduplicate: z.boolean().nullish(), rerank: z.boolean().nullish(),
    mode: z.enum(["keyword", "vector", "hybrid"]).nullish(), rerankModelId: z.string().nullish(),
    candidateCount: z.number().nullish(), topK: z.number().nullish(), neighborCount: z.number().nullish(),
    threshold: z.number().nullish(), vectorWeight: z.number().nullish(),
    rerankCount: z.number().nullish(), rerankThreshold: z.number().nullish(),
  }).strict(),
}).strict().nullable();

function validPreference(item: unknown): item is KnowledgeSelection | null {
  return preference.safeParse(item).success;
}

export function parseKnowledgePreferences(value: unknown): Record<string, KnowledgeSelection | null> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(Object.entries(value).flatMap(([id, item]) => {
    if (!validPreference(item) || (item && knowledgeConfigError(item.options))) return [];
    return [[id, item] as const];
  }));
}

export function lastKnowledgeSelection(messages: readonly AiChatMessage[], id: string) {
  let latest: KnowledgeSelection | undefined;
  let sequence = -1;
  for (const message of messages) {
    if (message.conversationId !== id || message.sequence <= sequence) continue;
    const selection = knowledgeSelectionOf(message);
    if (selection) {
      latest = selection;
      sequence = message.sequence;
    }
  }
  return latest;
}
