import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { documentListOptions, documentQueueOptions, queueKey } from "./document-queries";
import { useFileSelection } from "./use-file-selection";
import { SearchField } from "../../components/ui/SearchField";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { PageControls } from "../../components/ui/PageControls";
import { readPageMetadata, usePageMetadata, usePageValue, useWorkspaceLease, useWorkspaceTabLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { notificationDocumentParam, notificationKnowledgeBaseParam } from "../../lib/task-completion-navigation";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import Progress from "antd/es/progress";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { Dialog } from "radix-ui";
import { MoreHorizontal, ChevronDown, Download, ChartNoAxesColumn, FileImage, FileSpreadsheet, FileText, Folder, FolderUp, Grid2X2, List, RefreshCw, Tag, Trash2, Upload, X, CircleCheck, CircleX, Clock, LoaderCircle, Ban } from "lucide-react";
import { toast } from "sonner";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger, ConfirmDialog, ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, PathBreadcrumb, PathBreadcrumbs, Table, TableBody, TableCell, TableHead, TableHeader, TableRow, ToggleGroup, ToggleGroupItem, showSaveSuccessToast } from "../../components/ui";
import { commands, type KnowledgeDocument, type MoveKnowledgeDocumentRequest, type MoveKnowledgeDocumentsRequest } from "../../lib/ipc/bindings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { documentStages, documentStatuses, emptyDocumentFilters, documentPageSizes, documentUploadAccept, uploadDocumentExtensions, filterDocuments, folderContents, formatDocumentSize, prepareDocuments, prepareRevision, documentExtension, type DocumentFilters, type PendingDocument } from "./document-model";
import { DocumentUploadDialog } from "./DocumentUploadDialog";
import { DocumentPreviewDrawer } from "./DocumentPreviewDrawer";
import { DocumentTraceDialog } from "./DocumentTraceDialog";
import { DocumentMoveMenu, BulkDocumentMoveMenu } from "./DocumentMoveMenu";
import "./documents.css";

const emptyDocuments: KnowledgeDocument[] = [];
function FileIcon({ type }: { type: string }) { const Icon = type === "image" ? FileImage : ["csv", "json", "xml"].includes(type) ? FileSpreadsheet : FileText; return <Icon size={19} aria-hidden="true" />; }
function Status({ document }: { document: KnowledgeDocument }) {
  const Icon = { waiting: Clock, processing: LoaderCircle, completed: CircleCheck, failed: CircleX, cancelled: Ban }[document.status];
  return <span className={`knowledge-document-status is-${document.status}`} title={document.errorMessage ?? documentStages[document.stage] ?? document.stage}><Icon className={document.status === "processing" ? "is-spinning" : undefined} size={13} aria-hidden="true" />{documentStatuses[document.status]}{document.status === "processing" && documentStages[document.stage] ? ` · ${documentStages[document.stage]}` : ""}</span>;
}
function FilterSelect({ label, value, values, onChange }: { label: string; value: string; values: { value: string; label: string }[]; onChange: (value: string) => void }) {
  return <Select value={value} onValueChange={onChange}><SelectTrigger aria-label={label}><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">全部{label}</SelectItem>{values.map((entry) => <SelectItem key={entry.value} value={entry.value}>{entry.label}</SelectItem>)}</SelectContent></Select>;
}

// Use one slot per field, never one per visited library. Switching bases must
// not apply an old selection, search or document reference to the new base.
function useDocumentValue<T extends string | number | string[] | DocumentFilters | null>(id: string, key: string, initial: T) {
  const saved = readPageMetadata<Record<string, unknown> | null>("/ai/knowledge", "documents", null);
  const restored = saved?.id === id && Object.hasOwn(saved, key) ? saved[key] as T : initial;
  const [record, setRecord] = usePageValue("/ai/knowledge", `documents.${key}`, { id, value: restored });
  const update = useCallback((next: T | ((value: T) => T)) => {
    setRecord(previous => ({
      id,
      value: typeof next === "function" ? next(previous.id === id ? previous.value : initial) : next,
    }));
  }, [id, initial, setRecord]);
  return [record.id === id ? record.value : initial, update] as const;
}

