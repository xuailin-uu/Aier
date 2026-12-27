import { SearchField } from "../../components/ui/SearchField";
import { artifactDrag } from "./chat-drop-files";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Download, File, FileArchive, FileText, Film, Image } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { ToggleGroup, ToggleGroupItem } from "../../components/ui/ToggleGroup";
import type { AiChatMessage } from "../../lib/ipc/bindings";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { errorMessage } from "../local-terminal/ipc";
import { branchStates, useSubagentRuns } from "./subagent-runs";
import { delegationAssignment } from "./agent-execution-model";
import { SubagentAvatar } from "../../components/ai-elements/SubagentAvatar";
import type { SummaryTarget } from "./companion-panel-model";
import { type artifactPage, summaryRecords, type SummaryRecord, artifactPreview, artifactTypes, downloadArtifact, type ChatArtifact } from "./chat-artifacts";
import { previewContent } from "./ReplyFilePreview";
import { WebSourceList, usePrefetchSourceIcons } from "./WebSearchSources";

const icons = { 图片: Image, 视频: Film, 压缩包: FileArchive, 文档: FileText, PDF: FileText, 其他: File };
function useArtifactPreview(item: ChatArtifact, enabled = true) {
  return useQuery({
    queryKey: ["chat-artifact-preview", item.id], queryFn: () => artifactPreview(item),
    enabled, gcTime: 0, staleTime: Infinity, retry: false, refetchOnWindowFocus: false,
  });
}

function Thumbnail({ item }: { item: ChatArtifact }) {
  const preview = useArtifactPreview(item, item.category === "图片" || item.category === "视频");
  const [broken, setBroken] = useState(false);
  const Icon = icons[item.category];
  const data = preview.data;
  const video = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    const node = video.current;
    if (!node || broken || !data?.dataUrl) return;
    node.src = data.dataUrl;
    return () => { node.removeAttribute("src"); node.load(); };
  }, [data, broken]);
  return <span className="chat-artifacts__thumbnail" aria-hidden="true">
    {!broken && data?.kind === "image" && data.dataUrl
      ? <img draggable={false} alt="" src={data.dataUrl} onError={() => setBroken(true)} />
      : !broken && data?.kind === "video" && data.dataUrl
        ? <video ref={video} muted playsInline preload="metadata" onError={() => setBroken(true)}
          onLoadedMetadata={({ currentTarget }) => {
            if (currentTarget.duration > 0) currentTarget.currentTime = Math.min(1, currentTarget.duration / 10);
          }} />
        : <Icon size={21} />}
  </span>;
}

function DownloadButton({ item }: { item: ChatArtifact }) {
  const [busy, setBusy] = useState(false);
  return <button className="icon-button" type="button" title="下载" aria-label={"下载 " + item.name} disabled={busy}
    onClick={async () => {
      setBusy(true);
      try { await downloadArtifact(item); } catch (error) { toast.error(errorMessage(error)); }
      finally { setBusy(false); }
    }}><Download size={15} aria-hidden="true" /></button>;
}

export function ArtifactPreview({ item }: { item: ChatArtifact }) {
  const preview = useArtifactPreview(item);
  return <section className="ai-reply-preview" aria-label={item.name + " 产物预览"}>
    <header className="ai-project-panel__bar">
      <span {...artifactDrag(item)} title={item.path}>{item.name}</span>
      <DownloadButton item={item} />
    </header>
    <div className="ai-reply-preview__body">
      {preview.isPending ? <span role="status">正在加载预览…</span>
        : preview.isError ? <span role="alert">{errorMessage(preview.error)}</span>
        : !preview.data || preview.data.kind === "unsupported" || preview.data.mimeType === "text/x-hex"
          ? <p>此文件暂不支持预览，可下载后查看。</p>
          : previewContent(preview.data, item.name, preview.dataUpdatedAt)}
    </div>
  </section>;
}

