import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowUp, ChevronLeft, ChevronRight, CodeXml, CornerDownLeft, Download, Ellipsis, Eye, FileBox, Files,
  FileText, Folder, FolderOpen, LocateFixed, Paperclip, RefreshCw, Trash2,
} from "lucide-react";
import { Dialog, Toolbar } from "radix-ui";
import { lazy, Suspense, useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { toast } from "sonner";

import { FileContentPreview } from "../../../components/editors/FileContentPreview";
import {
  ConfirmDialog, CopyButton, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
} from "../../../components/ui";
import { DialogCloseButton } from "../../../components/ui/DialogCloseButton";
import * as Tabs from "../../../components/ui/ResponsiveTabs";
import { SearchField } from "../../../components/ui/SearchField";
import type { TeamFile, TeamRoom } from "../../../lib/ipc/bindings";
import { AppCommandError, errorMessage } from "../../local-terminal/ipc";
import { useChatFileSelection, useChatOwner } from "../chat-view";
import type { TeamState } from "./team-api";
import {
  checkTeamFile, downloadTeamFile, projectFilePage, startTeamFileDrag, teamFileBelongsTo, teamFileBlob, teamFileRequest, teamFileText,
  type ProjectCursor, type ProjectItem,
} from "./team-files";
import "./team-files.css";

const VscodeFileIcon = lazy(() => import("../../../components/file-icons")
  .then(module => ({ default: module.VscodeFileIcon })));
const CodeViewer = lazy(() => import("../../../components/editors/TextCodeEditor")
  .then(module => ({ default: module.TextCodeEditor })));
const labels = { all: "全部", artifact: "群组产物", upload: "用户上传", project: "项目文件" };
type Source = keyof typeof labels;
const sources: Source[] = ["all", "artifact", "upload", "project"];
const ignore = () => {};
const failure = (error: unknown) => { toast.error(errorMessage(error)); };
const descriptor = (file: TeamFile) => [labels[file.source], "v" + file.version, file.relativePath].join(" · ");
const modelInput = {
  text: "已解析为文本，可作为模型输入",
  image: "图片原件需由支持视觉输入的模型读取",
  file: "文件原件需由支持文件输入的模型读取",
  unavailable: "文件内容不会发送给模型",
} satisfies Record<TeamFile["modelInput"], string>;
const dateLabel = new Intl.DateTimeFormat("zh-CN", {
  month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit",
});
function details(file: TeamFile, owners: Map<string, string>) {
  const owner = file.source === "upload" ? "我" : owners.get(file.id) ?? labels[file.source];
  const when = Date.parse(file.createdAt);
  const size = file.size < 1024 ? file.size + " B" : Math.ceil(file.size / 1024).toLocaleString() + " KB";
  return [owner, Number.isFinite(when) && dateLabel.format(when), size, "v" + file.version].filter(Boolean).join(" · ");
}

export function TeamAttachmentMenu({ onUpload, onPick, disabled = false }: {
  onUpload: (files: File[]) => void;
  onPick: (source: Source) => void;
  disabled?: boolean;
}) {
  const file = useRef<HTMLInputElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const open = useChatFileSelection();
  const select = (event: ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(event.currentTarget.files ?? []);
    event.currentTarget.value = "";
    if (files.length && !disabled) onUpload(files);
  };
  return <>
    <input hidden ref={file} type="file" multiple disabled={disabled} onChange={select} />
    <input hidden ref={folder} type="file" multiple {...{ webkitdirectory: "" }} disabled={disabled} onChange={select} />
    <DropdownMenu>
      <DropdownMenuTrigger asChild disabled={disabled}>
        <button type="button" className="icon-button" aria-label="添加附件" title="添加附件">
          <Paperclip size={17} />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" side="top">
        <DropdownMenuItem onSelect={() => open(file.current)}><FileText />本地文件</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => open(folder.current)}><Folder />本地文件夹</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onPick("artifact")}><FileBox />群组产物</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onPick("all")}><Files />群组文件</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onPick("project")}><FolderOpen />项目文件</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  </>;
}

type MediaProps = { file: TeamFile; kind: "image" | "pdf" | "audio" | "video" };

