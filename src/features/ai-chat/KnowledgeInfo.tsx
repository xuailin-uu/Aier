import { useVirtualizer } from "@tanstack/react-virtual";
import { BookOpenCheck, Braces, ChevronLeft, ChevronRight, CircleCheck, Clock3, Database, FileText, Funnel, Info, LayoutGrid, ListFilter, ScanText, Search, SlidersHorizontal, TriangleAlert } from "lucide-react";
import { useMemo, useRef, useState, type SyntheticEvent } from "react";

import { MessageAction } from "../../components/ai-elements";
import { knowledgeCitationNumbers } from "../../components/ai-elements/knowledge-citation";
import * as Tabs from "../../components/ui/ResponsiveTabs";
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
    options.adaptive != null && (options.adaptive ? "自适应" : "固定参数"),
    options.mode === "hybrid" && options.vectorWeight != null && "向量权重 " + options.vectorWeight,
    options.candidateCount != null && "候选 " + options.candidateCount,
    options.topK != null && "Top K " + options.topK,
    options.threshold != null && "相似度 ≥ " + options.threshold,
    options.neighborCount != null && "相邻片段 " + options.neighborCount,
    options.deduplicate != null && (options.deduplicate ? "去重" : "不去重"),
    options.rerank != null && (options.rerank ? "重排" : "不重排"),
    options.rerank && options.rerankCount != null && "参与重排 " + options.rerankCount,
    options.rerank && options.rerankThreshold != null && "重排分 ≥ " + options.rerankThreshold,
  ].filter(Boolean).join(" · ");
}

function revealDetails(event: SyntheticEvent<HTMLDetailsElement>) {
  if (event.currentTarget.open) event.currentTarget.scrollIntoView({ block: "nearest" });
}

export function KnowledgeDetails({ receipts, content, usage, errors }: Props) {
  const [current, setCurrent] = useState(0);
  const cited = useMemo(() => knowledgeCitationNumbers(content), [content]);
  const receipt = receipts[current];
  const sent = receipt?.hits.filter(hit => hit.citation) ?? [];
  const referenced = sent.filter(hit => hit.citation && cited.has(hit.citation));
  return <>
    <header>
      <strong><BookOpenCheck size={17} />知识库检索明细</strong>
      {receipts.length > 1 && <div>
        <button type="button" className="icon-button" aria-label="上一次检索" disabled={!current}
          onClick={() => setCurrent(current - 1)}><ChevronLeft size={14} /></button>
        <span aria-live="polite">{current + 1} / {receipts.length}</span>
        <button type="button" className="icon-button" aria-label="下一次检索" disabled={current + 1 === receipts.length}
          onClick={() => setCurrent(current + 1)}><ChevronRight size={14} /></button>
      </div>}
    </header>
    {errors?.map((reason, i) => <p key={i} role="alert">{stripUserSkillPrefix(reason)}</p>)}
    {receipt && <Tabs.Root key={current} className="chat-knowledge-tabs" defaultValue="overview">
      <Tabs.List aria-label="检索明细">
        <Tabs.Trigger value="overview"><LayoutGrid size={14} />概览</Tabs.Trigger>
        <Tabs.Trigger value="hits"><ListFilter size={14} />候选片段 {receipt.hits.length}</Tabs.Trigger>
        <Tabs.Trigger value="settings"><SlidersHorizontal size={14} />参数</Tabs.Trigger>
      </Tabs.List>
      <Tabs.Content value="overview" className="chat-knowledge-facts glimpse__body">
        <div className="chat-knowledge-query">
          <Search size={15} /><strong>{stripUserSkillPrefix(receipt.query)}</strong>
          <span><Database size={13} />{receipt.libraries.map(base => stripUserSkillPrefix(base.name)).join("、")}</span>
        </div>
        <div className="chat-knowledge-metrics">
          <div><span><Funnel size={15} />召回</span><strong>{receipt.fetchedCount}</strong></div>
          <div><span><ScanText size={15} />送入模型</span><strong>{receipt.evidenceCount ?? sent.length}</strong></div>
          <div><span><CircleCheck size={15} />答案引用</span><strong>{referenced.length}</strong></div>
        </div>
        <KnowledgeTiming receipt={receipt} />
        {referenced.length > 0 && <section className="chat-knowledge-references">
          <strong>已引用</strong>
          {referenced.map(hit => <div key={hit.citation}>
            <FileText size={15} /><span>{stripUserSkillPrefix(hit.documentName)}</span>
            <small>{stripUserSkillPrefix(hit.location) || "片段 " + (hit.chunkIndex + 1)}</small>
            <b className="chat-knowledge-index">[{hit.citation}]</b>
          </div>)}
        </section>}
        {!receipt.hits.length && <p className="chat-knowledge-empty">未返回候选片段</p>}
        {!!receipt.warnings.length && <details className="chat-knowledge-warnings" onToggle={revealDetails}>
          <summary><TriangleAlert size={15} />检索提示（{receipt.warnings.length}）</summary>
          {receipt.warnings.map((warning, i) => <p key={i}>{stripUserSkillPrefix(warning)}</p>)}
        </details>}
      </Tabs.Content>
      <Tabs.Content value="hits" className="chat-knowledge-results">
        {receipt.hits.length ? <KnowledgeCandidates receipt={receipt} cited={cited} />
          : <p className="chat-knowledge-empty">未返回候选片段</p>}
      </Tabs.Content>
      <Tabs.Content value="settings" className="chat-knowledge-facts glimpse__body">
        <KnowledgeParameters receipt={receipt} usage={usage} />
      </Tabs.Content>
    </Tabs.Root>}
  </>;
}

