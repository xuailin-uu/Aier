import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQuery } from "@tanstack/react-query";
import { Copy, FilePlus2, FileText, PencilRuler, Sheet, FolderOpen, FolderPlus, ListChecks, MoveRight, Pin, PinOff, RefreshCw, Save, Search, Trash2, Undo2, X } from "lucide-react";
import { DndContext, DragOverlay, PointerSensor, pointerWithin, useSensor, useSensors } from "@dnd-kit/core";
import { toast } from "sonner";

import { TextCodeEditor, type TextEditorMetrics } from "../../components/editors";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { ConfirmDialog, ContextMenuItem, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, ResizableHandle, ResizablePanel, ResizablePanelGroup, showSaveSuccessToast, severeToastClassName } from "../../components/ui";
import { commands, type CloudDocument, type CloudDocumentKind, type CloudDocumentMeta, type CopyCloudDocumentRequest, type CloudBatchAction, type CloudBatchRequest, type CloudBatchReport } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage, CloudDocumentError } from "./ipc";
import { DocumentSaveSession } from "./save-session";
import type { WangMarkdownEditorHandle } from "../quick-drafts/markdown";
import { CloudDocumentTree, CloudTreeRoot } from "./CloudDocumentTree";
import { CloudMoveMenu } from "./CloudMoveMenu";
import { selectionState, toggleSelection, type TreeSelection } from "./tree-selection";
import type { SnapshotEditorHandle } from "./snapshot-editor";
import "./cloud-documents.css";

type NameAction = { type: "create"; kind: CloudDocumentKind; parentId: string | null } | { type: "rename"; target: CloudDocumentMeta };
const SheetEditor = lazy(() => import("./CloudSheetEditor").then(module => ({ default: module.CloudSheetEditor })));
const BoardEditor = lazy(() => import("./CloudBoardEditor").then(module => ({ default: module.CloudBoardEditor })));
const labels = { saved: "已保存到本地", dirty: "有未保存修改", saving: "正在保存到本地…", error: "保存失败，修改仍保留" };
const MarkdownEditor = lazy(() => import("../quick-drafts/markdown").then(({ WangMarkdownEditor, MarkdownContextMenu }) => ({
  default: function CloudMarkdown(props: React.ComponentProps<typeof WangMarkdownEditor> & { editorRef: React.RefObject<WangMarkdownEditorHandle | null> }) {
    const { editorRef, ...editorProps } = props;
    return <MarkdownContextMenu editorRef={editorRef}><WangMarkdownEditor {...editorProps} ref={editorRef} /></MarkdownContextMenu>;
  },
})));