function ArtifactList({ items, select }: { items: ChatArtifact[]; select: (item: ChatArtifact) => void }) {
  const scroll = useRef<HTMLDivElement>(null);
  const rows = useVirtualizer({
    count: items.length, getScrollElement: () => scroll.current, estimateSize: () => 60,
    getItemKey: index => items[index]!.id,
  });
  return <div className="chat-artifacts__list" ref={scroll} role="list">
    <div style={{ height: rows.getTotalSize(), position: "relative" }}>
      {rows.getVirtualItems().map(row => {
        const item = items[row.index]!;
        return <div className="chat-artifacts__row" key={item.id} role="listitem" data-index={row.index}
          ref={rows.measureElement} style={{ position: "absolute", width: "100%", transform: "translateY(" + row.start + "px)" }}>
          <button {...artifactDrag(item)} className="chat-artifacts__open" type="button" title={item.path} onClick={() => select(item)}>
            <Thumbnail item={item} />
            <span className="chat-artifacts__name">{item.name}
              <small>{item.category} · {new Date(item.createdAt).toLocaleString()} {item.path !== item.name && item.path}</small>
            </span>
          </button>
          <DownloadButton item={item} />
        </div>;
      })}
    </div>
  </div>;
}

type SummarySection = "artifacts" | "subagents" | "sources";

const subagentStatusLabels = {
  running: "执行中",
  completed: "已完成",
  failed: "失败",
  interrupted: "已中断",
} as const;

type SummarySubagentItem = {
  id: string;
  callId: string;
  message: SummaryRecord;
  title: string;
  objective: string;
  mode?: "fork" | "isolated";
  status: keyof typeof subagentStatusLabels;
  createdAt: string;
};

type SummarySourceItem = {
  url: string;
  title: string;
  snippet: string;
};

function collectSubagents(messages: readonly SummaryRecord[]): SummarySubagentItem[] {
  const items: SummarySubagentItem[] = [];
  const titles = new Set<string>();
  const repeated = new Set<string>();
  for (const message of messages) {
    for (const call of [...message.toolCalls].reverse()) {
      const assignment = delegationAssignment(call);
      if (!assignment) continue;
      if (titles.has(assignment.title)) repeated.add(assignment.title);
      titles.add(assignment.title);
      items.push({ ...assignment, id: `${message.id}:${call.id}`, callId: call.id, message, status: call.status, createdAt: message.createdAt });
    }
  }
  return items.map(item => repeated.has(item.title)
    ? { ...item, title: item.title + " · " + item.callId.slice("subagent:".length, "subagent:".length + 8) }
    : item);
}

function sourceHostLabel(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./u, "");
  } catch {
    return url;
  }
}

function collectWebSources(messages: readonly SummaryRecord[]): SummarySourceItem[] {
  const seen = new Map<string, SummarySourceItem>();
  for (const message of messages) {
    for (const row of message.sources) {
      if (!row.url || seen.has(row.url)) continue;
      seen.set(row.url, {
        url: row.url,
        title: row.title || sourceHostLabel(row.url),
        snippet: row.snippet || "",
      });
    }
  }
  return [...seen.values()];
}

function SummaryTabs({
  value,
  onChange,
  hasArtifacts,
  hasSubagents,
  hasSources,
}: {
  value: SummarySection;
  onChange: (next: SummarySection) => void;
  hasArtifacts: boolean;
  hasSubagents: boolean;
  hasSources: boolean;
}) {
  return (
    <ToggleGroup className="chat-artifacts__tabs" type="single" aria-label="摘要分类" value={value}
      onValueChange={next => { if (next === "artifacts" || next === "subagents" || next === "sources") onChange(next); }}>
      {hasArtifacts && <ToggleGroupItem value="artifacts">产物</ToggleGroupItem>}
      {hasSubagents && <ToggleGroupItem value="subagents">子智能体</ToggleGroupItem>}
      {hasSources && <ToggleGroupItem value="sources">网页来源</ToggleGroupItem>}
    </ToggleGroup>
  );
}

