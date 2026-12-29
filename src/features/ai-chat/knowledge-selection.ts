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