export function KnowledgeDocuments({ id, onPendingChange }: { id: string; onPendingChange: (value: boolean) => void }) {
  const location = useLocation();
  const active = useWorkspaceVisible();
  const statusTargets = useStatusBarTargets("/ai/knowledge");
  const client = useQueryClient();
  const list = documentListOptions(id, active);
  const key = list.queryKey;
  const query = useQuery(list);
  const documents = active ? query.data ?? emptyDocuments : emptyDocuments;
  const queueQuery = useQuery(documentQueueOptions(active));
  const progress = queueQuery.data;
  const completedPercent = progress?.total ? progress.completed / progress.total * 100 : 0;
  const failedPercent = progress?.total ? progress.failed / progress.total * 100 : 0;
  const [filters, setFilters] = useDocumentValue(id, "filters", emptyDocumentFilters);
  const search = useDeferredValue(filters.search);
  const [path, setPath] = useDocumentValue<string>(id, "path", "");
  const [view, setView] = useDocumentValue<string>(id, "view", "table");
  const [page, setPage] = useDocumentValue<number>(id, "page", 0);
  const [pageSize, setPageSize] = useDocumentValue<number>(id, "pageSize", 50);
  const [selected, setSelected] = useDocumentValue<string[]>(id, "selected", []);
  const [traceId, setTraceId] = useDocumentValue<string | null>(id, "traceId", null);
  const [previewId, setPreviewId] = useDocumentValue<string | null>(id, "previewId", null);
  usePageMetadata("/ai/knowledge", "documents", useMemo(() => ({
    id, view, page, pageSize, selected, traceId, previewId,
  }), [id, view, page, pageSize, selected, traceId, previewId]));
  const [handledNotification, setHandledNotification] = usePageValue<string | null>("/ai/knowledge", "documentNotification", null);
  useEffect(() => {
    if (!active || location.pathname !== "/ai/knowledge" || !query.isSuccess || query.isFetching || handledNotification === location.key) return;
    const search = new URLSearchParams(location.search);
    const target = search.get(notificationDocumentParam);
    if (!target || search.get(notificationKnowledgeBaseParam) !== id) return;
    setHandledNotification(location.key);
    if (documents.some(document => document.id === target)) setTraceId(target);
    else toast.info("该文档已删除或无法读取。");
  }, [active, documents, id, location.key, location.pathname, location.search, query.isSuccess, query.isFetching, handledNotification, setHandledNotification, setTraceId]);
  useEffect(() => {
    if (!active || !query.isSuccess || query.isFetching) return;
    const missingTrace = traceId && !documents.some(doc => doc.id === traceId);
    const missingPreview = previewId && !documents.some(doc => doc.id === previewId);
    if (missingTrace) setTraceId(null);
    if (missingPreview) setPreviewId(null);
    if (missingTrace || missingPreview) toast.info("该文档已删除或无法读取。");
  }, [active, documents, query.isSuccess, query.isFetching, traceId, previewId, setTraceId, setPreviewId]);
  const { selecting, selectFiles } = useFileSelection();
  const [uploadFiles, setUploadFiles] = useState<PendingDocument[]>([]);
  const [deleting, setDeleting] = useState<string[]>([]);
  const [tagTargets, setTagTargets] = useState<string[]>([]);
  const [draftTags, setDraftTags] = useState<string[]>([]);
  const [newTag, setNewTag] = useState("");
  const [tagSearch, setTagSearch] = useState("");
  const fileInput = useRef<HTMLInputElement>(null);
  const revisionInput = useRef<HTMLInputElement>(null);
  const revisionTarget = useRef<KnowledgeDocument | null>(null);
  const folderInput = useRef<HTMLInputElement>(null);
  const tags = useMemo(() => [...new Set(documents.flatMap((doc) => doc.tags))].sort(), [documents]);
  const filtered = useMemo(() => filterDocuments(documents, { ...filters, search }), [documents, filters, search]);
  const { folders, files } = useMemo(() => folderContents(filtered, path), [filtered, path]);
  const entries = [...folders.map((folder) => ({ kind: "folder" as const, path: folder })), ...files.map((file) => ({ kind: "file" as const, file }))];
  const pages = Math.max(1, Math.ceil(entries.length / pageSize));
  const safePage = Math.min(page, pages - 1);
  const visible = entries.slice(safePage * pageSize, (safePage + 1) * pageSize);
  const visibleIds = visible.flatMap((entry) => entry.kind === "file" ? [entry.file.id] : []);
  const activeSelected = selected.filter((docId) => documents.some((doc) => doc.id === docId));
  const preview = documents.find((doc) => doc.id === previewId);
  const previewQuery = useQuery({
    queryKey: ["knowledge", "document-preview", id, preview?.id, preview?.updatedAt],
    queryFn: () => commandData(commands.previewKnowledgeDocument({ knowledgeBaseId: id, documentId: preview!.id })),
    enabled: !!preview,
    subscribed: !!preview,
    gcTime: 0,
  });
  const mutation = useMutation({
    mutationFn: async (action: { kind: "delete" | "retry" | "cancel" | "tags"; ids: string[]; tags?: string[] }) => {
      if (action.kind === "tags") return commandData(commands.setKnowledgeDocumentTags({ knowledgeBaseId: id, documentIds: action.ids, tags: action.tags ?? [] }));
      let completed = 0;
      for (const documentId of action.ids) {
        const request = { knowledgeBaseId: id, documentId };
        try {
          await commandData(action.kind === "delete" ? commands.deleteKnowledgeDocument(request) : action.kind === "cancel" ? commands.cancelKnowledgeDocument(request) : commands.retryKnowledgeDocument(request));
          completed++;
        } catch (error) { throw new Error(`已完成 ${completed}/${action.ids.length} 项；${knowledgeErrorMessage(error)}`); }
      }

    },
    onSuccess: (_data, action) => { setDeleting([]); if (action.kind === "delete") { setSelected((ids) => ids.filter((docId) => !action.ids.includes(docId))); if (previewId && action.ids.includes(previewId)) setPreviewId(null); } if (action.kind === "retry") toast.success(`已提交 ${action.ids.length} 份文档重建知识`); if (action.kind === "tags") { setTagTargets([]); showSaveSuccessToast("文档标签已保存"); } },
    onError: (error) => toast.error("文档操作失败", { description: knowledgeErrorMessage(error) }),
    onSettled: () => { void client.invalidateQueries({ queryKey: key }); void client.invalidateQueries({ queryKey: queueKey }); },
  });
  const downloadMutation = useMutation({
    mutationFn: (ids: string[]) => commandData(ids.length === 1 ? commands.downloadKnowledgeDocument({ knowledgeBaseId: id, documentId: ids[0]! }) : commands.downloadKnowledgeDocuments({ knowledgeBaseId: id, documentIds: ids })),
    onSuccess: (saved, ids) => { if (saved) toast.success(ids.length > 1 ? "所选文档已下载为 ZIP" : "文档已下载"); },
    onError: (error) => toast.error("下载失败", { description: knowledgeErrorMessage(error) }),
  });
  const moveMutation = useMutation({
    mutationFn: (action: { kind: "folder"; request: MoveKnowledgeDocumentsRequest } | { kind: "base"; request: MoveKnowledgeDocumentRequest }) => commandData(action.kind === "folder" ? commands.moveKnowledgeDocuments(action.request) : commands.moveKnowledgeDocument(action.request)),
    onSuccess: () => { setSelected([]); setPreviewId(null); showSaveSuccessToast("文档已移动"); },
    onError: (error) => toast.error("移动失败", { description: knowledgeErrorMessage(error) }),
    onSettled: () => { void client.invalidateQueries({ queryKey: ["knowledge", "documents"] }); void client.invalidateQueries({ queryKey: queueKey }); },
  });
  const pending = mutation.isPending || downloadMutation.isPending || moveMutation.isPending;
  useWorkspaceLease("/ai/knowledge", pending, "pending");
  useWorkspaceTabLease("/ai/knowledge", !!uploadFiles.length || !!tagTargets.length || !!deleting.length);
  const initialTags = useRef<readonly string[]>([]);
  useWorkspaceTabDraft("/ai/knowledge", () => tagTargets.length > 0 &&
    (newTag !== "" || draftTags.length !== initialTags.current.length || draftTags.some((value, index) => value !== initialTags.current[index])),
    "文档标签有未保存的修改。", () => setTagTargets([]));
  function move(ids: string[], destination: { targetBaseId: string; folder: string }) {
    if (destination.targetBaseId === id) moveMutation.mutate({ kind: "folder", request: { knowledgeBaseId: id, documentIds: ids, folder: destination.folder } });
    else moveMutation.mutate({ kind: "base", request: { knowledgeBaseId: id, documentId: ids[0]!, targetKnowledgeBaseId: destination.targetBaseId, folder: destination.folder } });
  }
  const selectedDocuments = documents.filter((doc) => activeSelected.includes(doc.id));
  const selectedBusy = selectedDocuments.some((doc) => doc.status === "waiting" || doc.status === "processing");
  const selectionTooLarge = activeSelected.length > 256;

  function updateFilter(field: keyof typeof filters, value: string) { setFilters((previous) => ({ ...previous, [field]: value })); setPage(0); setSelected([]); }
  function navigate(folder: string) { setPath(folder); setPage(0); setSelected([]); }
  function toggle(docId: string) { setSelected((ids) => ids.includes(docId) ? ids.filter((value) => value !== docId) : [...ids, docId]); }
  function editTags(ids: string[]) {
    const values = ids.length === 1 ? documents.find((doc) => doc.id === ids[0])?.tags ?? [] : [];
    initialTags.current = values;
    setTagTargets(ids); setDraftTags(values); setNewTag(""); setTagSearch("");
  }
  function addTag() { const tag = newTag.trim(); if (tag && tag.length <= 40 && draftTags.length < 32) { setDraftTags((previous) => previous.includes(tag) ? previous : [...previous, tag]); setNewTag(""); } }
  function chooseFiles(files: FileList | null) { if (!files?.length) return; try { setUploadFiles(prepareDocuments(files)); } catch (error) { toast.warning("无法上传所选文件", { description: knowledgeErrorMessage(error) }); } }
  function chooseRevision(input: HTMLInputElement) {
    const doc = revisionTarget.current;
    revisionTarget.current = null;
    const file = input.files?.[0];
    input.value = "";
    if (!file || !doc || doc.knowledgeBaseId !== id) return;
    try { setUploadFiles([prepareRevision(file, doc)]); }
    catch (error) { toast.warning("无法更新文档", { description: knowledgeErrorMessage(error) }); }
  }
  function actions(doc: KnowledgeDocument) {
    const busy = doc.status === "waiting" || doc.status === "processing";
    return <div className="knowledge-document-actions">
      <button type="button" className="knowledge-document-action knowledge-document-action--primary" aria-label={`重建知识：${doc.name}`} title={busy ? "请等待处理完成或先取消处理" : "重建知识"} disabled={pending || busy} onClick={() => mutation.mutate({ kind: "retry", ids: [doc.id] })}><span><RefreshCw size={15} aria-hidden="true" /></span></button>
      <button type="button" className="knowledge-document-action" aria-label={`下载：${doc.name}`} title="下载" disabled={pending} onClick={() => downloadMutation.mutate([doc.id])}><span><Download size={15} aria-hidden="true" /></span></button>
      <DropdownMenu><DropdownMenuTrigger type="button" className="knowledge-document-action" aria-label={`更多操作：${doc.name}`} title="更多操作" disabled={pending}><span><MoreHorizontal size={17} aria-hidden="true" /></span></DropdownMenuTrigger><DropdownMenuContent align="end">
      {doc.status === "completed" && <DropdownMenuItem disabled={pending || selecting} onSelect={() => {
        const input = revisionInput.current;
        if (!input) return;
        revisionTarget.current = doc;
        input.accept = "." + documentExtension(doc.relativePath);
        selectFiles(input);
      }}><Upload size={15} />更新文档版本</DropdownMenuItem>}
      <DropdownMenuItem onSelect={() => setTraceId(doc.id)}><ChartNoAxesColumn size={15} />查看 Trace</DropdownMenuItem>
      {busy && <DropdownMenuItem onSelect={() => mutation.mutate({ kind: "cancel", ids: [doc.id] })}><Ban size={15} />取消处理</DropdownMenuItem>}
      <DocumentMoveMenu baseId={id} documents={documents} other={false} disabled={pending || busy} onMove={(destination) => move([doc.id], destination)} />
      <DocumentMoveMenu baseId={id} documents={documents} other disabled={pending || busy} onMove={(destination) => move([doc.id], destination)} />
      <DropdownMenuItem onSelect={() => editTags([doc.id])}><Tag size={15} />编辑标签</DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuItem variant="destructive" disabled={pending} onSelect={() => setDeleting([doc.id])}><Trash2 size={15} aria-hidden="true" />删除文档</DropdownMenuItem>
    </DropdownMenuContent></DropdownMenu></div>;
  }
  const dateInvalid = Boolean(filters.start && filters.end && filters.start > filters.end);
  return <div className="knowledge-documents">
    {(active || selecting) && <>
    {statusTargets && <>{createPortal(<span className="knowledge-document-background-progress" role="status" title={queueQuery.isError ? knowledgeErrorMessage(queueQuery.error) : progress ? `本次运行的全局后台队列：共 ${progress.total} 项 · 等待 ${progress.waiting} · 处理中 ${progress.processing} · 完成 ${progress.completed} · 失败 ${progress.failed} · 已取消 ${progress.cancelled}` : "正在读取后台队列"}><Progress type="circle" size={18} strokeWidth={12} showInfo={false} percent={Math.min(100, completedPercent + failedPercent)} success={{ percent: completedPercent, strokeColor: "var(--success)" }} strokeColor="var(--destructive)" railColor="var(--border-strong)" aria-label={`后台文档总队列：已完成 ${Math.floor(completedPercent)}%，失败 ${progress?.failed ?? 0} 项`} /><span>{progress ? `${Math.floor(completedPercent)}%` : "—"}</span><span className={progress?.failed ? "knowledge-document-queue-failure" : undefined}>失败 {progress?.failed ?? "—"}</span></span>, statusTargets.left)}{createPortal(<ToggleGroup className="knowledge-document-view-switch" type="single" value={view} onValueChange={(value) => { if (value) setView(value); }} aria-label="文档视图"><ToggleGroupItem value="grid" aria-label="卡片视图"><Grid2X2 size={17} aria-hidden="true" /></ToggleGroupItem><ToggleGroupItem value="table" aria-label="表格视图"><List size={17} aria-hidden="true" /></ToggleGroupItem></ToggleGroup>, statusTargets.right)}</>}
    <div className="knowledge-document-toolbar"><SearchField
      aria-label="搜索文档名称"
      placeholder="搜索文档名称…" maxLength={200}
      value={filters.search}
      onValueChange={value => updateFilter("search", value)}
    />


      <input hidden ref={revisionInput} type="file" onChange={(event) => chooseRevision(event.currentTarget)} />
      <input hidden ref={fileInput} type="file" multiple accept={documentUploadAccept} onChange={(event) => { chooseFiles(event.target.files); event.target.value = ""; }} /><input hidden ref={(element) => { folderInput.current = element; element?.setAttribute("webkitdirectory", ""); }} type="file" multiple onChange={(event) => { chooseFiles(event.target.files); event.target.value = ""; }} />
    <div className="knowledge-document-filters"><FilterSelect label="标签" value={filters.tag} values={tags.map((tag) => ({ value: `tag:${tag}`, label: tag }))} onChange={(value) => updateFilter("tag", value)} /><FilterSelect label="类型" value={filters.type} values={uploadDocumentExtensions.map((type) => ({ value: type, label: type }))} onChange={(value) => updateFilter("type", value)} /><FilterSelect label="状态" value={filters.status} values={Object.entries(documentStatuses).map(([value, label]) => ({ value, label }))} onChange={(value) => updateFilter("status", value)} /><div className="knowledge-document-dates"><input type="date" aria-label="更新开始日期" value={filters.start} max={filters.end || undefined} onChange={(event) => updateFilter("start", event.target.value)} /><span>—</span><input type="date" aria-label="更新结束日期" value={filters.end} min={filters.start || undefined} onChange={(event) => updateFilter("end", event.target.value)} /></div><Button className="settings-action" onClick={() => { setFilters(emptyDocumentFilters); setPage(0); }}>重置</Button></div>      <DropdownMenu><DropdownMenuTrigger type="button" className="el-button settings-action settings-action--primary" disabled={query.isError || query.isPending}><span><Upload size={15} aria-hidden="true" />上传<ChevronDown size={14} aria-hidden="true" /></span></DropdownMenuTrigger><DropdownMenuContent align="end"><DropdownMenuItem onSelect={() => selectFiles(fileInput.current)}><Upload size={15} />上传文件</DropdownMenuItem><DropdownMenuItem onSelect={() => selectFiles(folderInput.current)}><FolderUp size={15} />上传文件夹</DropdownMenuItem></DropdownMenuContent></DropdownMenu></div>
    {dateInvalid && <p className="knowledge-error" role="alert">开始日期不能晚于结束日期</p>}
    <PathBreadcrumbs className="knowledge-document-breadcrumb" aria-label="文档路径">
      <PathBreadcrumb><button type="button" onClick={() => navigate("")} aria-current={!path ? "page" : undefined}><Folder size={14} aria-hidden="true" />根目录</button></PathBreadcrumb>
      {path.split("/").filter(Boolean).map((part, index, parts) => <PathBreadcrumb key={index} separator>
        <button type="button" aria-current={index === parts.length - 1 ? "page" : undefined} onClick={() => navigate(parts.slice(0, index + 1).join("/"))}>{part}</button>
      </PathBreadcrumb>)}
    </PathBreadcrumbs>
    <div className="knowledge-document-content">{query.isPending ? <p role="status" className="loading-state knowledge-empty">正在加载文档…</p> : query.isError ? <div className="empty-panel knowledge-empty" role="alert"><p>{knowledgeErrorMessage(query.error)}</p><Button className="settings-action" onClick={() => void query.refetch()}>重新加载</Button></div> : entries.length === 0 ? <div className="empty-panel knowledge-empty"><FileText size={32} aria-hidden="true" /><h3>{documents.length ? "没有符合条件的文档" : "上传文档，开始构建知识库"}</h3><p>{documents.length ? "调整筛选条件或返回根目录。" : "支持文件和文件夹上传，确认解析配置后开始处理。"}</p></div> : view === "table" ? <Table variant="list" className="knowledge-document-table"><TableHeader><TableRow><TableHead><input type="checkbox" aria-label="选择当前页文件" checked={visibleIds.length > 0 && visibleIds.every((docId) => activeSelected.includes(docId))} disabled={!visibleIds.length} onChange={(event) => setSelected((ids) => event.target.checked ? [...new Set([...ids, ...visibleIds])] : ids.filter((docId) => !visibleIds.includes(docId)))} /></TableHead><TableHead>文件名</TableHead><TableHead>标签</TableHead><TableHead>大小</TableHead><TableHead>状态</TableHead><TableHead>更新时间</TableHead><TableHead>操作</TableHead></TableRow></TableHeader><TableBody>{visible.map((entry) => entry.kind === "folder" ? <TableRow key={entry.path}><TableCell /><TableCell><button type="button" className="knowledge-document-name" onClick={() => navigate(entry.path)}><Folder size={19} aria-hidden="true" />{entry.path.split("/").at(-1)}</button></TableCell><TableCell colSpan={5}>文件夹</TableCell></TableRow> : <TableRow key={entry.file.id} className="knowledge-document-preview-row" tabIndex={0} aria-label={`预览文档：${entry.file.name}`} onClick={(event) => { if (event.target instanceof Element && event.target.closest("button, input, a, [role='button'], [role='checkbox'], [role='menuitem']")) return; setPreviewId(entry.file.id); }} onKeyDown={(event) => { if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); setPreviewId(entry.file.id); } }} data-state={activeSelected.includes(entry.file.id) ? "selected" : undefined}><TableCell><input type="checkbox" aria-label={`选择 ${entry.file.name}`} checked={activeSelected.includes(entry.file.id)} onChange={() => toggle(entry.file.id)} /></TableCell><TableCell><button type="button" className="knowledge-document-name" title={entry.file.relativePath} onClick={() => setPreviewId(entry.file.id)}><FileIcon type={entry.file.fileType} /><strong>{entry.file.name}</strong></button></TableCell><TableCell><button type="button" className="knowledge-document-tag-button" disabled={pending} onClick={() => editTags([entry.file.id])}>{entry.file.tags.join(" · ") || "+ 标签"}</button></TableCell><TableCell>{formatDocumentSize(entry.file.size)}</TableCell><TableCell><Status document={entry.file} /></TableCell><TableCell>{new Date(entry.file.updatedAt).toLocaleString("zh-CN", { hour12: false })}</TableCell><TableCell>{actions(entry.file)}</TableCell></TableRow>)}</TableBody></Table> : <div className="knowledge-document-grid">{visible.map((entry) => entry.kind === "folder" ? <button type="button" key={entry.path} className="knowledge-document-card knowledge-document-folder" onClick={() => navigate(entry.path)}><Folder size={28} aria-hidden="true" /><strong>{entry.path.split("/").at(-1)}</strong></button> : <article key={entry.file.id} className="knowledge-document-card"><div className="knowledge-document-card-heading"><input type="checkbox" aria-label={`选择 ${entry.file.name}`} checked={activeSelected.includes(entry.file.id)} onChange={() => toggle(entry.file.id)} />{actions(entry.file)}</div><button type="button" className="knowledge-document-name" onClick={() => setPreviewId(entry.file.id)}><FileIcon type={entry.file.fileType} /><strong>{entry.file.name}</strong></button><button type="button" className="knowledge-document-tag-button" disabled={pending} onClick={() => editTags([entry.file.id])}>{entry.file.tags.join(" · ") || "+ 标签"}</button><Status document={entry.file} /><small>{formatDocumentSize(entry.file.size)} · {new Date(entry.file.updatedAt).toLocaleDateString("zh-CN")}</small></article>)}</div>}</div>
    <div className="knowledge-document-footer"><span>{activeSelected.length ? `已选 ${activeSelected.length} 项` : ""}</span>{activeSelected.length > 0 && <><Button className="settings-action settings-action--quiet" disabled={pending} onClick={() => setSelected([])}><X size={14} aria-hidden="true" />取消选择</Button><Button className="settings-action settings-action--primary" disabled={pending || selectionTooLarge || selectedBusy || activeSelected.length > 64} title="每次最多重建 64 份文档；处理中请先取消" onClick={() => mutation.mutate({ kind: "retry", ids: activeSelected })}><RefreshCw size={14} aria-hidden="true" />批量重建知识</Button><Button className="settings-action" disabled={pending || selectionTooLarge} onClick={() => downloadMutation.mutate(activeSelected)}><Download size={14} aria-hidden="true" />批量下载</Button><BulkDocumentMoveMenu baseId={id} documents={documents} disabled={pending || selectionTooLarge || selectedBusy} onMove={(destination) => move(activeSelected, destination)} /><Button className="settings-action" disabled={pending || selectionTooLarge} onClick={() => editTags(activeSelected)}><Tag size={14} aria-hidden="true" />批量标签</Button><Button className="settings-action settings-action--delete" disabled={pending} onClick={() => setDeleting(activeSelected)}><Trash2 size={14} aria-hidden="true" />批量删除</Button></>}<Select value={String(pageSize)} onValueChange={(value) => { const size = Number(value); if (documentPageSizes.some((option) => option === size)) { setPageSize(size); setPage(0); setSelected([]); } }}><SelectTrigger className="knowledge-document-page-size" aria-label="每页文件数"><SelectValue /></SelectTrigger><SelectContent>{documentPageSizes.map((size) => <SelectItem key={size} value={String(size)}>{size} 条 / 页</SelectItem>)}</SelectContent></Select><span>{safePage + 1} / {pages}</span>
      <PageControls
        previous={{ label: "上一页文档", disabled: safePage === 0, onClick: () => setPage(safePage - 1) }}
        next={{ label: "下一页文档", disabled: safePage + 1 >= pages, onClick: () => setPage(safePage + 1) }}
      />
    </div>
    </>}
    {active && traceId && documents.some(doc => doc.id === traceId) && <DocumentTraceDialog baseId={id} document={documents.find((doc) => doc.id === traceId)} documentId={traceId} onClose={() => setTraceId(null)} onRetry={() => mutation.mutate({ kind: "retry", ids: [traceId] })} pending={pending} />}
    {uploadFiles.length > 0 && <DocumentUploadDialog onPendingChange={onPendingChange} id={id} files={uploadFiles} onChange={setUploadFiles} onComplete={() => { void client.invalidateQueries({ queryKey: key }); void client.invalidateQueries({ queryKey: queueKey }); }} />}
    <ConfirmDialog contentClassName="knowledge-document-delete-dialog" open={deleting.length > 0} title={`删除 ${deleting.length} 份文档？`} description="将移除文档、解析内容及其向量数据，此操作无法撤销。" pending={pending} onOpenChange={(open) => { if (!open && !pending) setDeleting([]); }} onConfirm={async () => { try { await mutation.mutateAsync({ kind: "delete", ids: deleting }); } catch { /* Mutation owns error feedback. */ } }} />
    <Dialog.Root open={tagTargets.length > 0} onOpenChange={(open) => { if (!open && !pending) setTagTargets([]); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-tags-dialog">
      <header className="knowledge-tags-heading"><div><Dialog.Title>编辑标签</Dialog.Title><Dialog.Description>{tagTargets.length === 1 ? documents.find((doc) => doc.id === tagTargets[0])?.name : `为 ${tagTargets.length} 份文档替换标签`}</Dialog.Description></div><DialogCloseButton disabled={pending} aria-label="关闭标签编辑" /></header>
      <section className="knowledge-tags-section" aria-labelledby="knowledge-selected-tags"><h3 id="knowledge-selected-tags">已选标签</h3><div className="knowledge-document-tags">{draftTags.length ? draftTags.map((tag) => <button type="button" key={tag} disabled={pending} onClick={() => setDraftTags(draftTags.filter((entry) => entry !== tag))}>{tag}<X size={12} aria-hidden="true" /></button>) : <small>暂未选择</small>}</div></section>
      <section className="knowledge-tags-section" aria-labelledby="knowledge-available-tags"><h3 id="knowledge-available-tags">可选标签</h3><SearchField
        placeholder="搜索标签…"
        aria-label="搜索标签" disabled={pending}
        value={tagSearch}
        onValueChange={setTagSearch}
      /><div className="knowledge-document-tags">{tags.filter((tag) => tag.includes(tagSearch) && !draftTags.includes(tag)).map((tag) => <button type="button" key={tag} disabled={pending || draftTags.length >= 32} onClick={() => setDraftTags([...draftTags, tag])}>{tag}</button>)}{!tags.some((tag) => tag.includes(tagSearch) && !draftTags.includes(tag)) && <small>{tagSearch ? "没有匹配的标签" : "暂无其他标签，可在下方新建"}</small>}</div></section>
      <label className="knowledge-tags-create">新建标签<input aria-label="新标签名称" placeholder="输入新标签名称，回车添加" maxLength={40} disabled={pending || draftTags.length >= 32} value={newTag} onChange={(event) => setNewTag(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); addTag(); } }} /></label>
      <div className="dialog-actions"><span>已选 {draftTags.length} / 32 个标签</span><button type="button" className="button button--secondary" disabled={pending} onClick={() => setTagTargets([])}>取消</button><button type="button" className="button button--primary" disabled={pending || newTag.trim().length > 40 || (draftTags.length >= 32 && Boolean(newTag.trim()) && !draftTags.includes(newTag.trim()))} onClick={() => mutation.mutate({ kind: "tags", ids: tagTargets, tags: [...new Set([...draftTags, ...(newTag.trim() ? [newTag.trim()] : [])])] })}>确认</button></div>
    </Dialog.Content></Dialog.Portal></Dialog.Root>
    {preview && <DocumentPreviewDrawer document={preview} query={previewQuery} status={<Status document={preview} />} pending={pending} onClose={() => setPreviewId(null)} onRetry={() => mutation.mutate({ kind: "retry", ids: [preview.id] })} onCancel={() => mutation.mutate({ kind: "cancel", ids: [preview.id] })} />}

  </div>;
}
