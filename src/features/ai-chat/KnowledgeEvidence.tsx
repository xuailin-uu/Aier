import { useQuery } from "@tanstack/react-query";
import { BookOpen, CalendarDays, FileText, Quote } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";

import {
  Glimpse, GlimpseContent, GlimpseTitle, GlimpseTrigger,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands, type AiChatMessage, type AiKnowledgeTab, type KnowledgeHit, type KnowledgeReceipt } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import "./chat-knowledge.css";

type Evidence = { hit: KnowledgeHit; library: string };
export type OpenKnowledge = (knowledge: AiKnowledgeTab) => void;

export function knowledgeReceipts(message: Pick<AiChatMessage, "toolCalls">) {
  return message.toolCalls.flatMap(call => call.knowledge ? [call.knowledge] : []);
}

export function indexedEvidence(receipts: readonly KnowledgeReceipt[]) {
  const evidence = new Map<number, Evidence>();
  for (const receipt of receipts) {
    const libraries = new Map(receipt.libraries.map(item => [item.id, item.name]));
    for (const hit of receipt.hits) {
      const library = libraries.get(hit.knowledgeBaseId);
      if (hit.citation && library && !evidence.has(hit.citation)) evidence.set(hit.citation, { hit, library });
    }
  }
  return evidence;
}

export function knowledgeRenderer(receipts: KnowledgeReceipt[], onOpen: OpenKnowledge) {
  if (!receipts.length) return;
  const sources = indexedEvidence(receipts);
  return (index: number, withWeb: boolean) => {
    const source = sources.get(index);
    if (!source) return;
    return <EvidenceCitation source={source} index={index} withWeb={withWeb} onOpen={() => onOpen({ receipts, index })} />;
  };
}

function EvidenceCitation({ source, index, withWeb, onOpen }: {
  source: Evidence; index: number; withWeb: boolean; onOpen: () => void;
}) {
  const [open, setOpen] = useState(false);
  // A click can beat HoverCard's delayed open. Do not reopen or fetch a second
  // copy behind the sidebar until there is a fresh focus or pointer entry.
  const activated = useRef(false);
  return <sup className="ai-chat-citation">
    <Glimpse open={open} onOpenChange={next => { if (!next || !activated.current) setOpen(next); }}
      openDelay={180} closeDelay={220}>
      <GlimpseTrigger asChild>
        <button type="button" className="chat-knowledge-citation"
          aria-label={"知识库证据 " + index + " " + stripUserSkillPrefix(source.hit.documentName)}
          onFocus={() => { activated.current = false; }}
          onPointerEnter={() => { activated.current = false; }}
          onClick={() => { activated.current = true; setOpen(false); onOpen(); }}>
          [{withWeb ? "知" : ""}{index}]
        </button>
      </GlimpseTrigger>
      <GlimpseContent className="chat-knowledge-preview" data-ai-reply-link-preview side="top">
        <EvidenceTitle source={source} />
        <EvidenceText hit={source.hit} inline />
      </GlimpseContent>
    </Glimpse>
  </sup>;
}

function EvidenceTitle({ source: { library, hit } }: { source: Evidence }) {
  const chunk = "片段 " + (hit.chunkIndex + 1);
  const location = stripUserSkillPrefix(hit.location).trim();
  const version = stripUserSkillPrefix(hit.version);
  const date = /^\d{4}-\d{2}-\d{2}(?=T|$)/u.exec(version)?.[0];
  return <div className="chat-knowledge-title">
    <small><BookOpen size={15} aria-hidden="true" />{stripUserSkillPrefix(library)}
      <b className="chat-knowledge-index">[{hit.citation}]</b>
    </small>
    <GlimpseTitle><FileText size={17} aria-hidden="true" />{stripUserSkillPrefix(hit.documentName)}</GlimpseTitle>
    <span>{location && location !== chunk && location + " · "}{chunk}
      {version && <span title={"版本 " + version}><CalendarDays size={13} aria-hidden="true" />{date ?? version}</span>}
    </span>
  </div>;
}

function EvidenceText({ hit, inline = false }: { hit: KnowledgeHit; inline?: boolean }) {
  const { knowledgeBaseId, documentId, version, startOffset, endOffset } = hit;
  const mark = useRef<HTMLElement>(null);
  // The receipt is a locator, never an authorization to reuse old source text.
  const source = useQuery({
    // Document edits, moves and removal invalidate this preview in a split pane too.
    queryKey: ["knowledge", "documents", knowledgeBaseId, "evidence", documentId, version, startOffset, endOffset],
    queryFn: () => commandData(commands.readKnowledgeEvidence({
      knowledgeBaseId, documentId, version,
      ...(startOffset != null && { startOffset }), ...(endOffset != null && { endOffset }),
    })),
    retry: false, gcTime: 0, staleTime: 0, refetchOnMount: "always", refetchOnWindowFocus: "always",
    networkMode: "always",
  });
  useLayoutEffect(() => {
    if (inline || !mark.current) return;
    const scroller = mark.current.parentElement;
    if (scroller) scroller.scrollTop = mark.current.offsetTop - Math.max(0, scroller.clientHeight - mark.current.offsetHeight) / 2;
  }, [inline, source.data, source.isFetching, startOffset, endOffset]);
  if (source.isPending || source.isFetching) return <span role="status">正在核对原文…</span>;
  if (source.isError) return <span role="alert">{errorMessage(source.error)}</span>;
  const { content } = source.data;
  if (startOffset == null || endOffset == null || startOffset < 0 || endOffset <= startOffset || endOffset > content.length)
    return <span role="alert">无法确认该版本的原文位置。</span>;
  const passage = stripUserSkillPrefix(content.slice(startOffset, endOffset));
  if (inline) return <div className="chat-knowledge-excerpt glimpse__body"><Quote size={16} aria-hidden="true" /><span>{passage}</span></div>;
  return <div role="region" aria-label="知识库原文" className="chat-knowledge-excerpt glimpse__body" tabIndex={0}>
    {stripUserSkillPrefix(content.slice(0, startOffset))}<mark ref={mark}>{passage}</mark>{stripUserSkillPrefix(content.slice(endOffset))}
  </div>;
}

export function KnowledgeEvidencePanel({ knowledge, onChange }: { knowledge: AiKnowledgeTab; onChange: OpenKnowledge }) {
  const evidence = indexedEvidence(knowledge.receipts);
  const selected = evidence.get(knowledge.index);
  if (!selected) return <p role="alert">未找到本轮的证据编号。</p>;
  return <section className="chat-knowledge-evidence" aria-label="知识库证据">
    <Select value={String(knowledge.index)} onValueChange={id => onChange({ ...knowledge, index: Number(id) })}>
      <SelectTrigger aria-label="切换证据"><SelectValue /></SelectTrigger>
      <SelectContent>
        {[...evidence].sort(([a], [b]) => a - b).map(([index, { hit }]) => (
          <SelectItem value={String(index)} key={index}>[{index}] {stripUserSkillPrefix(hit.documentName)} · 片段 {hit.chunkIndex + 1}</SelectItem>
        ))}
      </SelectContent>
    </Select>
    <EvidenceTitle source={selected} />
    <EvidenceText hit={selected.hit} />
  </section>;
}
