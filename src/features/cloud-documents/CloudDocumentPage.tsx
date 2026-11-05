import { useVirtualizer } from "@tanstack/react-virtual";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronDown, Home, MoreHorizontal, Pencil, ChevronLeft, Download, Upload, Copy, FilePlus2, FileText, PencilRuler, FolderOpen, FolderPlus, ListChecks, MoveRight, Pin, PinOff, Redo2, RefreshCw, Save, Search, Settings2, Trash2, Undo2, X, Palette } from "lucide-react";
import { DndContext, DragOverlay, PointerSensor, pointerWithin, useSensor, useSensors, type CollisionDetection } from "@dnd-kit/core";
import { Channel } from "@tauri-apps/api/core";
import { Collapsible } from "radix-ui";
import { UsageRing } from "../../components/ai-elements/context";
import { CloudUploadPanel, type UploadState } from "./CloudUploadPanel";
import { CloudDocumentsHome, type CloudFolderBreadcrumb } from "./CloudDocumentsHome";
import { CloudDocumentIcon, documentDisplayName, isSpreadsheetFile } from "./presentation";
import { toast } from "sonner";

import { FileContentPreview, TextCodeEditor, type TextCodeEditorHandle, type TextEditorMetrics } from "../../components/editors";
import { useProtectWorkspace, useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { ConfirmDialog, ContextMenuItem, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger, ResizableHandle, ResizablePanel, ResizablePanelGroup, TextEntryDialog, showSaveSuccessToast, severeToastClassName } from "../../components/ui";
import { commands, events, type CloudSpreadsheetFormat, type CloudSyncProgress, type CloudUploadProgress, type CloudDocument, type CloudDocumentKind, type CloudDocumentMeta, type CloudFolderColor, type CopyCloudDocumentRequest, type CloudBatchAction, type CloudBatchRequest, type CloudBatchReport } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage, CloudDocumentError } from "./ipc";
import { DocumentSaveSession } from "./save-session";
import type { WangMarkdownEditorHandle } from "../quick-drafts/markdown";
import { CloudDocumentTree, CloudTreeRoot } from "./CloudDocumentTree";
import { CloudMoveMenu } from "./CloudMoveMenu";
import { selectionState, toggleSelection, type TreeSelection } from "./tree-selection";
import type { SnapshotEditorHandle } from "./snapshot-editor";
import "./cloud-documents.css";
import { VscodeFileIcon } from "../../components/file-icons";
import { convertSpreadsheet } from "./spreadsheet-transfer";
import { isCsvDocument } from "./csv-session";
import { CLOUD_LIST_ROW_GAP, CLOUD_LIST_ROW_HEIGHT, useCloudDocumentList, useCloudListViewport } from "./use-cloud-document-list";
import { cloudFilePreview } from "./file-preview";

type NameAction = { type: "create"; kind: CloudDocumentKind; parentId: string | null } | { type: "rename"; target: CloudDocumentMeta };
const SheetEditor = lazy(() => import("./CloudSheetEditor").then(module => ({ default: module.CloudSheetEditor })));
const isSnapshotDocument = (meta?: CloudDocumentMeta) => meta?.kind === "board" || meta?.kind === "sheet" || isCsvDocument(meta);
const CsvEditor = lazy(() => import("./CloudCsvEditor").then(module => ({ default: module.CloudCsvEditor })));
const BoardEditor = lazy(() => import("./CloudBoardEditor").then(module => ({ default: module.CloudBoardEditor })));
const labels = { saved: "已保存到本地", dirty: "有未保存修改", saving: "正在保存到本地…", error: "保存失败，修改仍保留" };
const cloudDropCollision: CollisionDetection = args => {
  // Virtual rows move with CSS transforms; dnd-kit can retain a stale measured rect.
  // Resolve the visible row beneath the pointer against the live droppable registry.
  const point = args.pointerCoordinates;
  const row = point && document.elementFromPoint(point.x, point.y)?.closest<HTMLElement>(".cloud-documents__tree-row");
  if (row) {
    const container = args.droppableContainers.find(item => item.id === row.dataset.dropId && !item.disabled);
    return container ? [{ id: container.id, data: { droppableContainer: container, value: 0 } }] : [];
  }
  return pointerWithin(args).slice(0, 1);
};
const folderColors: { value: CloudFolderColor | null; label: string }[] = [
  { value: null, label: "默认" }, { value: "blue", label: "蓝色" }, { value: "cyan", label: "青色" },
  { value: "green", label: "绿色" }, { value: "purple", label: "紫色" }, { value: "rose", label: "红色" },
];
const MarkdownEditor = lazy(() => import("../quick-drafts/markdown").then(({ WangMarkdownEditor, MarkdownContextMenu }) => ({
  default: function CloudMarkdown(props: React.ComponentProps<typeof WangMarkdownEditor> & { editorRef: React.RefObject<WangMarkdownEditorHandle | null> }) {
    const { editorRef, ...editorProps } = props;
    return <MarkdownContextMenu editorRef={editorRef}><WangMarkdownEditor {...editorProps} ref={editorRef} /></MarkdownContextMenu>;
  },
})));

