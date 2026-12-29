import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronLeft, ChevronRight, Info } from "lucide-react";
import { useMemo, useRef, useState } from "react";

import { MessageAction } from "../../components/ai-elements";
import { knowledgeCitationNumbers } from "../../components/ai-elements/knowledge-citation";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import type { AiChatUsage, KnowledgeReceipt, KnowledgeSearchOptions } from "../../lib/ipc/bindings";
import { ChatHoverPanel } from "./ChatHoverPanel";
import "./chat-knowledge.css";

type Props = {
  receipts: KnowledgeReceipt[];
  content: string;
  usage: AiChatUsage;
  errors?: string[];
};

export function KnowledgeInfo(props: Props) {
  if (!props.receipts.length && !props.errors?.length) return null;
  return <ChatHoverPanel label="知识库检索明细" className="chat-knowledge-info" button={
    <MessageAction label="知识库检索明细"><Info size={15} aria-hidden="true" /></MessageAction>
  }>
    <KnowledgeDetails {...props} />
  </ChatHoverPanel>;
}

const modes = { hybrid: "混合检索", vector: "向量检索", keyword: "关键词检索" };
const formatScore = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 4 });

function optionLabels(options: KnowledgeSearchOptions) {
  return [
    options.mode && modes[options.mode],
    options.mode === "hybrid" && options.vectorWeight != null && "向量权重 " + options.vectorWeight,
    options.candidateCount != null && "候选 " + options.candidateCount,
    options.topK != null && "Top K " + options.topK,
    options.threshold != null && "相似度 ≥ " + options.threshold,
    options.neighborCount != null && "相邻片段 " + options.neighborCount,
    options.deduplicate != null && (options.deduplicate ? "去重" : "不去重"),
    options.rerank != null && (options.rerank ? "重排 " + (options.rerankModelId ?? "沿用知识库配置") : "不重排"),
    options.rerank && options.rerankCount != null && "参与重排 " + options.rerankCount,
    options.rerank && options.rerankThreshold != null && "重排分 ≥ " + options.rerankThreshold,
  ].filter(Boolean).join(" · ");
}

export function KnowledgeDetails({ receipts, content, usage, errors }: Props) {
  const [current, setCurrent] = useState(0);
  const cited = useMemo(() => knowledgeCitationNumbers(content), [content]);
  const receipt = receipts[current];
  const sent = receipt?.hits.filter(hit => hit.citation) ?? [];
  const referenced = sent.filter(hit => hit.citation && cited.has(hit.citation));
  return <>
    <header>
      <strong>知识库检索明细</strong>
      {receipts.length > 1 && <div>
        <button type="button" className="icon-button" aria-label="上一次检索" disabled={!current}
          onClick={() => setCurrent(current - 1)}><ChevronLeft size={14} /></button>
        <span aria-live="polite">{current + 1} / {receipts.length}</span>
        <button type="button" className="icon-button" aria-label="下一次检索" disabled={current + 1 === receipts.length}
          onClick={() => setCurrent(current + 1)}><ChevronRight size={14} /></button>
      </div>}
    </header>
    <div className="chat-knowledge-facts glimpse__body" key={current}>
      {errors?.map((reason, i) => <p key={i} role="alert">{stripUserSkillPrefix(reason)}</p>)}
      {receipt && <>
        <p>{stripUserSkillPrefix(receipt.query)}</p>
        {receipt.warnings.map((warning, i) => <p role="status" key={i}>{stripUserSkillPrefix(warning)}</p>)}
        <dl>
          <dt>范围</dt>
          <dd>{receipt.libraries.map(library => <div key={library.id}>
            {stripUserSkillPrefix(library.name)}
            {library.fetchedCount != null && " · 取回 " + library.fetchedCount}
            {library.embeddingDimensions != null && " · " + library.embeddingDimensions + " 维"}
            {library.embeddingModelId && " · " + stripUserSkillPrefix(library.embeddingModelId)}
          </div>)}</dd>
          <dt>生效设置</dt><dd>{stripUserSkillPrefix(optionLabels(receipt.effective)) || "未执行"}</dd>
          <dt>检索</dt><dd>取回 {receipt.fetchedCount} · 合并 {receipt.hits.length}
            {receipt.filteredCount != null && " · 初筛后 " + receipt.filteredCount}
            {" · 去重后 " + receipt.deduplicatedCount}
            {receipt.filteredCount != null && "（移除重复 " + (receipt.filteredCount - receipt.deduplicatedCount) + "）"}
            {receipt.rerankedCount != null && " · 重排 " + receipt.rerankedCount}</dd>
          <dt>使用</dt><dd>送入模型 {receipt.evidenceCount ?? sent.length} · 答案引用 {referenced.length}</dd>
          <dt>耗时</dt><dd>向量化 {receipt.embeddingMs} ms · 检索 {receipt.searchMs} ms · 重排 {receipt.rerankMs} ms · 总计 {receipt.elapsedMs} ms</dd>
        </dl>
      </>}
      <p className="chat-knowledge-tokens">本轮 Token · 输入 {usage.inputTokens ?? "未记录"} · 输出 {usage.outputTokens ?? "未记录"}</p>
    </div>
    {receipt && (receipt.hits.length > 0
      ? <KnowledgeCandidates key={"hits-" + current} receipt={receipt} cited={cited} />
      : <p className="chat-knowledge-empty">未返回候选片段</p>)}
  </>;
}

function KnowledgeCandidates({ receipt, cited }: { receipt: KnowledgeReceipt; cited: Set<number> }) {
  const viewport = useRef<HTMLDivElement>(null);
  const names = new Map(receipt.libraries.map(base => [base.id, base.name]));
  const rows = useVirtualizer({
    count: receipt.hits.length, getScrollElement: () => viewport.current, estimateSize: () => 66,
  });
  return <div className="chat-knowledge-candidates glimpse__body" aria-label="检索候选与排名" role="region" tabIndex={0} ref={viewport}>
    <div style={{ height: rows.getTotalSize() }}>
      {rows.getVirtualItems().map(row => {
        const hit = receipt.hits[row.index]!;
        const referenced = hit.citation && cited.has(hit.citation);
        const title = stripUserSkillPrefix([names.get(hit.knowledgeBaseId), hit.documentName, hit.location].filter(Boolean).join(" · "));
        return <div ref={rows.measureElement} key={row.key} data-index={row.index} className="chat-knowledge-candidate"
          style={{ transform: "translateY(" + row.start + "px)" }}>
          <div>
            <strong data-used={!!referenced}>{hit.citation ? "[" + hit.citation + "] " + (referenced ? "已引用" : "已入模") : "候选"}</strong>
            <span>第 {hit.rank} 名 · {hit.score == null ? "未评分" : formatScore.format(hit.score)}
              {hit.rerankRank != null && " → 第 " + hit.rerankRank + " 名"}
              {hit.rerankScore != null && " · " + formatScore.format(hit.rerankScore)}</span>
          </div>
          <span className="truncate" title={title}>{title}</span>
        </div>;
      })}
    </div>
  </div>;
}