function duration(ms: number) {
  return ms < 1000 ? ms + " ms" : (ms / 1000).toFixed(2) + " s";
}

function KnowledgeTiming({ receipt }: { receipt: KnowledgeReceipt }) {
  const stages = [
    ["向量化", receipt.embeddingMs], ["检索", receipt.searchMs], ["重排", receipt.rerankMs],
  ] as const;
  const total = Math.max(receipt.elapsedMs, stages.reduce((sum, [, ms]) => sum + ms, 0));
  return <section className="chat-knowledge-timing">
    <strong><Clock3 size={15} />耗时分布<span title={receipt.elapsedMs + " ms"}>{duration(receipt.elapsedMs)}</span></strong>
    {total > 0 && <div className="chat-knowledge-track" aria-hidden="true">
      {stages.map(([name, ms]) => <span key={name} style={{ width: (ms / total * 100) + "%" }} />)}
    </div>}
    <div className="chat-knowledge-legend">
      {stages.map(([name, ms]) => <span key={name} title={ms + " ms"}>{name} {duration(ms)}</span>)}
    </div>
  </section>;
}

export function KnowledgeParameters({ receipt, usage }: { receipt: KnowledgeReceipt; usage: AiChatUsage }) {
  const reranker = receipt.effective.rerank && receipt.effective.rerankModelId;
  return <>
    <dl>
      <dt><Database size={14} />范围</dt>
      <dd>{receipt.libraries.map(base => <div key={base.id}>
        {stripUserSkillPrefix(base.name)}
        {base.fetchedCount != null && " · 取回 " + base.fetchedCount}
        {base.embeddingDimensions != null && " · " + base.embeddingDimensions + " 维"}
      </div>)}</dd>
      <dt><SlidersHorizontal size={14} />生效设置</dt><dd>{stripUserSkillPrefix(optionLabels(receipt.effective)) || "未执行"}</dd>
      <dt><Funnel size={14} />检索</dt><dd>取回 {receipt.fetchedCount} · 合并 {receipt.hits.length}
        {receipt.filteredCount != null && " · 初筛后 " + receipt.filteredCount}
        {" · 去重后 " + receipt.deduplicatedCount}
        {receipt.filteredCount != null && "（移除重复 " + (receipt.filteredCount - receipt.deduplicatedCount) + "）"}
        {receipt.rerankedCount != null && " · 重排 " + receipt.rerankedCount}</dd>
      <dt><Braces size={14} />本轮 Token</dt><dd>输入 {usage.inputTokens ?? "未记录"} · 输出 {usage.outputTokens ?? "未记录"}</dd>
    </dl>
    {(reranker || receipt.libraries.some(base => base.embeddingModelId)) && <details onToggle={revealDetails}>
      <summary>模型标识</summary>
      {receipt.libraries.map(base => base.embeddingModelId && <p key={base.id}>
        {stripUserSkillPrefix(base.name)} · {stripUserSkillPrefix(base.embeddingModelId)}
      </p>)}
      {reranker && <p>重排 · {stripUserSkillPrefix(reranker)}</p>}
    </details>}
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
            <strong data-status={referenced ? "cited" : hit.citation ? "sent" : "candidate"}>{hit.citation ? (referenced ? "已引用" : "已入模") : "候选"}</strong>
            <span>第 {hit.rank} 名 · {hit.score == null ? "未评分" : formatScore.format(hit.score)}
              {hit.rerankRank != null && " → 第 " + hit.rerankRank + " 名"}
              {hit.rerankScore != null && " · " + formatScore.format(hit.rerankScore)}</span>
            {!!hit.citation && <b className="chat-knowledge-index">[{hit.citation}]</b>}
          </div>
          <span className="truncate" title={title}>{title}</span>
        </div>;
      })}
    </div>
  </div>;
}