/** Single active editor; the shared save session owns the durable revision. */
export function CloudDocumentPage() {
  const [batch, setBatch] = useState(false);
  const [selection, setSelection] = useState<TreeSelection>(new Map());
  const [batchReport, setBatchReport] = useState<CloudBatchReport | null>(null);
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);
  const pendingBatch = useRef<CloudBatchRequest | null>(null);
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));
  const [dragName, setDragName] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [revealId, setRevealId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [trash, setTrash] = useState(false);
  const [pinnedOnly, setPinnedOnly] = useState(false);
  const pendingCopy = useRef<CopyCloudDocumentRequest | null>(null);
  const [offset, setOffset] = useState(0);
  const [session, setSession] = useState<DocumentSaveSession | null>(null);
  const [generation, setGeneration] = useState(0);
  const sessionRef = useRef<DocumentSaveSession | null>(null);
  const snapshotRef = useRef<SnapshotEditorHandle>(null);
  const snapshotFlush = useRef<Promise<void> | null>(null);
  const snapshotFlushCommits = useRef(true);
  const snapshotDirty = useRef(false);
  const firstDirtyAt = useRef<number | null>(null);
  const [snapshotStatus, setSnapshotStatus] = useState("");
  const markdownRef = useRef<WangMarkdownEditorHandle | null>(null);
  const [, renderStatus] = useState(0);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [nameAction, setNameAction] = useState<NameAction | null>(null);
  const [name, setName] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<CloudDocumentMeta | null>(null);
  const [metrics, setMetrics] = useState<TextEditorMetrics | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const mounted = useRef(false);
  const [statusTargets, setStatusTargets] = useState<{ left: HTMLElement; right: HTMLElement } | null>(null);
  useEffect(() => {
    mounted.current = true;
    const left = document.getElementById("bottom-status-bar-left-slot"), right = document.getElementById("bottom-status-bar-right-slot");
    if (left && right) setStatusTargets({ left, right });
    return () => { mounted.current = false; if (timer.current) clearTimeout(timer.current); };
  }, []);
  useEffect(() => {
    const timeout = setTimeout(() => { setDebouncedSearch(search); setOffset(0); }, 200);
    return () => clearTimeout(timeout);
  }, [search]);
  const list = useQuery({
    queryKey: ["cloud-documents", [...expanded].sort(), revealId, debouncedSearch, trash, offset, pinnedOnly],
    queryFn: () => cloudData(commands.listCloudDocuments({ pinnedOnly, parentId: null, search: debouncedSearch, deleted: trash, offset, expandedIds: [...expanded], revealId, foldersOnly: false })),
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3,
    retryDelay: 250,
    placeholderData: previous => previous,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
  const notifyError = (error: unknown) => toast.error(cloudErrorMessage(error), { className: severeToastClassName });
  const flush = useCallback((commitEditing = true): Promise<void> => {
    if (snapshotFlush.current) return commitEditing && !snapshotFlushCommits.current ? snapshotFlush.current.then(() => flush(true)) : snapshotFlush.current;
    snapshotFlushCommits.current = commitEditing;
    if (timer.current) { clearTimeout(timer.current); timer.current = null; }
    firstDirtyAt.current = null;
    const current = sessionRef.current;
    const task = Promise.resolve().then(async () => {
      if (current?.document.meta.kind === "markdown" && markdownRef.current && !current.document.waitingForSync) current.update(markdownRef.current.flush());
      if ((current?.document.meta.kind === "board" || current?.document.meta.kind === "sheet") && snapshotRef.current && !current.document.waitingForSync) {
        do {
          current.update(await snapshotRef.current.flush(commitEditing));
          snapshotDirty.current = snapshotRef.current.hasPendingChanges();
          await current.flush();
        } while (commitEditing && snapshotRef.current?.hasPendingChanges());
      } else await current?.flush();
    }).finally(() => { snapshotFlush.current = null; });
    snapshotFlush.current = task;
    return task;
  }, []);
  useProtectWorkspace("/files/drafts", () => sessionRef.current && (snapshotDirty.current || snapshotRef.current?.hasPendingChanges() || sessionRef.current.dirty || (sessionRef.current.document.meta.kind === "markdown" && !sessionRef.current.document.waitingForSync && markdownRef.current?.hasPendingChanges())) ? {
    description: `${sessionRef.current.document.meta.name} 有未保存修改`,
    save: flush,
    discard: () => { snapshotDirty.current = false; sessionRef.current = null; setSession(null); },
  } : null);
  const run = async (action: () => Promise<void>) => {
    if (busyRef.current) return;
    busyRef.current = true; setBusy(true);
    try { await flush(); await action(); }
    catch (error) { notifyError(error); }
    finally { busyRef.current = false; if (mounted.current) setBusy(false); }
  };
  const activate = (document: CloudDocument) => {
    const next = new DocumentSaveSession(document, (request) => cloudData(commands.saveCloudDocument(request)), () => {
      if (mounted.current && sessionRef.current === next) renderStatus((value) => value + 1);
    });
    snapshotDirty.current = false; firstDirtyAt.current = null; setSnapshotStatus("");
    sessionRef.current = next; setSession(next); setGeneration((value) => value + 1); setMetrics(null);
  };
  const update = (content: string) => {
    if (!mounted.current || sessionRef.current !== session) return;
    sessionRef.current?.update(content);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => { timer.current = null; void flush().catch(notifyError); }, 350);
  };
  const nativePending = () => { if (mounted.current && sessionRef.current === session) { snapshotDirty.current = true; renderStatus(value => value + 1); } };
  const nativeDirty = () => {
    if (!mounted.current || sessionRef.current !== session) return;
    snapshotDirty.current = true;
    firstDirtyAt.current ??= Date.now();
    renderStatus(value => value + 1);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => { timer.current = null; void flush(false).catch(notifyError); }, Math.max(0, Math.min(1_000, firstDirtyAt.current + 5_000 - Date.now())));
  };
  const toggle = (meta: CloudDocumentMeta) => {
    setRevealId(null);
    setExpanded(current => {
      const next = new Set(current);
      if (next.has(meta.id)) next.delete(meta.id);
      else if (next.size < 2_000) next.add(meta.id);
      else toast.warning("最多同时展开 2,000 个目录，请先折叠部分目录");
      return next;
    });
  };
  const locate = (meta: CloudDocumentMeta) => {
    // Discard unrelated expansions to keep reveal paths within the expansion budget.
    setExpanded(new Set(list.data?.ancestors[meta.id] ?? []));
    setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); setRevealId(meta.id); setOffset(0);
  };
  const open = (meta: CloudDocumentMeta) => void run(async () => {
    if (meta.kind === "folder") { locate(meta); setExpanded(current => new Set([...current, meta.id])); return; }
    activate(await cloudData(commands.readCloudDocument(meta.id)));
  });
  const beginCreate = (kind: CloudDocumentKind, parentId: string | null) => { setName(kind === "folder" ? "新建文件夹" : kind === "markdown" ? "新建文档.md" : kind === "board" ? "新建画板.drawnix" : kind === "sheet" ? "新建表格.univer.json" : "新建文档.txt"); setNameAction({ type: "create", kind, parentId }); };
  const refresh = async () => { await list.refetch({ throwOnError: true }); };
  const submitName = () => run(async () => {
    if (!nameAction) return;
    if (nameAction.type === "create") {
      const document = await cloudData(commands.createCloudDocument({ parentId: nameAction.parentId, name, kind: nameAction.kind }));
      if (document.meta.kind !== "folder") activate(document);
      setSearch(""); setDebouncedSearch(""); setPinnedOnly(false);
      setExpanded(new Set([...(list.data?.ancestors[nameAction.parentId ?? ""] ?? []), ...(nameAction.parentId ? [nameAction.parentId] : [])]));
      setRevealId(document.meta.id);
    } else {
      const target = sessionRef.current?.document.meta.id === nameAction.target.id ? sessionRef.current.document.meta : nameAction.target;
      const document = await cloudData(commands.changeCloudDocument({ id: target.id, expectedRevision: target.revision, change: { type: "rename", value: name } }));
      if (sessionRef.current?.document.meta.id === target.id) activate(document);
    }
    setNameAction(null); showSaveSuccessToast("已保存"); await refresh();
  });
  const mutate = (target: CloudDocumentMeta, type: "trash" | "restore") => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    await cloudData(commands.changeCloudDocument({ id: current.id, expectedRevision: current.revision, change: { type } }));
    if (sessionRef.current?.document.meta.id === current.id || (current.kind === "folder" && type === "trash")) { sessionRef.current = null; setSession(null); }
    if (current.kind === "folder" && type === "trash") { setExpanded(new Set()); setRevealId(null); setOffset(0); }
    setDeleteTarget(null); await refresh();
  });
  const copyDocument = (target: CloudDocumentMeta) => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    if (pendingCopy.current?.id !== current.id || pendingCopy.current.expectedRevision !== current.revision) {
      pendingCopy.current = { id: current.id, expectedRevision: current.revision, parentId: current.parentId, copyId: crypto.randomUUID() };
    }
    await cloudData(commands.copyCloudDocument(pendingCopy.current));
    pendingCopy.current = null; await refresh();
  });
  const togglePinned = (target: CloudDocumentMeta) => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    const document = await cloudData(commands.changeCloudDocument({ id: current.id, expectedRevision: current.revision, change: { type: "pin", value: !current.pinned } }));
    if (sessionRef.current?.document.meta.id === current.id) activate(document);
    await refresh();
  });
  const moveDocument = (target: CloudDocumentMeta, parentId: string | null) => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    const document = await cloudData(commands.changeCloudDocument({ id: current.id, expectedRevision: current.revision, change: { type: "move", value: parentId } }));
    if (sessionRef.current?.document.meta.id === current.id) activate(document);
    await refresh();
  });
  const select = (meta: CloudDocumentMeta) => {
    try { setSelection(toggleSelection(meta, list.data?.ancestors[meta.id] ?? [], selection)); }
    catch (error) { notifyError(error); }
  };
  const beginBatch = (meta?: CloudDocumentMeta) => {
    setBatch(true);
    if (meta) { setExpanded(current => new Set([...(current.size < 2_000 ? current : list.data?.ancestors[meta.id] ?? []), meta.id])); setRevealId(meta.id); }
  };
  const executeBatch = (action: CloudBatchAction, rules: TreeSelection = selection) => run(async () => {
    const input = [...rules.values()].map(rule => ({ id: rule.id, selected: rule.selected, expectedRevision: sessionRef.current?.document.meta.id === rule.id ? sessionRef.current.document.meta.revision : rule.expectedRevision }));
    const previous = pendingBatch.current;
    if (!previous || JSON.stringify(previous.action) !== JSON.stringify(action) || JSON.stringify(previous.rules) !== JSON.stringify(input)) {
      pendingBatch.current = { operationId: crypto.randomUUID(), rules: input, action };
    }
    const report = await cloudData(commands.batchCloudDocuments(pendingBatch.current!));
    pendingBatch.current = null; setConfirmBatchDelete(false);
    const failed = report.items.filter(item => item.error);
    setSelection(new Map(failed.map(item => [item.id, { id: item.id, name: item.name, expectedRevision: item.revision, selected: true, ancestors: item.ancestors }])));
    if (failed.length) { setBatch(true); setBatchReport(report); }
    else toast.success(`已完成 ${report.items.length} 项操作`);
    if (action.type === "trash") { sessionRef.current = null; setSession(null); }
    else if (action.type === "move" && sessionRef.current) activate(await cloudData(commands.readCloudDocument(sessionRef.current.document.meta.id)));
    await refresh();
  });
  const batchButton = (meta?: CloudDocumentMeta) => <button className="icon-button" title="批量管理" aria-label={meta ? `批量管理 ${meta.name}` : "批量管理"} disabled={busy || trash} onClick={() => beginBatch(meta)}><ListChecks size={15} /></button>;
  const newMenu = (parentId: string | null = null) => <DropdownMenu>
    <DropdownMenuTrigger asChild><button className="icon-button cloud-documents__primary" title="新建" aria-label={parentId ? "在此文件夹新建" : "新建"} disabled={busy || trash}><FilePlus2 size={16} /></button></DropdownMenuTrigger>
    <DropdownMenuContent align="end">
      <DropdownMenuItem onSelect={() => beginCreate("folder", parentId)}><FolderPlus size={15} />新建文件夹</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("sheet", parentId)}><Sheet size={15} />表格</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("board", parentId)}><PencilRuler size={15} />画板</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("markdown", parentId)}><FileText size={15} />Markdown</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("text", parentId)}><FileText size={15} />普通文本（任意扩展名）</DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>;
  return <section className="cloud-documents" aria-label="云文档">
    {statusTargets && session && createPortal(<span role="status">{session.document.waitingForSync ? "等待同步文件到齐，当前版本只读" : snapshotDirty.current && session.state === "saved" ? labels.dirty : labels[session.state]}</span>, statusTargets.left)}
    {statusTargets && snapshotStatus && (session?.document.meta.kind === "board" || session?.document.meta.kind === "sheet") && createPortal(<span>{snapshotStatus}</span>, statusTargets.right)}
    {statusTargets && session && metrics && session.document.meta.kind === "text" && createPortal(<span>行 {metrics.row}，列 {metrics.column} · {metrics.length} 字符 · {session.document.meta.encoding}</span>, statusTargets.right)}
    <ResizablePanelGroup orientation="horizontal">
      <ResizablePanel defaultSize="19rem" minSize="14rem" maxSize="32rem">
        <DndContext sensors={sensors} collisionDetection={pointerWithin} accessibility={{ screenReaderInstructions: { draggable: "使用指针拖入目录；键盘请在文档树中按 Shift+F10 打开菜单，再选择移动到。" } }}
          onDragStart={event => setDragName((event.active.data.current?.meta as CloudDocumentMeta | undefined)?.name ?? null)} onDragCancel={() => setDragName(null)}
          onDragEnd={event => {
            setDragName(null);
            const meta = event.active.data.current?.meta as CloudDocumentMeta | undefined;
            const destination = event.over?.data.current;
            if (!meta || !destination || busy || trash) return;
            const ancestors = list.data?.ancestors[meta.id] ?? [];
            const rules = selectionState(meta.id, ancestors, selection) !== false ? selection : new Map([[meta.id, { id: meta.id, name: meta.name, expectedRevision: meta.revision, selected: true, ancestors }]]);
            void executeBatch({ type: "move", value: typeof destination.parentId === "string" ? destination.parentId : null }, rules);
          }}>
        <aside className="cloud-documents__sidebar">
          <header><CloudTreeRoot>{trash ? "回收站" : "我的文档库"}</CloudTreeRoot><div>{newMenu()}{batchButton()}<button className="icon-button" aria-label="选择文档库" title="选择文档库" disabled={busy} onClick={() => void run(async () => {
            const selected = await cloudData(commands.chooseCloudLibrary());
            if (selected) { setSelection(new Map()); setBatch(false); pendingBatch.current = null; sessionRef.current = null; setSession(null); setExpanded(new Set()); setRevealId(null); setOffset(0); setSearch(""); setPinnedOnly(false); await refresh(); }
          })}><FolderOpen size={16} /></button><button className="icon-button" aria-label={trash ? "返回文档库" : "回收站"} title={trash ? "返回文档库" : "回收站"} disabled={busy} onClick={() => void run(async () => { setTrash(!trash); setBatch(false); setSelection(new Map()); pendingBatch.current = null; setPinnedOnly(false); setExpanded(new Set()); setRevealId(null); setOffset(0); })}><Trash2 size={16} /></button></div></header>
          <label className="search-field"><Search size={14} /><input aria-label="搜索文档" value={search} placeholder="搜索文档名称或路径" onChange={(event) => { setSearch(event.target.value); setRevealId(null); }} /></label>
          {!trash && <button className="button button--secondary" aria-pressed={pinnedOnly} disabled={busy} onClick={() => { setPinnedOnly(!pinnedOnly); setRevealId(null); setOffset(0); }}><Pin size={14} />{pinnedOnly ? "查看全部文档" : "置顶文档"}</button>}
          <nav className="cloud-documents__list" aria-label="文档列表">
            {list.isPending && <p>正在读取文档库…</p>}
            {list.isError && <p role="alert">{cloudErrorMessage(list.error)}<button className="icon-button" aria-label="重试" onClick={() => void list.refetch()}><RefreshCw size={14} /></button></p>}
            {list.data?.entries.length === 0 && <p>{search ? "没有匹配的文档" : trash ? "回收站为空" : "此目录为空"}</p>}
            {list.data && <CloudDocumentTree batch={batch} selection={selection} onSelect={select} page={list.data} expanded={expanded} flat={trash || pinnedOnly || !!debouncedSearch} activeId={session?.document.meta.id} busy={busy || list.isFetching}
              revealId={revealId} onToggle={toggle} onOpen={open} onReveal={setRevealId} folderActions={meta => !trash && <>{newMenu(meta.id)}{batchButton(meta)}</>} actions={meta => <>
                {trash ? <ContextMenuItem disabled={busy} onSelect={() => void mutate(meta, "restore")}><Undo2 size={14} />恢复</ContextMenuItem> : <>
                  {(!!debouncedSearch || pinnedOnly) && <ContextMenuItem onSelect={() => locate(meta)}>在文档树中定位</ContextMenuItem>}
                  <ContextMenuItem disabled={busy} onSelect={() => { setName(meta.name); setNameAction({ type: "rename", target: meta }); }}>重命名</ContextMenuItem>
                  <ContextMenuItem disabled={busy} onSelect={() => void copyDocument(meta)}><Copy size={14} />创建副本</ContextMenuItem>
                  <CloudMoveMenu parentId={null} excluded={new Set([meta.id])} disabled={busy} onMove={parentId => void moveDocument(meta, parentId)} />
                  <ContextMenuItem disabled={busy} onSelect={() => void togglePinned(meta)}>{meta.pinned ? <PinOff size={14} /> : <Pin size={14} />}{meta.pinned ? "取消置顶" : "置顶"}</ContextMenuItem>
                  <ContextMenuItem variant="destructive" disabled={busy} onSelect={() => setDeleteTarget(meta)}><Trash2 size={14} />移入回收站</ContextMenuItem>
                </>}
              </>} />}
          </nav>
          {((list.data?.offset ?? offset) > 0 || list.data?.nextOffset != null) && <div className="cloud-documents__pagination"><button className="button button--secondary" disabled={(list.data?.offset ?? offset) === 0 || busy} onClick={() => { setRevealId(null); setOffset(Math.max(0, (list.data?.offset ?? offset) - 100)); }}>上一页</button><button className="button button--secondary" disabled={list.data?.nextOffset == null || busy} onClick={() => { setRevealId(null); setOffset(list.data?.nextOffset ?? offset); }}>下一页</button></div>}
          {batch && <div className="cloud-documents__batch" role="toolbar" aria-label="批量操作">
            <span>{selection.size ? "已选择项目" : "请选择项目"}</span>
            <button className="icon-button" title="批量副本" aria-label="批量副本" disabled={busy || !selection.size} onClick={() => void executeBatch({ type: "copy" })}><Copy size={15} /></button>
            <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button" title="批量移动" aria-label="批量移动" disabled={busy || !selection.size}><MoveRight size={15} /></button></DropdownMenuTrigger><DropdownMenuContent><CloudMoveMenu menu="dropdown" parentId={null} excluded={new Set([...selection.values()].filter(rule => rule.selected && selectionState(rule.id, rule.ancestors, selection) === true).map(rule => rule.id))} disabled={busy} onMove={parentId => void executeBatch({ type: "move", value: parentId })} /></DropdownMenuContent></DropdownMenu>
            <button className="icon-button cloud-documents__delete" title="批量删除" aria-label="批量删除" disabled={busy || !selection.size} onClick={() => setConfirmBatchDelete(true)}><Trash2 size={15} /></button>
            <button className="icon-button" title="退出批量管理" aria-label="退出批量管理" disabled={busy} onClick={() => { setBatch(false); setSelection(new Map()); pendingBatch.current = null; }}><X size={15} /></button>
          </div>}
        </aside>
        <DragOverlay>{dragName && <span className="cloud-documents__drag-preview">{dragName}</span>}</DragOverlay>
        </DndContext>
      </ResizablePanel>
      <ResizableHandle withHandle />
      <ResizablePanel minSize="18rem"><div className="cloud-documents__workspace">
        {session ? <><header><strong>{session.document.meta.name}</strong><button className="icon-button cloud-documents__primary" title="保存（Ctrl+S）" aria-label="保存" disabled={busy || session.document.waitingForSync} onClick={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })}><Save size={16} /></button></header>
          {session.document.meta.kind === "sheet" ? <Suspense fallback={<p>正在加载表格…</p>}><SheetEditor key={generation} ref={snapshotRef} content={session.document.content} readOnly={session.document.waitingForSync || session.document.meta.deleted} disabled={busy} onDirty={nativeDirty} onPending={nativePending} onSave={() => run(async () => { showSaveSuccessToast("已保存到本地"); })} onError={notifyError} onStatus={setSnapshotStatus} /></Suspense> : session.document.meta.kind === "board" ? <Suspense fallback={<p>正在加载画板…</p>}><BoardEditor key={generation} ref={snapshotRef} content={session.document.content} readOnly={session.document.waitingForSync || session.document.meta.deleted} disabled={busy} onDirty={nativeDirty} onSave={() => run(async () => { showSaveSuccessToast("已保存到本地"); })} onError={notifyError} onStatus={setSnapshotStatus} /></Suspense> : session.document.meta.kind === "markdown" ? <Suspense fallback={<p>正在加载 Markdown…</p>}><MarkdownEditor key={generation} editorRef={markdownRef} value={session.content} onChange={update} onSave={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })} disabled={session.document.waitingForSync || session.document.meta.deleted || busy} /></Suspense> : <TextCodeEditor key={generation} ariaLabel={`${session.document.meta.name} 文本编辑器`} fileName={session.document.meta.name} initialValue={session.document.content} onChange={update} onMetricsChange={setMetrics} onSave={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })} readOnly={session.document.waitingForSync || session.document.meta.deleted || busy} maxLength={2 * 1024 * 1024} />}
        </> : <div className="cloud-documents__empty"><FileText size={32} /><p>选择文档，或新建一个文档</p>{newMenu()}</div>}
      </div></ResizablePanel>
    </ResizablePanelGroup>
    <ConfirmDialog open={nameAction !== null} title={nameAction?.type === "rename" ? "重命名" : "新建"} description={<label>名称<input autoFocus value={name} maxLength={160} aria-label="名称" onChange={(event) => setName(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); void submitName(); } }} /></label>} confirmLabel="保存" confirmVariant="primary" pending={busy} onOpenChange={(open) => { if (!open) setNameAction(null); }} onConfirm={submitName} />
    <ConfirmDialog open={confirmBatchDelete} title="批量移入回收站" description="将选中项目及其已选子项移入回收站？未选子项会保留。" pending={busy} onOpenChange={setConfirmBatchDelete} onConfirm={() => executeBatch({ type: "trash" })} />
    <ConfirmDialog open={batchReport !== null} title="批量操作结果" description={<span className="cloud-documents__batch-report">{batchReport?.items.map(item => <span key={item.id}>{item.name}：{item.error ? item.error.message : "已完成"}</span>)}</span>} confirmLabel="确认" confirmVariant="primary" onOpenChange={open => { if (!open) setBatchReport(null); }} onConfirm={() => setBatchReport(null)} />
    <ConfirmDialog open={deleteTarget !== null} title="移入回收站" description={`将“${deleteTarget?.name ?? ""}”移入回收站？可恢复此项目及其子项。`} pending={busy} onOpenChange={(open) => { if (!open) setDeleteTarget(null); }} onConfirm={() => deleteTarget ? mutate(deleteTarget, "trash") : undefined} />
  </section>;
}