export default function ChatArtifacts({ pages, pending, failed, retry, messages, onOpenItem }: {
  pages: Awaited<ReturnType<typeof artifactPage>>[] | undefined;
  pending: boolean;
  failed: boolean;
  retry: () => void;
  messages: readonly AiChatMessage[];
  onOpenItem: (target: SummaryTarget) => void;
}) {
  const [section, setSection] = useState<SummarySection>("artifacts");
  const [search, setSearch] = useState("");
  const [type, setType] = useState("全部");
  const items = useMemo(() => pages?.flatMap(page => page.items) ?? [], [pages]);
  const records = useMemo(() => {
    // The visible history can overlap the background scan and carries live tool updates.
    const visible = new Set(messages.map(message => message.id));
    const history = pages?.flatMap(page => page.records.filter(row => !visible.has(row.id))) ?? [];
    return [...summaryRecords([...messages].reverse()), ...history];
  }, [messages, pages]);
  const subagents = useMemo(() => collectSubagents(records), [records]);
  const sources = useMemo(() => collectWebSources(records), [records]);
  usePrefetchSourceIcons(useMemo(() => sources.map(item => item.url), [sources]));
  const hasArtifacts = items.length > 0 || pending || failed || !!pages?.some(page => page.failed);
  const availableSections = useMemo<SummarySection[]>(() => {
    const next: SummarySection[] = [];
    if (hasArtifacts) next.push("artifacts");
    if (subagents.length > 0) next.push("subagents");
    if (sources.length > 0) next.push("sources");
    return next;
  }, [hasArtifacts, subagents.length, sources.length]);
  const activeSection: SummarySection | null = availableSections.includes(section)
    ? section
    : availableSections[0] ?? null;
  const runs = useSubagentRuns(records[0]?.conversationId ?? "",
    activeSection === "subagents" && subagents.some(item => item.mode));
  const types = ["全部", ...artifactTypes.filter(category => items.some(item => item.category === category))];
  const active = types.includes(type) ? type : "全部";
  const term = search.trim().toLowerCase();
  const filtered = items.filter(item => (active === "全部" || item.category === active) && item.path.toLowerCase().includes(term));
  if (!activeSection) return <p role="status">当前会话暂无产物、子智能体或网页来源</p>;
  return <>
    <SummaryTabs
      value={activeSection}
      onChange={setSection}
      hasArtifacts={hasArtifacts}
      hasSubagents={subagents.length > 0}
      hasSources={sources.length > 0}
    />
    {activeSection === "artifacts" ? (
      <>
        <SearchField
          type="search"
          autoFocus
          placeholder="搜索产物名称或路径"
          aria-label="搜索产物"
          value={search}
          onValueChange={setSearch}
        />
        <ToggleGroup type="single" aria-label="产物类型" value={active} onValueChange={value => value && setType(value)}>
          {types.map(value => <ToggleGroupItem key={value} value={value}>{value}</ToggleGroupItem>)}
        </ToggleGroup>
        {filtered.length > 0 && <ArtifactList key={active + ":" + term} items={filtered} select={item => onOpenItem({ kind: "artifact", title: item.name, item })} />}
        {pending ? <span role="status">正在加载会话产物…</span>
          : failed || pages?.some(page => page.failed) ? <div role="alert">
            部分产物加载失败 <button className="button button--quiet" type="button" onClick={retry}>重试</button>
          </div> : !filtered.length && <p role="status">未找到匹配的产物</p>}
      </>
    ) : activeSection === "subagents" ? (
      <div className="chat-artifacts__list" role="list" aria-label="子智能体列表">
        {runs.isError && <p role="alert">无法获取最新状态，显示上次调用记录。</p>}
        {subagents.map(item => {
          const latest = runs.data?.get(item.callId)?.at(-1);
          const state = latest ? `第 ${latest.ordinal} 轮 · ${branchStates[latest.state]}`
            : item.mode && item.status === "completed" ? "已创建" : subagentStatusLabels[item.status];
          return <div className="chat-artifacts__row" key={item.id} role="listitem">
            <button type="button" className="chat-artifacts__open" title={stripUserSkillPrefix(item.objective)}
              onClick={() => {
                const rounds = runs.data?.get(item.callId);
                const otherCalls = new Set(rounds?.map(run => run.parentCallId));
                otherCalls.delete(item.callId);
                const receipts = otherCalls.size ? records.flatMap(record => record.conversationId === item.message.conversationId
                  ? record.toolCalls.filter(call => call.parentCallId && otherCalls.has(call.parentCallId)) : []) : [];
                onOpenItem({ kind: "subagent", message: item.message, callId: item.callId, title: item.title, receipts });
              }}>
              <span className="chat-artifacts__thumbnail" aria-hidden="true">
                <SubagentAvatar id={item.callId} size={22} className="chat-artifacts__avatar" />
              </span>
              <span className="chat-artifacts__name">
                {stripUserSkillPrefix(item.title)} · {stripUserSkillPrefix(item.objective)}
                <small>{state} · {new Date(item.createdAt).toLocaleString()}</small>
              </span>
            </button>
          </div>;
        })}
      </div>
    ) : (
      <WebSourceList sources={sources} onOpen={url => onOpenItem({ kind: "browser", url })} />
    )}
  </>;
}