function FileMedia({ file, kind }: MediaProps) {
  const root = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (!root.current || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(([entry]) => setVisible(!!entry?.isIntersecting));
    observer.observe(root.current);
    return () => observer.disconnect();
  }, []);
  return <span className="team-file-media" ref={root}>
    {visible && <VisibleMedia key={file.id} file={file} kind={kind} />}
  </span>;
}

function VisibleMedia({ file, kind }: MediaProps) {
  const [url, setUrl] = useState<{ blob: Blob; src: string }>();
  const { data, error } = useQuery({
    queryKey: ["team-file-media", file.roomId, file.generation, file.id],
    queryFn: ({ signal }) => teamFileBlob({ id: file.roomId, generation: file.generation, projectId: file.projectId }, file, signal),
    gcTime: 0,
    retry: false,
    staleTime: Infinity,
  });
  useEffect(() => {
    if (!data) return;
    const src = URL.createObjectURL(data);
    setUrl({ blob: data, src });
    return () => URL.revokeObjectURL(src);
  }, [data]);
  return error ? <span role="status">{errorMessage(error)}</span> : url && url.blob === data
      ? <FileContentPreview kind={kind} name={file.name} dataUrl={url.src} />
      : <FileBox size={23} />;
}

function FileButton({ file, onPreview, compact, metadata, toolbar = false }: {
  file: TeamFile; onPreview: () => void; compact: boolean; metadata?: string; toolbar?: boolean;
}) {
  const image = file.preview === "image";
  const Button = toolbar ? Toolbar.Button : "button";
  return <Button type="button" className="team-file-open team-row" draggable
    onDragStart={event => startTeamFileDrag(event.dataTransfer, file)}
    onClick={onPreview} title={[descriptor(file), modelInput[file.modelInput], file.reason].filter(Boolean).join("\n")}
    aria-label={"预览 " + file.name}>
    {image ? <FileMedia kind="image" file={file} /> : <Suspense fallback={<FileBox size={metadata ? 23 : compact ? 17 : 22} />}>
      <VscodeFileIcon name={file.name} isDirectory={false} size={metadata ? 23 : compact ? 17 : 22} />
    </Suspense>}
    {(!image || compact || metadata) && <span className="team-grow">
      <span className="team-ellipsis">{file.name}</span>
      {metadata && <small className="team-ellipsis">{metadata}</small>}
    </span>}
  </Button>;
}

function FileActions({ room, file }: { room: TeamRoom; file: TeamFile }) {
  const [saving, setSaving] = useState(false);
  const copying = useRef<AbortController | null>(null);
  const valid = teamFileBelongsTo(room, file);
  useEffect(() => () => copying.current?.abort(), [room.id, room.generation, room.projectId, file.id]);
  return <>
    {file.preview === "text" && <Toolbar.Button asChild disabled={!valid}>
      <CopyButton iconOnly idleLabel="复制正文" title="复制正文"
        text={() => {
          copying.current = new AbortController();
          return teamFileText(room, file, copying.current.signal);
        }}
        onCopyError={error => {
          if (error.name !== "AbortError") toast.error("复制正文失败", { description: errorMessage(error) });
        }} />
    </Toolbar.Button>}
    <Toolbar.Button type="button" className="icon-button" aria-label="下载" title="下载" disabled={!valid || saving}
      onClick={() => {
        setSaving(true);
        void downloadTeamFile(room, file).catch(failure).finally(() => setSaving(false));
      }}><Download size={16} /></Toolbar.Button>
  </>;
}

export function TeamFileCard({ room, file, onPreview, onInsert, compact = false }: {
  room: TeamRoom; file: TeamFile; onPreview: () => void; onInsert?: () => void; compact?: boolean;
}) {
  return <Toolbar.Root aria-label={file.name} className="team-file-card" data-compact={compact} data-image={file.preview === "image"}>
    <FileButton toolbar file={file} onPreview={onPreview} compact={compact} />
    {file.source === "artifact" && !compact && <FileActions room={room} file={file} />}
    {onInsert && <Toolbar.Button type="button" className="icon-button team-file-insert" aria-label="放入对话框" title="放入对话框"
      onClick={onInsert}><CornerDownLeft size={15} /></Toolbar.Button>}
  </Toolbar.Root>;
}

