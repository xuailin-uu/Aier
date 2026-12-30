import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { AgentToolCall, KnowledgeReceipt } from "../../lib/ipc/bindings";
import { indexedEvidence, knowledgeReceipts } from "./KnowledgeEvidence";
import { KnowledgeParameters, KnowledgeDetails, KnowledgeInfo } from "./KnowledgeInfo";
import { knowledgeSelectionOf, lastKnowledgeSelection } from "./knowledge-selection";

const selection = { scope: { kind: "selected" as const, ids: ["research"] }, options: { threshold: 0, rerank: false } };
const usage = { inputTokens: 0, outputTokens: 31, contextLimit: null, trimmedTurns: 0 };
const hit = {
  knowledgeBaseId: "research", documentId: "notes", documentName: "记录.md", version: "v1",
  chunkIndex: 3, location: "附录", rank: 1, score: 0.82, text: "", startOffset: 4, endOffset: 7,
};
const receipt: KnowledgeReceipt = {
  query: "为什么需要归档？", selection, effective: { ...selection.options, mode: "keyword", topK: 2 },
  libraries: [{ id: "research", name: "实验资料", fetchedCount: 5 }], hits: [
    { ...hit, citation: 1 }, { ...hit, chunkIndex: 4, rank: 2, citation: 2 }, { ...hit, rank: 3 },
  ],
  fetchedCount: 5, filteredCount: 3, deduplicatedCount: 2, rerankedCount: 0, evidenceCount: 2,
  embeddingMs: 0, searchMs: 6, rerankMs: 0, elapsedMs: 7, warnings: [],
};

function call(knowledge: KnowledgeReceipt): AgentToolCall {
  return { id: knowledge.query, name: "knowledge_search", arguments: "{}", status: "completed", output: "完成",
    textOffsetUtf16: 0, startedAtMs: null, durationMs: 7, knowledge };
}

describe("知识库回执", () => {
  it("多次检索复用编号，重试沿用首次冻结范围，候选和范围外来源不可展开", () => {
    const more = { ...receipt, query: "补充", hits: [
      { ...hit, citation: 2, chunkIndex: 4 }, { ...hit, citation: 3, chunkIndex: 5 },
      { ...hit, citation: 4, knowledgeBaseId: "unknown" },
    ] };
    const reply = { toolCalls: [call(receipt), call(more)] };
    expect(knowledgeSelectionOf(reply)).toEqual(selection);
    const sources = indexedEvidence(knowledgeReceipts(reply));
    expect([...sources.keys()]).toEqual([1, 2, 3]);
    expect(sources.get(3)).toMatchObject({ library: "实验资料", hit: { version: "v1", chunkIndex: 5 } });
    expect(indexedEvidence([{ ...receipt, hits: [{ ...hit, citation: 1, version: "v2" }] }]).get(1)?.hit.version).toBe("v2");
    expect(sources.get(1)?.hit.version).toBe("v1");
    expect(knowledgeSelectionOf({ toolCalls: [] })).toBeUndefined();
  });

  it("跨分页恢复当前会话中序号最大的检索记录，忽略其他会话及普通回复", () => {
    const latest = { scope: { kind: "all" as const }, options: {} };
    const message = {
      conversationId: "current", id: "reply", sequence: 2, toolCalls: [call(receipt)],
      role: "assistant" as const, status: "completed" as const, generationKind: "chat" as const,
      contextCompression: false, content: "", attachments: [], webSearch: null, usage,
      createdAt: "", updatedAt: "",
    };
    const history = [
      { ...message, sequence: 6, toolCalls: [] },
      { ...message, sequence: 5, toolCalls: [call({ ...receipt, selection: latest })] },
      message, { ...message, sequence: 9, conversationId: "other" },
    ];
    expect(lastKnowledgeSelection(history, "current")).toEqual(latest);
    expect(lastKnowledgeSelection(history, "other")).toEqual(selection);
    expect(lastKnowledgeSelection(history, "new")).toBeUndefined();
  });

  it("未检索隐藏入口，有异常或零命中仍显示检索详情", () => {
    const props = { receipts: [], content: "", usage };
    expect(renderToStaticMarkup(<KnowledgeInfo {...props} />)).toBe("");
    expect(renderToStaticMarkup(<KnowledgeInfo {...props} errors={["知识库不可用"]} />)).toContain("知识库检索明细");
    const failed = renderToStaticMarkup(<KnowledgeDetails {...props} errors={["知识库不可用"]} />);
    expect(failed).toContain("知识库不可用");
    const empty = { ...receipt, hits: [], evidenceCount: 0, warnings: ["全部低于阈值"] };
    const details = renderToStaticMarkup(<KnowledgeDetails {...props} receipts={[empty]} />);
    expect(details).toContain("未返回候选片段");
    expect(details).toContain("全部低于阈值");
  });

  it("明细按初筛、去重、重排顺序区分候选、入模与实际引用，保留零值", () => {
    const details = renderToStaticMarkup(<KnowledgeDetails receipts={[receipt]} usage={usage}
      content="例子 `[K2]`。引用 [K1]、[K1]。未知 [K20]。" />);
    expect(details).toContain("送入模型</span><strong>2");
    expect(details).toContain("答案引用</span><strong>1");
    expect(details).not.toContain("生效设置");
    const parameters = renderToStaticMarkup(<KnowledgeParameters receipt={receipt} usage={usage} />);
    expect(parameters).toContain("合并 3 · 初筛后 3 · 去重后 2");
    expect(parameters).toContain("移除重复 1");
    expect(parameters).toContain("相似度 ≥ 0");
    expect(parameters).toContain("不重排");
    expect(parameters).toContain("输入 0 · 输出 31");
  });
});