/** Single active editor; the shared save session owns the durable revision. */
export function CloudDocumentPage() {
  const conversionOwner = useRef(new AbortController());
  const [exportTarget, setExportTarget] = useState<{ meta: CloudDocumentMeta; format: CloudSpreadsheetFormat } | null>(null);
  useEffect(() => {
    conversionOwner.current = new AbortController();
    return () => conversionOwner.current.abort();
  }, []);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [upload, setUpload] = useState<UploadState | null>(null);
  const [uploadVisible, setUploadVisible] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const syncingRef = useRef(false);
  const [syncProgress, setSyncProgress] = useState<CloudSyncProgress>({ percent: 0, phase: "准备同步" });
  const [homeLocation, setHomeLocation] = useState<CloudFolderBreadcrumb[]>([]);
  const [pinnedExpanded, setPinnedExpanded] = useState(true);
  const [libraryExpanded, setLibraryExpanded] = useState(true);
  const [homeVersion, setHomeVersion] = useState(0);
  const protection = useWorkspaceProtection();
  const [batch, setBatch] = useState(false);
  const [batchMoveOpen, setBatchMoveOpen] = useState(false);
  const [selection, setSelection] = useState<TreeSelection>(new Map());
  const [batchReport, setBatchReport] = useState<CloudBatchReport | null>(null);
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);
  const pendingBatch = useRef<CloudBatchRequest | null>(null);
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));
  const [draggingMeta, setDraggingMeta] = useState<CloudDocumentMeta | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [selectedFolderId, setSelectedFolderId] = useState<string | null>(null);
  const [revealId, setRevealId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [trash, setTrash] = useState(false);
  const [pinnedOnly, setPinnedOnly] = useState(false);
  const pendingCopy = useRef<CopyCloudDocumentRequest | null>(null);
  const [session, setSession] = useState<DocumentSaveSession | null>(null);
  const preview = useMemo(() => session ? cloudFilePreview(session.document) : null, [session]);
  const [generation, setGeneration] = useState(0);
  const sessionRef = useRef<DocumentSaveSession | null>(null);
  const activateRef = useRef<(document: CloudDocument) => void>(() => {});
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
  const textEditorRef = useRef<TextCodeEditorHandle>(null);
  const [textHistory, setTextHistory] = useState({ canUndo: false, canRedo: false });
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
    let active = true;
    const listener = events.cloudDocumentsAutoSynced.listen(() => {
      if (!active) return;
      void queryClient.invalidateQueries({ queryKey: ["cloud-documents"] });
      void queryClient.invalidateQueries({ queryKey: ["cloud-documents-pinned"] });
      setHomeVersion(value => value + 1);
      const current = sessionRef.current;
      if (current && !current.dirty && !snapshotDirty.current && !snapshotFlush.current && !snapshotRef.current?.hasPendingChanges() && !markdownRef.current?.hasPendingChanges()) {
        void cloudData(commands.readCloudDocument(current.document.meta.id)).then(document => {
          if (active && sessionRef.current === current && !current.dirty && !snapshotDirty.current && !snapshotRef.current?.hasPendingChanges() && !markdownRef.current?.hasPendingChanges() && document.meta.revision !== current.document.meta.revision) activateRef.current(document);
        }).catch(() => {});
      }
    }).catch(() => null);
    return () => { active = false; void listener.then(unlisten => unlisten?.()); };
  }, [queryClient]);
  useEffect(() => {
    const timeout = setTimeout(() => { setDebouncedSearch(search); }, 200);
    return () => clearTimeout(timeout);
  }, [search]);
  const list = useCloudDocumentList("cloud-documents", { allDocuments: false, kind: null, pinnedOnly, parentId: null, search: debouncedSearch, deleted: trash, expandedIds: [...expanded].sort(), revealId, foldersOnly: false });
  const pinned = useCloudDocumentList("cloud-documents-pinned", { allDocuments: false, kind: null, pinnedOnly: true, parentId: null, search: "", deleted: false, expandedIds: null, revealId: null, foldersOnly: false }, { enabled: pinnedExpanded, version: homeVersion });
  const pinnedScroll = useRef<HTMLDivElement>(null);
  const pinnedRows = pinned.data?.entries ?? [];
  const pinnedVirtual = useVirtualizer({ count: pinnedRows.length, getScrollElement: () => pinnedScroll.current, estimateSize: () => CLOUD_LIST_ROW_HEIGHT, gap: CLOUD_LIST_ROW_GAP, overscan: 4, getItemKey: index => pinnedRows[index]!.id, enabled: pinnedExpanded });
  useCloudListViewport(pinned, pinnedScroll, pinnedVirtual.getVirtualItems().at(-1)?.index, CLOUD_LIST_ROW_HEIGHT + CLOUD_LIST_ROW_GAP, pinnedExpanded);
  const notifyError = (error: unknown) => toast.error(cloudErrorMessage(error), { className: severeToastClassName, ...(error instanceof CloudDocumentError && error.detail.code === "cloud_document.sync_not_configured" ? { action: { label: "打开同步设置", onClick: () => navigate("/settings/sync") } } : {}) });
  const flush = useCallback((commitEditing = true): Promise<void> => {
    if (snapshotFlush.current) return commitEditing && !snapshotFlushCommits.current ? snapshotFlush.current.then(() => flush(true)) : snapshotFlush.current;
    snapshotFlushCommits.current = commitEditing;
    if (timer.current) { clearTimeout(timer.current); timer.current = null; }
    firstDirtyAt.current = null;
    const current = sessionRef.current;
    const task = Promise.resolve().then(async () => {
      if (current?.document.meta.kind === "markdown" && markdownRef.current && !current.document.waitingForSync) current.update(markdownRef.current.flush());
      if (current && isSnapshotDocument(current.document.meta) && snapshotRef.current && !current.document.waitingForSync) {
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
    discard: () => { if (timer.current) { clearTimeout(timer.current); timer.current = null; } snapshotDirty.current = false; sessionRef.current = null; setSession(null); setSnapshotStatus(""); setMetrics(null); },
  } : null);
  const run = async (action: () => Promise<void>, protect = false) => {
    if (busyRef.current) return;
    busyRef.current = true; setBusy(true);
    try { if (protect) await protection.request(["/files/drafts"], action); else { await flush(); await action(); } }
    catch (error) { notifyError(error); }
    finally { busyRef.current = false; if (mounted.current) setBusy(false); }
  };
  const activate = (document: CloudDocument) => {
    const next = new DocumentSaveSession(document, (request) => cloudData(commands.saveCloudDocument(request)), () => {
      if (mounted.current && sessionRef.current === next) renderStatus((value) => value + 1);
    });
    snapshotDirty.current = false; firstDirtyAt.current = null; setSnapshotStatus("");
    sessionRef.current = next; setSession(next); setGeneration((value) => value + 1); setMetrics(null); setTextHistory({ canUndo: false, canRedo: false });
    setSelectedFolderId(null);
  };
  activateRef.current = activate;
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
    setRevealId(meta.id);
    setSelectedFolderId(meta.id);
    setExpanded(current => {
      const next = new Set(current);
      if (next.has(meta.id)) next.delete(meta.id);
      else if (next.size < 2_000) next.add(meta.id);
      else toast.warning("最多同时展开 2,000 个目录，请先折叠部分目录");
      return next;
    });
  };
  const locate = (meta: CloudDocumentMeta, ancestors?: string[]) => {
    // Discard unrelated expansions to keep reveal paths within the expansion budget.
    setExpanded(new Set(ancestors ?? list.data?.ancestors[meta.id] ?? []));
    setLibraryExpanded(true); setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); setRevealId(meta.id);
  };
  const open = (meta: CloudDocumentMeta, ancestors?: string[]) => {
    if (meta.kind === "document" || meta.kind === "slides") { toast.info("此文档类型已停用，可从更多菜单导出原始快照备份"); return; }
    void run(async () => {
      if (meta.kind === "folder") {
        if (meta.deleted) { toast.info("请先恢复文件夹后查看内容"); return; }
        await cloudData(commands.readCloudDocument(meta.id));
        const ids = [...(ancestors ?? list.data?.ancestors[meta.id] ?? []), meta.id];
        const names = (pinned.data?.paths[meta.id] ?? list.data?.paths[meta.id] ?? meta.name).split(" / ");
        setHomeLocation(ids.map((id, index) => ({ id, name: names[index] ?? list.data?.entries.find(item => item.id === id)?.name ?? meta.name })));
        sessionRef.current = null; setSession(null); locate(meta, ancestors); setSelectedFolderId(meta.id); setExpanded(current => new Set([...current, meta.id])); setHomeVersion(value => value + 1); return;
      }
      const document = await cloudData(commands.readCloudDocument(meta.id));
      const ids = ancestors ?? list.data?.ancestors[meta.id] ?? pinned.data?.ancestors[meta.id] ?? homeLocation.map(folder => folder.id);
      const names = (list.data?.paths[meta.id] ?? pinned.data?.paths[meta.id] ?? "").split(" / ");
      setHomeLocation(ids.map((id, index) => ({ id, name: names[index] || homeLocation.find(folder => folder.id === id)?.name || "文件夹" })));
      activate(document);
    }, true);
  };
  const beginCreate = (kind: CloudDocumentKind, parentId: string | null) => { setName(kind === "folder" ? "新建文件夹" : kind === "markdown" ? "新建文档.md" : kind === "board" ? "新建画板.drawnix" : kind === "sheet" ? "新建表格.univer.json" : "新建文档.txt"); setNameAction({ type: "create", kind, parentId }); };
  const refresh = async () => { await list.refetch({ throwOnError: true }); setHomeVersion(value => value + 1); };
  const submitName = (nextName: string) => run(async () => {
    if (!nameAction) return;
    if (nameAction.type === "create") {
      const document = await cloudData(commands.createCloudDocument({ parentId: nameAction.parentId, name: nextName, kind: nameAction.kind }));
      if (document.meta.kind === "folder") setSelectedFolderId(document.meta.id);
      else activate(document);
      setSearch(""); setDebouncedSearch(""); setPinnedOnly(false);
      setExpanded(new Set([...(list.data?.ancestors[nameAction.parentId ?? ""] ?? []), ...(nameAction.parentId ? [nameAction.parentId] : [])]));
      setRevealId(document.meta.id);
    } else {
      const target = sessionRef.current?.document.meta.id === nameAction.target.id ? sessionRef.current.document.meta : nameAction.target;
      const document = await cloudData(commands.changeCloudDocument({ id: target.id, expectedRevision: target.revision, change: { type: "rename", value: nextName } }));
      if (sessionRef.current?.document.meta.id === target.id) activate(document);
      setHomeLocation(path => path.map(folder => folder.id === target.id ? { id: folder.id, name: document.meta.name } : folder));
    }
    setNameAction(null); showSaveSuccessToast("已保存"); await refresh();
  });
  const mutate = (target: CloudDocumentMeta, type: "trash" | "restore") => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    await cloudData(commands.changeCloudDocument({ id: current.id, expectedRevision: current.revision, change: { type } }));
    if (sessionRef.current?.document.meta.id === current.id || (current.kind === "folder" && type === "trash")) { sessionRef.current = null; setSession(null); }
    if (current.kind === "folder" && type === "trash") { setSelectedFolderId(null); setExpanded(new Set()); setRevealId(null); setHomeLocation(path => { const index = path.findIndex(folder => folder.id === current.id); return index < 0 ? path : path.slice(0, index); }); }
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
  const setFolderColor = (target: CloudDocumentMeta, color: CloudFolderColor | null) => run(async () => {
    const current = sessionRef.current?.document.meta.id === target.id ? sessionRef.current.document.meta : target;
    const document = await cloudData(commands.changeCloudDocument({ id: current.id, expectedRevision: current.revision, change: { type: "folderColor", value: color } }));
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
    if (action.type === "trash") { sessionRef.current = null; setSession(null); setHomeLocation([]); setSelectedFolderId(null); }
    else if (action.type === "move" && sessionRef.current) activate(await cloudData(commands.readCloudDocument(sessionRef.current.document.meta.id)));
    await refresh();
  });
  const batchButton = (meta?: CloudDocumentMeta) => <button className="icon-button" title="批量管理" aria-label={meta ? `批量管理 ${meta.name}` : "批量管理"} disabled={busy || trash} onClick={() => beginBatch(meta)}><ListChecks size={15} /></button>;
  const finishImport = async (document: CloudDocument, parentId: string | null) => {
    activate(document);
    setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); setTrash(false);
    setExpanded(new Set([...(list.data?.ancestors[parentId ?? ""] ?? []), ...(parentId ? [parentId] : [])]));
    setRevealId(document.meta.id);
    showSaveSuccessToast("已导入到本地"); await refresh();
  };
  const importDocument = (parentId: string | null = null, asText = false) => run(async () => {
    let imported = await cloudData(commands.importCloudDocument({ parentId, asText, spreadsheet: null }));
    if (!imported) return;
    if (imported.type === "spreadsheet") {
      const converted = await convertSpreadsheet({ type: "import", name: imported.value.name, bytes: Uint8Array.from(imported.value.bytes) }, conversionOwner.current.signal);
      if (converted.type !== "import") throw new Error("表格转换结果无效");
      imported = await cloudData(commands.importCloudDocument({ parentId, asText: false, spreadsheet: { name: imported.value.name.replace(/\.[^.]+$/i, ".univer.json"), content: converted.content } }));
    }
    if (!imported || imported.type !== "document") throw new Error("表格导入未完成");
    await finishImport(imported.value, parentId);
  }, true);
  const uploadDocuments = (parentId: string | null, directory: boolean) => run(async () => {
    const channel = new Channel<CloudUploadProgress>();
    let started = false;
    channel.onmessage = progress => {
      if (!mounted.current) return;
      if (!started) { started = true; setUploadVisible(true); }
      setUpload(previous => ({ progress, items: progress.item ? [...(progress.completed === 1 ? [] : previous?.items ?? []), progress.item] : [], running: true, error: null }));
    };
    try {
      const report = await cloudData(commands.uploadCloudDocuments({ parentId, directory }, channel));
      if (report && mounted.current) {
        if (!started) setUploadVisible(true);
        setUpload({ progress: report.progress, items: report.items, running: false, error: null });
        setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); setTrash(false);
        if (parentId) setExpanded(current => new Set([...current, parentId]));
      }
    } catch (error) {
      if (mounted.current) {
        setUploadVisible(true);
        setUpload(previous => ({ progress: started && previous ? previous.progress : { total: 0, completed: 0, uploaded: 0, failed: 0, totalBytes: 0, uploadedBytes: 0, item: null }, items: started ? previous?.items ?? [] : [], running: false, error: cloudErrorMessage(error) }));
      }
      throw error;
    } finally {
      channel.onmessage = () => {};
      await refresh();
    }
  }, true);
  const convertUploadedSpreadsheet = (meta: CloudDocumentMeta) => run(async () => {
    const original = await cloudData(commands.readCloudDocument(meta.id));
    if (original.meta.kind !== "binary" || original.meta.revision !== meta.revision || original.meta.deleted || original.waitingForSync) throw new Error("文件已改变，请重新打开后转换");
    const bytes = Uint8Array.from(atob(original.content), character => character.charCodeAt(0));
    const converted = await convertSpreadsheet({ type: "import", name: meta.name, bytes }, conversionOwner.current.signal);
    if (converted.type !== "import") throw new Error("表格转换结果无效");
    const imported = await cloudData(commands.importCloudDocument({ parentId: meta.parentId, asText: false, spreadsheet: { name: meta.name.replace(/\.[^.]+$/i, ".univer.json"), content: converted.content } }));
    if (!imported || imported.type !== "document") throw new Error("表格副本未创建");
    await finishImport(imported.value, meta.parentId);
  });
  const exportDocument = (meta: CloudDocumentMeta, format?: CloudSpreadsheetFormat) => run(async () => {
    const current = sessionRef.current?.document.meta.id === meta.id ? sessionRef.current.document.meta : meta;
    let converted = null;
    if (format) {
      const document = await cloudData(commands.readCloudDocument(current.id));
      if (document.meta.revision !== current.revision) throw new Error("文档已改变，请重新导出");
      const activeSheetId = sessionRef.current?.document.meta.id === meta.id ? snapshotRef.current?.activeSheetId?.() : undefined;
      const result = await convertSpreadsheet({ type: "export", content: document.content, format, ...(activeSheetId ? { activeSheetId } : {}) }, conversionOwner.current.signal);
      if (result.type !== "export") throw new Error("表格转换结果无效");
      converted = { format, bytes: Array.from(result.bytes) };
    }
    if (await cloudData(commands.exportCloudDocument({ id: current.id, expectedRevision: current.revision, converted }))) toast.success("已导出文件");
    setExportTarget(null);
  });
  const synchronize = async () => {
    if (syncingRef.current || busyRef.current) return;
    syncingRef.current = true;
    setSyncing(true); setSyncProgress({ percent: 0, phase: "准备同步" });
    const channel = new Channel<CloudSyncProgress>();
    channel.onmessage = progress => { if (mounted.current) setSyncProgress(progress); };
    try {
      await flush();
      let report;
      try { report = await cloudData(commands.syncCloudDocuments(channel)); }
      finally {
        const currentSession = sessionRef.current;
        await refresh();
        if (currentSession) {
          const current = await cloudData(commands.readCloudDocument(currentSession.document.meta.id));
          // A long sync must not remount an editor containing newer local input.
          if (sessionRef.current === currentSession && !currentSession.dirty && !snapshotDirty.current && !snapshotRef.current?.hasPendingChanges() && !markdownRef.current?.hasPendingChanges()) {
            if (current.meta.deleted) { sessionRef.current = null; setSession(null); }
            else if (current.meta.revision !== currentSession.document.meta.revision || current.waitingForSync !== currentSession.document.waitingForSync) activate(current);
          }
        }
      }
      toast.success(`同步完成：上传 ${report.uploaded}，下载 ${report.downloaded}${report.conflicts ? `，保留 ${report.conflicts} 项冲突内容` : ""}`);
    } catch (error) { notifyError(error); }
    finally { channel.onmessage = () => {}; syncingRef.current = false; if (mounted.current) setSyncing(false); }
  };
  const newMenu = (parentId: string | null = null, labelled = false) => <DropdownMenu>
    <DropdownMenuTrigger asChild><button className={labelled ? "cloud-documents-home__action cloud-documents-home__action--primary" : "icon-button"} title="新建" aria-label={parentId ? "在此文件夹新建" : "新建"} disabled={busy || trash}><FilePlus2 size={16} />{labelled && <>新建<ChevronDown size={14} /></>}</button></DropdownMenuTrigger>
    <DropdownMenuContent className="cloud-documents__scroll-surface" align="end">
      <DropdownMenuSub>
        <DropdownMenuSubTrigger><Upload size={15} />本地上传</DropdownMenuSubTrigger>
        <DropdownMenuSubContent className="cloud-documents__scroll-surface">
          <DropdownMenuItem onSelect={() => void uploadDocuments(parentId, false)}><Upload size={15} />上传文件</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void uploadDocuments(parentId, true)}><FolderOpen size={15} />上传文件夹</DropdownMenuItem>
        </DropdownMenuSubContent>
      </DropdownMenuSub>
      <DropdownMenuItem onSelect={() => beginCreate("folder", parentId)}><FolderPlus size={15} />新建文件夹</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("sheet", parentId)}><VscodeFileIcon name="workbook.xlsx" isDirectory={false} size={15} />表格</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("board", parentId)}><PencilRuler size={15} />画板</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("markdown", parentId)}><FileText size={15} />Markdown</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => beginCreate("text", parentId)}><FileText size={15} />其他</DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>;
  const sheetExportItems = (meta: CloudDocumentMeta, menu: "context" | "dropdown") => {
    const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
    return <>{(["xlsx", "xls", "csv"] as const).map(format => <Item key={format} disabled={busy} onSelect={() => setExportTarget({ meta, format })}>导出 {format.toUpperCase()}{format === "csv" ? "（当前工作表）" : ""}</Item>)}<Item disabled={busy} onSelect={() => void exportDocument(meta)}>导出原始快照</Item></>;
  };
  const sheetExportMenu = (meta: CloudDocumentMeta, menu: "context" | "dropdown") => menu === "context"
    ? <ContextMenuSub><ContextMenuSubTrigger disabled={busy}><Download size={14} />导出表格</ContextMenuSubTrigger><ContextMenuSubContent className="cloud-documents__scroll-surface">{sheetExportItems(meta, menu)}</ContextMenuSubContent></ContextMenuSub>
    : <DropdownMenuSub><DropdownMenuSubTrigger disabled={busy}><Download size={14} />导出表格</DropdownMenuSubTrigger><DropdownMenuSubContent className="cloud-documents__scroll-surface">{sheetExportItems(meta, menu)}</DropdownMenuSubContent></DropdownMenuSub>;
  const documentActions = (meta: CloudDocumentMeta, menu: "context" | "dropdown") => {
    const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
    return <>
                {meta.deleted ? <Item disabled={busy} onSelect={() => void mutate(meta, "restore")}><Undo2 size={14} />恢复</Item> : <>
                  {(!!debouncedSearch || pinnedOnly) && <Item onSelect={() => locate(meta)}>在文档树中定位</Item>}
                  <Item disabled={busy} onSelect={() => { setName(meta.name); setNameAction({ type: "rename", target: meta }); }}><Pencil size={14} />重命名</Item>
                  {meta.kind === "folder" && (menu === "context" ? <ContextMenuSub><ContextMenuSubTrigger><Palette size={14} />颜色</ContextMenuSubTrigger><ContextMenuSubContent className="cloud-documents__scroll-surface">{folderColors.map(color => <ContextMenuItem key={color.label} onSelect={() => void setFolderColor(meta, color.value)}><span className="cloud-documents__color-dot" data-folder-color={color.value ?? "amber"} />{color.label}{(meta.folderColor ?? null) === color.value && " ✓"}</ContextMenuItem>)}</ContextMenuSubContent></ContextMenuSub> : <DropdownMenuSub><DropdownMenuSubTrigger><Palette size={14} />颜色</DropdownMenuSubTrigger><DropdownMenuSubContent className="cloud-documents__scroll-surface">{folderColors.map(color => <DropdownMenuItem key={color.label} onSelect={() => void setFolderColor(meta, color.value)}><span className="cloud-documents__color-dot" data-folder-color={color.value ?? "amber"} />{color.label}{(meta.folderColor ?? null) === color.value && " ✓"}</DropdownMenuItem>)}</DropdownMenuSubContent></DropdownMenuSub>)}
                  {meta.kind === "sheet" ? sheetExportMenu(meta, menu) : meta.kind !== "folder" && <Item disabled={busy} onSelect={() => void exportDocument(meta)}><Download size={14} />导出文件</Item>}
                  <Item disabled={busy} onSelect={() => void copyDocument(meta)}><Copy size={14} />创建副本</Item>
                  <CloudMoveMenu menu={menu} excluded={new Set([meta.id])} disabled={busy} onMove={parentId => void moveDocument(meta, parentId)} />
                  <Item disabled={busy} onSelect={() => void togglePinned(meta)}>{meta.pinned ? <PinOff size={14} /> : <Pin size={14} />}{meta.pinned ? "取消置顶" : "置顶"}</Item>
                  <Item variant="destructive" disabled={busy} onSelect={() => setDeleteTarget(meta)}><Trash2 size={14} />移入回收站</Item>
                </>}
              </>;
  };
  const navigateHome = (path: CloudFolderBreadcrumb[]) => void run(async () => {
    const folder = path.at(-1);
    if (folder) await cloudData(commands.readCloudDocument(folder.id));
    sessionRef.current = null; setSession(null); setHomeLocation(path); setSelectedFolderId(folder?.id ?? null); setMetrics(null); setSnapshotStatus(""); setSearch(""); setDebouncedSearch(""); setExpanded(new Set(path.map(item => item.id))); setRevealId(folder?.id ?? null); setHomeVersion(value => value + 1);
  }, true);
  const showHome = () => void run(async () => { sessionRef.current = null; setSession(null); setTrash(false); setHomeLocation([]); setSelectedFolderId(null); setMetrics(null); setSnapshotStatus(""); setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); setHomeVersion(value => value + 1); }, true);
  const backToDocuments = () => void run(async () => { sessionRef.current = null; setSession(null); setSelectedFolderId(homeLocation.at(-1)?.id ?? null); setMetrics(null); setSnapshotStatus(""); setHomeVersion(value => value + 1); }, true);
  const chooseLibrary = () => void run(async () => {
    const selected = await cloudData(commands.chooseCloudLibrary());
    if (selected) { setHomeLocation([]); setSelection(new Map()); setBatch(false); pendingBatch.current = null; sessionRef.current = null; setSession(null); setExpanded(new Set()); setRevealId(null); setSearch(""); setDebouncedSearch(""); setPinnedOnly(false); await refresh(); }
  });
  const homeToolbar = (parentId: string | null) => <>{newMenu(parentId, true)}
    <button className="cloud-documents-home__action" disabled={busy || syncing} onClick={chooseLibrary}><FolderOpen size={17} />选择文档库</button>
    <button className="cloud-documents-home__action" disabled={busy} onClick={() => void run(async () => { setTrash(!trash); setHomeLocation([]); setBatch(false); setSelection(new Map()); pendingBatch.current = null; setPinnedOnly(false); setExpanded(new Set()); setRevealId(null); })}><Trash2 size={17} />{trash ? "返回文档库" : "回收站"}</button>
  </>;
  return <section className="cloud-documents" aria-label="云文档">
    {statusTargets && session && createPortal(<span role="status">{syncing ? "正在同步云文档…" : session.document.waitingForSync ? "等待同步文件到齐，当前版本只读" : snapshotDirty.current && session.state === "saved" ? labels.dirty : labels[session.state]}</span>, statusTargets.left)}
    {statusTargets && upload && createPortal(<button className="cloud-upload-status" title="查看上传任务" onClick={() => setUploadVisible(true)}><Upload size={13} />{upload.running ? `上传 ${upload.progress.completed}/${upload.progress.total}` : upload.error || upload.progress.failed ? "上传未全部完成" : `已上传 ${upload.progress.uploaded} 个任务`}</button>, statusTargets.right)}
    {statusTargets && snapshotStatus && isSnapshotDocument(session?.document.meta) && createPortal(<span>{snapshotStatus}</span>, statusTargets.right)}
    {statusTargets && session && metrics && session.document.meta.kind === "text" && createPortal(<span>行 {metrics.row}，列 {metrics.column} · {metrics.length} 字符 · {session.document.meta.encoding}</span>, statusTargets.right)}

    <ResizablePanelGroup orientation="horizontal" className="cloud-documents__layout">
      <ResizablePanel id="cloud-documents-sidebar" defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
        <DndContext sensors={sensors} collisionDetection={cloudDropCollision} accessibility={{ screenReaderInstructions: { draggable: "使用指针拖入目录；键盘请在文档树中按 Shift+F10 打开菜单，再选择移动到。" } }}
          onDragStart={event => setDraggingMeta((event.active.data.current?.meta as CloudDocumentMeta | undefined) ?? null)}
          onDragCancel={() => setDraggingMeta(null)}
          onDragEnd={event => {
            setDraggingMeta(null);
            const meta = event.active.data.current?.meta as CloudDocumentMeta | undefined;
            const destination = event.over?.data.current;
            if (!meta || !destination || !("parentId" in destination) || busy || trash) return;
            const ancestors = list.data?.ancestors[meta.id] ?? [];
            const parentId = typeof destination.parentId === "string" ? destination.parentId : null;
            if (parentId === meta.parentId || parentId === meta.id || (parentId && list.data?.ancestors[parentId]?.includes(meta.id))) return;
            const rules = selectionState(meta.id, ancestors, selection) !== false ? selection : new Map([[meta.id, { id: meta.id, name: meta.name, expectedRevision: meta.revision, selected: true, ancestors }]]);
            void executeBatch({ type: "move", value: parentId }, rules);
          }}>
        <aside className="cloud-documents__sidebar">
          <header><strong>云文档</strong><div><button type="button" className="icon-button" aria-label="同步" title={syncing ? "正在同步…" : "同步"} disabled={busy || syncing || list.isFetching} onClick={() => void synchronize()}><RefreshCw className={syncing ? "is-spinning" : undefined} size={16} /></button><button type="button" className="icon-button" aria-label="同步设置" title="同步设置" disabled={busy || syncing} onClick={() => void run(async () => { navigate("/settings/sync"); }, true)}><Settings2 size={16} /></button></div></header>

          <label className="search-field cloud-documents__search"><Search size={16} aria-hidden="true" /><input aria-label="搜索文档" disabled={busy} value={search} placeholder="搜索文档名称或路径" onChange={(event) => { setSearch(event.target.value); setRevealId(null); }} />{search && <button type="button" className="icon-button cloud-documents__search-clear" aria-label="清空文档搜索" title="清空搜索" disabled={busy} onClick={event => { setSearch(""); setDebouncedSearch(""); setRevealId(null); event.currentTarget.closest("label")?.querySelector("input")?.focus(); }}><X size={14} /></button>}</label>
          <button className="cloud-documents__home-link" aria-current={!session && !selectedFolderId ? "page" : undefined} disabled={busy} onClick={showHome}><Home size={19} />主页</button>
          <Collapsible.Root open={pinnedExpanded} onOpenChange={setPinnedExpanded} className="cloud-documents__pinned">
            <Collapsible.Trigger className="cloud-documents__section-toggle"><ChevronDown size={14} />置顶文档</Collapsible.Trigger>
            <Collapsible.Content className="cloud-documents__pinned-list" ref={pinnedScroll}>
              {pinned.isPending && <p>正在读取置顶文档…</p>}
              {pinned.isError && <button onClick={() => void pinned.refetch()}>{cloudErrorMessage(pinned.error)} · 重试</button>}
              <div className="cloud-documents__pinned-rows" style={{ height: pinnedVirtual.getTotalSize() }}>{pinnedVirtual.getVirtualItems().map(item => { const meta = pinnedRows[item.index]!; return <div className="cloud-documents__pinned-row" key={meta.id} style={{ transform: `translateY(${item.start}px)` }}>
                <button className="cloud-documents__row" aria-current={session?.document.meta.id === meta.id ? "page" : undefined} disabled={busy} onClick={() => open(meta, pinned.data?.ancestors[meta.id])} title={meta.name}><CloudDocumentIcon kind={meta.kind} name={meta.name} folderColor={meta.folderColor} /><span className="cloud-documents__row-label">{documentDisplayName(meta)}</span></button>
                <button className="cloud-documents__pin-button" aria-label={`取消置顶 ${meta.name}`} title="取消置顶" disabled={busy} onClick={() => void togglePinned(meta)}><Pin size={13} /></button>
                <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button cloud-documents__more" aria-label={`${meta.name} 更多`} disabled={busy}><MoreHorizontal size={16} /></button></DropdownMenuTrigger><DropdownMenuContent className="cloud-documents__scroll-surface" align="end">{documentActions(meta, "dropdown")}</DropdownMenuContent></DropdownMenu>
              </div>; })}</div>
            </Collapsible.Content>
          </Collapsible.Root>
          <Collapsible.Root open={libraryExpanded} onOpenChange={setLibraryExpanded} className="cloud-documents__library">
            <div className="cloud-documents__section-heading"><CloudTreeRoot><Collapsible.Trigger className="cloud-documents__section-toggle"><ChevronDown size={14} />我的文档库</Collapsible.Trigger></CloudTreeRoot><div>{newMenu()}{batchButton()}</div></div>
            <Collapsible.Content className="cloud-documents__library-content">
          <nav className="cloud-documents__list" aria-label="文档列表">
            {list.isPending && <p>正在读取文档库…</p>}
            {list.isError && <p role="alert">{cloudErrorMessage(list.error)}<button className="icon-button" aria-label="重试" onClick={() => void list.refetch()}><RefreshCw size={14} /></button>{list.error instanceof CloudDocumentError && list.error.detail.code === "cloud_document.index_failed" && <button disabled={busy} onClick={() => void synchronize()}>从同步获取</button>}</p>}
            {list.data?.entries.length === 0 && <p>{search ? "没有匹配的文档" : trash ? "回收站为空" : "此目录为空"}</p>}
            {list.data && <CloudDocumentTree batch={batch} selection={selection} onSelect={select} page={list.data} query={list} expanded={expanded} flat={trash || pinnedOnly || !!debouncedSearch} activeId={selectedFolderId ?? session?.document.meta.id} busy={busy || list.isFetching}
              revealId={revealId} onToggle={toggle} onTogglePin={meta => void togglePinned(meta)} onOpen={open} onReveal={setRevealId} folderActions={meta => !trash && <>{newMenu(meta.id)}{batchButton(meta)}</>} actions={documentActions} />}
          </nav>
            </Collapsible.Content>
          </Collapsible.Root>
          {batch && <div className="cloud-documents__batch" role="toolbar" aria-label="批量操作">
            <span>{selection.size ? "已选择项目" : "请选择项目"}</span>
            <button className="icon-button" title="批量副本" aria-label="批量副本" disabled={busy || !selection.size} onClick={() => void executeBatch({ type: "copy" })}><Copy size={15} /></button>
            <DropdownMenu open={batchMoveOpen} onOpenChange={setBatchMoveOpen}><DropdownMenuTrigger asChild><button className="icon-button" title="批量移动" aria-label="批量移动" disabled={busy || !selection.size}><MoveRight size={15} /></button></DropdownMenuTrigger><DropdownMenuContent className="cloud-documents__scroll-surface"><CloudMoveMenu menu="dropdown" excluded={new Set([...selection.values()].filter(rule => rule.selected && selectionState(rule.id, rule.ancestors, selection) === true).map(rule => rule.id))} disabled={busy} onMove={parentId => { setBatchMoveOpen(false); void executeBatch({ type: "move", value: parentId }); }} /></DropdownMenuContent></DropdownMenu>
            <button className="icon-button" title="批量删除" aria-label="批量删除" disabled={busy || !selection.size} onClick={() => setConfirmBatchDelete(true)}><Trash2 size={15} /></button>
            <button className="icon-button" title="退出批量管理" aria-label="退出批量管理" disabled={busy} onClick={() => { setBatch(false); setSelection(new Map()); pendingBatch.current = null; }}><X size={15} /></button>
          </div>}
          {syncing && <div className="cloud-documents__sync-progress" role="progressbar" aria-label={syncProgress.phase} aria-valuemin={0} aria-valuemax={100} aria-valuenow={syncProgress.percent} title={syncProgress.phase}>
            <span className="cloud-documents__sync-ring"><UsageRing percent={syncProgress.percent} label={syncProgress.phase} size={48} /><span>{syncProgress.percent}%</span></span><span>{syncProgress.phase}</span>
          </div>}
        </aside>
        {createPortal(<DragOverlay className="cloud-documents__drag-overlay" dropAnimation={null}>
          {draggingMeta && <div className="cloud-documents__drag-preview" aria-hidden="true"><CloudDocumentIcon kind={draggingMeta.kind} name={draggingMeta.name} folderColor={draggingMeta.folderColor} /><span className="cloud-documents__row-label">{documentDisplayName(draggingMeta)}</span></div>}
        </DragOverlay>, document.body)}
        </DndContext>
      </ResizablePanel>
      <ResizableHandle className="cloud-documents__separator" aria-label="调整云文档侧栏宽度" />
      <ResizablePanel id="cloud-documents-content" minSize="320px">
      <div className="cloud-documents__workspace">
        {session ? <><header><button type="button" className="icon-button" aria-label="返回文档列表" title="返回文档列表" disabled={busy} onClick={backToDocuments}><ChevronLeft size={16} /></button><button className="cloud-documents__title-button" title="点击重命名" disabled={busy || session.document.waitingForSync || session.document.meta.deleted} onClick={() => { setName(session.document.meta.name); setNameAction({ type: "rename", target: session.document.meta }); }}>{documentDisplayName(session.document.meta)}</button><div>{(preview || (isSpreadsheetFile(session.document.meta) && !isCsvDocument(session.document.meta))) && <span className="cloud-documents__preview-label">只读预览</span>}{!preview && !isSpreadsheetFile(session.document.meta) && !isSnapshotDocument(session.document.meta) && session.document.meta.kind !== "markdown" && session.document.meta.kind !== "binary" && <><button type="button" className="icon-button" title="搜索和替换（Ctrl+F）" aria-label="搜索和替换" disabled={busy || session.document.waitingForSync} onClick={() => textEditorRef.current?.openSearch()}><Search size={16} /></button><button className="icon-button" title="撤销（Ctrl+Z）" aria-label="撤销" disabled={busy || session.document.waitingForSync || session.document.meta.deleted || !textHistory.canUndo} onClick={() => textEditorRef.current?.undo()}><Undo2 size={16} /></button><button className="icon-button" title="重做（Ctrl+Y）" aria-label="重做" disabled={busy || session.document.waitingForSync || session.document.meta.deleted || !textHistory.canRedo} onClick={() => textEditorRef.current?.redo()}><Redo2 size={16} /></button></>}{isSpreadsheetFile(session.document.meta) && !isCsvDocument(session.document.meta) && session.document.meta.kind === "binary" && <button type="button" className="icon-button" aria-label="转为可编辑表格" title="转为可编辑表格副本" disabled={busy || session.document.waitingForSync || session.document.meta.deleted} onClick={() => void convertUploadedSpreadsheet(session.document.meta)}><FilePlus2 size={16} /></button>}{session.document.meta.kind === "sheet" ? <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button" title="导出表格" aria-label="导出表格" disabled={busy || session.document.waitingForSync || session.document.meta.deleted}><Download size={16} /></button></DropdownMenuTrigger><DropdownMenuContent className="cloud-documents__scroll-surface" align="end">{sheetExportItems(session.document.meta, "dropdown")}</DropdownMenuContent></DropdownMenu> : <button className="icon-button" title="导出文件" aria-label="导出文件" disabled={busy || session.document.waitingForSync || session.document.meta.deleted} onClick={() => void exportDocument(session.document.meta)}><Download size={16} /></button>}<button className="icon-button" title="保存（Ctrl+S）" aria-label="保存" disabled={busy || session.document.waitingForSync || !!preview || (isSpreadsheetFile(session.document.meta) && !isCsvDocument(session.document.meta)) || (session.document.meta.kind === "binary" && !isCsvDocument(session.document.meta))} onClick={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })}><Save size={16} /></button></div></header>
          {preview ? <div className="cloud-documents__preview"><FileContentPreview key={generation} name={session.document.meta.name} {...preview} /></div> : isSpreadsheetFile(session.document.meta) ? <Suspense fallback={<p>正在加载表格…</p>}><CsvEditor key={generation} ref={snapshotRef} name={session.document.meta.name} binary={session.document.meta.kind === "binary"} content={session.document.content} readOnly={session.document.waitingForSync || session.document.meta.deleted} disabled={busy} onDirty={nativeDirty} onPending={nativePending} onSave={() => run(async () => { showSaveSuccessToast("已保存到本地"); })} onError={notifyError} onStatus={setSnapshotStatus} /></Suspense> : session.document.meta.kind === "binary" ? <div className="cloud-documents__empty"><CloudDocumentIcon kind="binary" name={session.document.meta.name} /><strong>{session.document.meta.name}</strong><p>文件已保存，可导出原文件。</p><button className="cloud-documents-home__action cloud-documents-home__action--primary" disabled={busy || session.document.waitingForSync || session.document.meta.deleted} onClick={() => void exportDocument(session.document.meta)}><Download size={16} />导出原文件</button></div> : session.document.meta.kind === "document" || session.document.meta.kind === "slides" ? <p role="status">此文档类型已停用，可从文件菜单导出原始快照备份。</p> : session.document.meta.kind === "sheet" ? <Suspense fallback={<p>正在加载表格…</p>}><SheetEditor key={generation} ref={snapshotRef} content={session.document.content} readOnly={session.document.waitingForSync || session.document.meta.deleted} disabled={busy} onDirty={nativeDirty} onPending={nativePending} onSave={() => run(async () => { showSaveSuccessToast("已保存到本地"); })} onError={notifyError} onStatus={setSnapshotStatus} /></Suspense> : session.document.meta.kind === "board" ? <Suspense fallback={<p>正在加载画板…</p>}><BoardEditor key={generation} ref={snapshotRef} content={session.document.content} readOnly={session.document.waitingForSync || session.document.meta.deleted} disabled={busy} onDirty={nativeDirty} onOpen={() => importDocument(session.document.meta.parentId)} onSave={() => run(async () => { showSaveSuccessToast("已保存到本地"); })} onError={notifyError} onStatus={setSnapshotStatus} /></Suspense> : session.document.meta.kind === "markdown" ? <Suspense fallback={<p>正在加载 Markdown…</p>}><MarkdownEditor key={generation} editorRef={markdownRef} value={session.content} onChange={update} onSave={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })} disabled={session.document.waitingForSync || session.document.meta.deleted || busy} /></Suspense> : <TextCodeEditor appearance="document" preserveLineEndings showHistoryInMenu={false} key={generation} ref={textEditorRef} ariaLabel={`${session.document.meta.name} 文本编辑器`} fileName={session.document.meta.name} initialValue={session.document.content} onChange={update} onMetricsChange={setMetrics} onHistoryChange={(canUndo, canRedo) => setTextHistory(previous => previous.canUndo === canUndo && previous.canRedo === canRedo ? previous : { canUndo, canRedo })} onSave={() => void run(async () => { showSaveSuccessToast("已保存到本地"); })} readOnly={session.document.waitingForSync || session.document.meta.deleted || busy} maxLength={2 * 1024 * 1024} />}
        </> : <CloudDocumentsHome key={String(trash)} search={debouncedSearch} trash={trash} busy={busy} version={homeVersion} location={homeLocation} onNavigate={navigateHome} toolbar={homeToolbar} onOpen={open} onSync={() => void synchronize()} actions={documentActions} />}
      </div>
      </ResizablePanel>
    </ResizablePanelGroup>
    {upload && uploadVisible && <CloudUploadPanel upload={upload} busy={busy} onClose={() => setUploadVisible(false)} onOpen={open} />}
    <TextEntryDialog open={nameAction !== null} title={nameAction?.type === "rename" ? "重命名" : "新建"} label="名称" initialValue={name} maxLength={160} confirmLabel="保存" pending={busy} onOpenChange={open => { if (!open) setNameAction(null); }} onConfirm={submitName} />
    <ConfirmDialog open={exportTarget !== null} title={`导出 ${exportTarget?.format.toUpperCase() ?? ""}`} description={exportTarget?.format === "csv" ? "仅导出当前工作表的显示值，不保留公式、合并单元格、样式、筛选规则和条件格式；未打开的表格导出第一张工作表。" : exportTarget?.format === "xls" ? "导出所有工作表，公式转为当前计算值。字体、颜色、图表、图片、筛选规则和条件格式不保留；需要公式时请选择 XLSX。" : "导出所有工作表并保留普通公式、数值格式、合并单元格及行列尺寸。字体、颜色、图表、图片、筛选规则和条件格式不保留；完整编辑内容请另存原始快照。"} confirmLabel="导出" confirmVariant="primary" pending={busy} onOpenChange={open => { if (!open) setExportTarget(null); }} onConfirm={() => exportTarget ? exportDocument(exportTarget.meta, exportTarget.format) : undefined} />
    <ConfirmDialog open={confirmBatchDelete} title="批量移入回收站" description="将选中项目及其已选子项移入回收站？未选子项会保留。" pending={busy} onOpenChange={setConfirmBatchDelete} onConfirm={() => executeBatch({ type: "trash" })} />
    <ConfirmDialog open={batchReport !== null} title="批量操作结果" description={<span className="cloud-documents__batch-report cloud-documents__scroll-surface">{batchReport?.items.map(item => <span key={item.id}>{item.name}：{item.error ? item.error.message : "已完成"}</span>)}</span>} confirmLabel="确认" confirmVariant="primary" onOpenChange={open => { if (!open) setBatchReport(null); }} onConfirm={() => setBatchReport(null)} />
    <ConfirmDialog open={deleteTarget !== null} title="移入回收站" description={`将“${deleteTarget?.name ?? ""}”移入回收站？可恢复此项目及其子项。`} pending={busy} onOpenChange={(open) => { if (!open) setDeleteTarget(null); }} onConfirm={() => deleteTarget ? mutate(deleteTarget, "trash") : undefined} />
  </section>;
}