function MediaPreview({ room, file, kind }: MediaProps & { room: TeamRoom }) {
  const grant = useQuery({
    queryKey: ["team-file-preview-grant", room.id, room.generation, file.id],
    queryFn: async () => { await checkTeamFile(room, file); return true; },
    refetchOnMount: "always",
    gcTime: 0,
    retry: false,
  });
  if (grant.error) return <p role="alert">{errorMessage(grant.error)}</p>;
  if (grant.isFetching || !grant.data) return <p role="status">正在读取文件…</p>;
  return <FileMedia file={file} kind={kind} />;
}

type MarkupRenderer = typeof import("../../../components/editors/FileMarkupPreview").FileMarkupPreview;

function TextContents({ room, file, renderer: Render, loading }: {
  room: TeamRoom; file: TeamFile; renderer: MarkupRenderer | undefined; loading: boolean;
}) {
  const { data, error, isFetching } = useQuery({
    queryKey: ["team-file-text", room.id, room.generation, file.id],
    queryFn: () => teamFileRequest(room, { kind: "preview", fileId: file.id }),
    refetchOnMount: "always",
    gcTime: 0,
    retry: false,
  });
  if (error) return <p role="alert">{errorMessage(error)}</p>;
  if (isFetching || !data || loading) return <p role="status">正在读取文件…</p>;
  if (data.kind !== "preview" || data.text === null) {
    return <p role="status">{(data.kind === "preview" && data.reason) || "无法预览此文件，可另存原件"}</p>;
  }
  if (Render) return <Render name={file.name} content={data.text} />;
  return <Suspense fallback={<p role="status">正在打开源文件…</p>}>
    <CodeViewer key={file.id} ariaLabel={file.name} fileName={file.name} initialValue={data.text}
      readOnly appearance="document" onChange={ignore} onSave={ignore} />
  </Suspense>;
}

