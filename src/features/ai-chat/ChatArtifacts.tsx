import { artifactDrag } from "./chat-drop-files";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowLeft, Download, File, FileArchive, FileText, Film, Image, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { ToggleGroup, ToggleGroupItem } from "../../components/ui/ToggleGroup";
import { errorMessage } from "../local-terminal/ipc";
import { artifactPage, artifactPreview, artifactTypes, downloadArtifact, type ChatArtifact } from "./chat-artifacts";
import { previewContent } from "./ReplyFilePreview";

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

function Detail({ item, back }: { item: ChatArtifact; back: () => void }) {
  const preview = useArtifactPreview(item);
  return <>
    <div className="chat-artifacts__row">
      <button className="icon-button" type="button" aria-label="返回产物列表" onClick={back}><ArrowLeft size={16} /></button>
      <span {...artifactDrag(item)} className="chat-artifacts__name" title={item.path}>{item.name}</span>
      <DownloadButton item={item} />
    </div>
    <div className="ai-chat-agent-diff__preview">
      {preview.isPending ? <span role="status">正在加载预览…</span>
        : preview.isError ? <span role="alert">{errorMessage(preview.error)}</span>
        : !preview.data || preview.data.kind === "unsupported" || preview.data.mimeType === "text/x-hex"
          ? <p>此文件暂不支持预览，可下载后查看。</p>
          : previewContent(preview.data, item.name, preview.dataUpdatedAt)}
    </div>
  </>;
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

export default function ChatArtifacts({ conversationId, pageSize, revision }: {
  conversationId: string; pageSize: number; revision: string;
}) {
  const [search, setSearch] = useState("");
  const [type, setType] = useState("全部");
  const [selected, setSelected] = useState<ChatArtifact>();
  const { data, hasNextPage, fetchNextPage, isFetching, error, refetch } = useInfiniteQuery({
    queryKey: ["chat-artifacts", conversationId, revision], initialPageParam: null as number | null,
    queryFn: ({ pageParam, signal }) => artifactPage(conversationId, pageSize, pageParam, signal),
    getNextPageParam: page => page.next, gcTime: 0, retry: false, refetchOnWindowFocus: false,
  });
  useEffect(() => {
    if (hasNextPage && !isFetching && !error) void fetchNextPage();
  }, [hasNextPage, isFetching, error, fetchNextPage, data]);
  const items = useMemo(() => data?.pages.flatMap(page => page.items) ?? [], [data]);
  const types = ["全部", ...artifactTypes.filter(category => items.some(item => item.category === category))];
  const active = types.includes(type) ? type : "全部";
  const term = search.trim().toLowerCase();
  const filtered = items.filter(item => (active === "全部" || item.category === active) && item.path.toLowerCase().includes(term));
  if (selected) return <Detail item={selected} back={() => setSelected(undefined)} />;
  return <>
    <label className="search-field">
      <Search size={15} aria-hidden="true" />
      <input type="search" autoFocus placeholder="搜索产物名称或路径" aria-label="搜索产物" value={search}
        onChange={event => setSearch(event.target.value)} />
    </label>
    <ToggleGroup type="single" aria-label="产物类型" value={active} onValueChange={value => value && setType(value)}>
      {types.map(value => <ToggleGroupItem key={value} value={value}>{value}</ToggleGroupItem>)}
    </ToggleGroup>
    {filtered.length > 0 && <ArtifactList key={active + ":" + term} items={filtered} select={setSelected} />}
    {isFetching ? <span role="status">正在加载会话产物…</span>
      : error || data?.pages.some(page => page.failed) ? <div role="alert">
        部分产物加载失败 <button className="button button--quiet" type="button" onClick={() => void refetch()}>重试</button>
      </div> : !filtered.length && <p role="status">{items.length ? "未找到匹配的产物" : "当前会话暂无产物"}</p>}
  </>;
}