export function TeamFilePreview({ room, file, onClose }: { room: TeamRoom; file: TeamFile; onClose: () => void }) {
  const [source, setSource] = useState(false);
  useChatOwner(true);
  const mode = source ? "预览" : "查看源代码";
  const media = file.preview === "image" ? "image" : file.modelInput === "file" && file.mimeType === "application/pdf"
    ? "pdf" : file.preview === "audio" || file.preview === "video" ? file.preview : null;
  const valid = teamFileBelongsTo(room, file);
  const markup = useQuery({
    queryKey: ["team-file-markup"],
    queryFn: () => import("../../../components/editors/FileMarkupPreview"),
    enabled: valid && file.preview === "text",
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  const renderer = valid && file.preview === "text" && markup.data?.supportsMarkup(file.name)
    ? markup.data.FileMarkupPreview : undefined;
  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay team-editor-overlay" />
      <Dialog.Content className="dialog-content ai-chat-dialog team-file-preview" aria-describedby={undefined}>
        <div className="dialog-heading">
          <Dialog.Title className="team-grow team-ellipsis" title={valid ? file.relativePath : undefined}>
            {valid ? file.name : "文件不可用"}
          </Dialog.Title>
          <Toolbar.Root aria-label="文件操作" className="team-row">
            {renderer &&
              <Toolbar.Button type="button" className="icon-button" aria-label={mode} title={mode} onClick={() => setSource(!source)}>
                {source ? <Eye size={16} /> : <CodeXml size={16} />}
              </Toolbar.Button>}
            <FileActions room={room} file={file} />
            <Toolbar.Button asChild><DialogCloseButton aria-label="关闭" /></Toolbar.Button>
          </Toolbar.Root>
        </div>
        {valid && <div className="team-file-info">
          <span>{descriptor(file)} · {file.size.toLocaleString()} B</span>
          <span>{media && file.reason ? file.reason : modelInput[file.modelInput]}</span>
        </div>}
        <div className="team-file-body team-scroll">
          {!valid ? <p role="alert">当前群组无法使用此版本</p> : media ? <MediaPreview room={room} kind={media} file={file} />
            : file.preview === "text" && markup.error ? <p role="alert">无法载入预览组件，请重新打开文件</p>
            : <TextContents room={room} file={file} renderer={source ? undefined : renderer} loading={markup.isLoading} />}
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

type PickerProps = {
  room: TeamRoom;
  data: TeamState;
  onPreview: (file: TeamFile) => void;
  onInsert: (file: TeamFile) => void;
  onLocate: (file: TeamFile) => void;
  onClose: () => void;
  initialSource?: Source;
  locate?: TeamFile | undefined;
};

function Origin({ room, file, onFolder, onCurrent, pending }: {
  room: TeamRoom; file: TeamFile; onFolder: () => void; onCurrent: () => void; pending: boolean;
}) {
  const grant = useQuery({
    queryKey: ["team-file-location", room.id, room.generation, file.id],
    queryFn: async () => { await checkTeamFile(room, file); return true; },
    refetchOnMount: "always",
    gcTime: 0,
    retry: false,
  });
  const changed = grant.error instanceof AppCommandError && grant.error.detail.code === "ai.team_file_changed";
  return <div className="team-file-origin">
    <span className="team-row"><LocateFixed size={15} />{labels[file.source]} · v{file.version}</span>
    <span className="team-file-path team-scroll">{file.relativePath}</span>
    {grant.error && <small role="alert">{errorMessage(grant.error)}</small>}
    {grant.isFetching && <small role="status">正在检查文件版本…</small>}
    {file.source === "project" && <div className="team-row">
      <button type="button" className="team-link team-row" disabled={pending}
        onClick={onFolder}><FolderOpen size={15} />打开所在目录</button>
      {changed && <button type="button" className="team-link team-row" disabled={pending}
        onClick={onCurrent}><CornerDownLeft size={15} />引用当前版本</button>}
    </div>}
  </div>;
}

function PickerContents({ room, data, onInsert, onPreview, onClose, onLocate, locate, initialSource = "all" }: PickerProps) {
  const [locating, setLocating] = useState(!!locate);
  const files = useMemo(() => data.files.filter(file => teamFileBelongsTo(room, file)),
    [data.files, room.id, room.generation, room.projectId]);
  const target = locating && locate && teamFileBelongsTo(room, locate)
    ? files.find(file => file.id === locate.id) : undefined;
  const [source, setSource] = useState<Source>(target?.source ?? initialSource);
  const [browsing, setBrowsing] = useState(!locate && initialSource === "project" && !!room.projectId);
  const [seek, setSeek] = useState<string>();
  const [path, setPath] = useState<string[]>([]);
  const [pages, setPages] = useState<ProjectCursor[]>([]);
  const openDirectory = (next: string[], name?: string) => {
    setLocating(false);
    setPath(next);
    setPages([]);
    setSeek(name);
    setBrowsing(true);
  };
  const [search, setSearch] = useState("");
  const [remove, setRemove] = useState<TeamFile>();
  const [working, setWorking] = useState(false);
  const mounted = useRef(false);
  const scroll = useRef<HTMLDivElement>(null);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useChatOwner(working);
  const term = search.trim().toLowerCase();
  const owners = useMemo(() => {
    const map = new Map<string, string>();
    for (const message of data.messages) {
      if (message.roomId !== room.id || message.generation !== room.generation || !message.author) continue;
      const { name, position } = message.author;
      const label = [position.trim(), room.showNames && name].filter(Boolean).join(" ");
      for (const id of message.fileIds) if (label && !map.has(id)) map.set(id, label);
    }
    return map;
  }, [data.messages, room.id, room.generation, room.showNames]);
  const cursor = pages.at(-1) ?? { path: term ? [] : path, after: null, next: null };
  const project = useQuery({
    queryKey: ["team-project-list", room.id, room.generation, room.projectId, path, term, pages.length, cursor.path, cursor.after, seek],
    queryFn: ({ signal }) => {
      if (!room.projectId) throw new Error("群组尚未绑定项目");
      return projectFilePage(room, cursor, term, signal, pages.length ? undefined : seek);
    },
    gcTime: 0,
    enabled: browsing,
    retry: false,
  });
  const nextPage = project.data?.next;
  const activePages = project.data?.traversed.length ? [...pages, ...project.data.traversed] : pages;
  const rows: (TeamFile | ProjectItem)[] = browsing ? project.data?.items ?? [] : files.filter(file =>
    (!locating || (target && file.source === target.source && file.relativePath === target.relativePath))
    && (source === "all" || source === file.source)
    && (!term || descriptor(file).toLowerCase().includes(term)),
  ).reverse();
  const list = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 60, overscan: 3,
    getItemKey: index => {
      const item = rows[index];
      return !item ? index : "id" in item ? item.id : item.path.join("/");
    },
  });
  const selected = rows.findIndex(row => "id" in row ? target?.id === row.id : row.path.at(-1) === seek);
  useEffect(() => {
    if (selected >= 0) list.scrollToIndex(selected, { align: "center" });
    else if (scroll.current) scroll.current.scrollTop = 0;
  }, [browsing, source, path, term, pages.length, selected, list]);
  const perform = async (action: () => Promise<void>) => {
    if (working) return;
    setWorking(true);
    try { await action(); } catch (error) { failure(error); }
    finally { if (mounted.current) setWorking(false); }
  };
  const insertProject = (item: ProjectItem) => perform(async () => {
    const relativePath = item.path.join("/");
    const receipt = await teamFileRequest(room, { kind: "project", relativePath });
    if (receipt.kind !== "file" || !teamFileBelongsTo(room, receipt.file)
      || receipt.file.source !== "project" || receipt.file.relativePath !== relativePath) {
      throw new Error("未取得当前项目的文件版本");
    }
    if (mounted.current) onInsert(receipt.file);
  });
  return <section className="team-file-picker" aria-label="群组文件" onKeyDown={event => {
    if (event.key === "Escape" && !event.defaultPrevented && !remove && event.currentTarget.contains(event.target as Node)) {
      event.stopPropagation();
      onClose();
    }
  }}>
    <header className="team-row">
      <SearchField value={search} onValueChange={value => { setSearch(value); setPages([]); setSeek(undefined); }} aria-label="搜索文件" placeholder="搜索文件" />
    </header>
    <Tabs.Root value={source} onValueChange={value => {
      const next = sources.find(candidate => candidate === value);
      if (next) { setSource(next); setLocating(false); setBrowsing(false); setPages([]); setSeek(undefined); }
    }}>
      <Tabs.List aria-label="文件来源">
        {sources.map(key => <Tabs.Trigger key={key} value={key}>{labels[key]}</Tabs.Trigger>)}
      </Tabs.List>
    </Tabs.Root>
    {locating && <div className="team-file-context">
      <button className="team-link team-row" type="button" onClick={() => setLocating(false)}>
        <ChevronLeft size={15} />返回文件列表
      </button>
      {target ? <Origin room={room} file={target} pending={working}
        onFolder={() => { setSearch(""); openDirectory(target.relativePath.split("/").slice(0, -1), target.name); }}
        onCurrent={() => { void insertProject({ path: target.relativePath.split("/"), kind: "file" }); }} />
        : <small role="alert">原版本已移除或当前无权查看</small>}
    </div>}
    {!locating && source === "project" && room.projectId && <div className="team-row team-file-location">
      {browsing && <>
        <button className="icon-button" type="button" disabled={!path.length || !!term}
          onClick={() => openDirectory(path.slice(0, -1))} title="上一级" aria-label="上一级"><ArrowUp size={15} /></button>
        <span className="team-grow team-ellipsis" title={path.join("/")}>
          {term ? "项目搜索" : path.join("/") || "项目根目录"}
        </span>
        <button className="icon-button" type="button" title="刷新" aria-label="刷新项目文件"
          disabled={project.isFetching} onClick={() => { if (pages.length || seek) { setPages([]); setSeek(undefined); } else void project.refetch(); }}><RefreshCw size={15} /></button>
      </>}
      <button type="button" className="team-link team-row" disabled={working} onClick={() => { setBrowsing(!browsing); setPages([]); setSeek(undefined); }}>
        <FolderOpen size={15} />{browsing ? "已引用" : "浏览项目文件"}
      </button>
    </div>}
    {browsing && !!project.data?.skipped && <small role="status">跳过 {project.data.skipped} 个不可读项</small>}
    <div ref={scroll} className="team-scroll" aria-busy={working || (browsing && project.isFetching)}>
      {browsing && project.isPending ? <p className="team-empty" role="status">正在读取项目文件…</p>
        : browsing && project.error ? <p role="alert" className="team-empty">{errorMessage(project.error)}</p>
        : locating && !target ? null : !rows.length ? <p role="status" className="team-empty">
          {source === "project" && !room.projectId ? "群组尚未绑定项目" : term ? "未找到匹配的文件" : "暂无文件"}
        </p> : <div className="team-file-items" style={{ height: list.getTotalSize() }}>
          {list.getVirtualItems().map(row => {
            const item = rows[row.index];
            if (!item) return null;
            return <div key={row.key} data-index={row.index} ref={list.measureElement} className="team-file-item team-row" data-located={row.index === selected}
              style={{ transform: "translateY(" + row.start + "px)" }}>
              {"id" in item ? <>
                <FileButton file={item} compact={false} metadata={details(item, owners)} onPreview={() => onPreview(item)} />
                <button className="icon-button" type="button" aria-label="放入对话框" title="放入对话框"
                  disabled={working} onClick={() => onInsert(item)}><CornerDownLeft size={15} /></button>
                <button className="icon-button" type="button" aria-label="下载文件" title="下载文件"
                  disabled={working} onClick={() => { void perform(() => downloadTeamFile(room, item)); }}>
                  <Download size={15} />
                </button>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <button className="icon-button" type="button" disabled={working} aria-label="更多文件操作" title="更多">
                      <Ellipsis size={16} />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem onSelect={() => onLocate(item)}><LocateFixed />定位来源</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setRemove(item)}><Trash2 />移除群文件</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </> : <button type="button" className="team-row team-file-project" title={item.path.join("/")}
                disabled={item.kind === "unavailable" || working} onClick={() => {
                  if (item.kind === "directory") openDirectory(item.path);
                  else if (item.kind === "file") void insertProject(item);
                }}>
                <Suspense fallback={<FileBox size={22} />}>
                  <VscodeFileIcon name={item.path.at(-1) ?? ""} isDirectory={item.kind === "directory"} size={22} />
                </Suspense>
                <span className="team-grow team-ellipsis">{term ? item.path.join("/") : item.path.at(-1)}</span>
                {item.kind === "file" && <CornerDownLeft size={15} aria-label="放入对话框" />}
                {item.kind === "unavailable" && <small>不可用</small>}
              </button>}
            </div>;
          })}
        </div>}
    </div>
    {browsing && (!!activePages.length || nextPage) && <nav className="team-row team-file-pages" aria-label="项目文件分页">
      <button type="button" className="icon-button" title="上一页" aria-label="上一页" disabled={!activePages.length || working}
        onClick={() => { setSeek(undefined); setPages(activePages.slice(0, -1)); }}><ChevronLeft size={16} /></button>
      <small aria-live="polite">第 {activePages.length + 1} 页</small>
      <button type="button" className="icon-button" title="下一页" aria-label="下一页" disabled={!nextPage || working}
        onClick={() => { if (nextPage) { setSeek(undefined); setPages([...activePages, nextPage]); } }}><ChevronRight size={16} /></button>
    </nav>}
    {remove && <ConfirmDialog open title="移除这个群文件版本？" confirmLabel="移除"
      description={descriptor(remove) + " 将从群组中移除，使用它的任务会停止。原始文件保留。"} pending={working}
      onOpenChange={open => { if (!open) setRemove(undefined); }}
      onConfirm={() => perform(async () => {
        await teamFileRequest(room, { kind: "remove", fileId: remove.id });
        if (mounted.current) setRemove(undefined);
      })} />}
  </section>;
}

export function TeamFilePicker(props: PickerProps) {
  return <PickerContents key={JSON.stringify([props.room.id, props.room.generation, props.room.projectId, props.initialSource, props.locate?.id])} {...props} />;
}
