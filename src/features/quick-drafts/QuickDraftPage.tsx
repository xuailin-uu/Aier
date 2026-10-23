import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useQuery } from "@tanstack/react-query";
import {
  Check,
  CircleAlert,
  Clock3,
  FilePlus2,
  FileText,
  LoaderCircle,
  Pencil,
  Save,
  Search,
  Trash2,
} from "lucide-react";
import { useLocation } from "react-router-dom";
import { toast } from "sonner";

import {
  TextCodeEditor,
  type TextCodeEditorHandle,
  type TextEditorMetrics,
} from "../../components/editors";
import {
  ConfirmDialog,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  severeToastClassName,
  showSaveSuccessToast,
} from "../../components/ui";
import type { QuickDraft } from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { MarkdownContextMenu } from "./MarkdownContextMenu";
import type { WangMarkdownEditorHandle } from "./WangMarkdownEditor";
import { quickDraftCommandData, quickDraftErrorMessage } from "./ipc";
import {
  isMarkdownDraft,
  quickDraftEncodingLabel,
  quickDraftExtension,
  quickDraftLineEnding,
  quickDraftLineEndingLabel,
  quickDraftNameStem,
  quickDraftSearch,
} from "./model";
import "./quick-drafts.css";

const WangMarkdownEditor = lazy(() => import("./WangMarkdownEditor").then((module) => ({
  default: module.WangMarkdownEditor,
})));

type AutosaveState = "idle" | "pending" | "saving" | "saved" | "error";
type DraftExtension = "txt" | "md";
type StatusBarTargets = { left: HTMLElement; right: HTMLElement } | null;

const defaultMetrics: TextEditorMetrics = {
  column: 1,
  length: 0,
  lines: 1,
  row: 1,
  selectionLength: 0,
};

function replaceDraft(list: QuickDraft[], next: QuickDraft): QuickDraft[] {
  const found = list.some((draft) => draft.id === next.id);
  return found ? list.map((draft) => draft.id === next.id ? next : draft) : [next, ...list];
}

export function QuickDraftPage({ registerFlush }: { registerFlush?: (flush: (() => Promise<void>) | null) => void } = {}) {
  const location = useLocation();
  const codeEditorRef = useRef<TextCodeEditorHandle>(null);
  const markdownEditorRef = useRef<WangMarkdownEditorHandle>(null);
  const titleInputRef = useRef<HTMLInputElement>(null);
  const cancelRenameRef = useRef(false);
  const renameFromContextMenuRef = useRef(false);
  const autosaveTimerRef = useRef<number | null>(null);
  const latestDraftRef = useRef<QuickDraft | null>(null);
  const writesRef = useRef(new Set<Promise<QuickDraft>>());
  const [drafts, setDrafts] = useState<QuickDraft[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [nameDraft, setNameDraft] = useState("");
  const [autosaveState, setAutosaveState] = useState<AutosaveState>("idle");
  const [metrics, setMetrics] = useState(defaultMetrics);
  const [statusBarTargets, setStatusBarTargets] = useState<StatusBarTargets>(null);
  const [deleteTarget, setDeleteTarget] = useState<QuickDraft | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<"create" | "save" | "delete" | null>(null);

  const draftsQuery = useQuery({
    queryKey: ["quick-drafts"],
    queryFn: () => quickDraftCommandData(commands.listQuickDrafts()),
    retry: false,
    gcTime: Infinity,
  });

  useEffect(() => {
    if (!draftsQuery.data) return;
    setDrafts(draftsQuery.data);
    const first = draftsQuery.data[0];
    if (first) setActiveId((current) => current ?? first.id);
  }, [draftsQuery.data]);

  const createDraft = useCallback(async (extension: DraftExtension) => {
    if (busyAction) return;
    setBusyAction("create");
    try {
      let created = await quickDraftCommandData(commands.createQuickDraft());
      if (extension === "md") {
        try {
          created = await quickDraftCommandData(commands.updateQuickDraft({
            draftId: created.id,
            name: `${quickDraftNameStem(created.name)}.md`,
            content: created.content,
          }));
        } catch (error) {
          setDrafts((current) => replaceDraft(current, created));
          setActiveId(created.id);
          throw error;
        }
      }
      setDrafts((current) => replaceDraft(current, created));
      setActiveId(created.id);
      setSearch("");
    } catch (error) {
      toast.error(quickDraftErrorMessage(error), { className: severeToastClassName });
    } finally {
      setBusyAction(null);
    }
  }, [busyAction]);

  const activeDraft = useMemo(
    () => drafts.find((draft) => draft.id === activeId) ?? null,
    [activeId, drafts],
  );
  latestDraftRef.current = activeDraft;

  useEffect(() => {
    setNameDraft(activeDraft?.name ?? "");
    setMetrics(activeDraft ? {
      ...defaultMetrics,
      length: activeDraft.content.length,
      lines: activeDraft.content.split(/\r\n|\r|\n/).length,
    } : defaultMetrics);
    setAutosaveState(activeDraft ? "saved" : "idle");
  }, [activeDraft?.id]);

  useEffect(() => {
    if (!activeDraft || renamingId !== activeDraft.id) return;
    const frame = window.requestAnimationFrame(() => {
      titleInputRef.current?.focus();
      titleInputRef.current?.select();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [activeDraft?.id, renamingId]);

  useEffect(() => {
    if (location.pathname !== "/files/drafts") {
      setStatusBarTargets(null);
      return;
    }
    const left = document.getElementById("bottom-status-bar-left-slot");
    const right = document.getElementById("bottom-status-bar-right-slot");
    setStatusBarTargets(left && right ? { left, right } : null);
  }, [location.pathname]);

  const persistDraft = useCallback(async (draft: QuickDraft | null) => {
    if (!draft) return null;
    if (writesRef.current.size >= 4) {
      setAutosaveState("error");
      toast.error("草稿保存繁忙，请稍后重试", { className: severeToastClassName });
      return null;
    }
    if (autosaveTimerRef.current !== null) {
      window.clearTimeout(autosaveTimerRef.current);
      autosaveTimerRef.current = null;
    }
    setAutosaveState("saving");
    try {
      const write = quickDraftCommandData(commands.updateQuickDraft({
        draftId: draft.id,
        name: draft.name,
        content: draft.content,
      }));
      writesRef.current.add(write);
      const persisted = await write.finally(() => writesRef.current.delete(write));
      setDrafts((current) => current.map((candidate) => {
        if (candidate.id !== persisted.id) return candidate;
        return candidate.name === persisted.name && candidate.content === persisted.content
          ? persisted
          : { ...persisted, name: candidate.name, content: candidate.content, fileState: candidate.fileState };
      }));
      const latest = latestDraftRef.current;
      setAutosaveState(
        latest?.id === persisted.id
        && latest.name === persisted.name
        && latest.content === persisted.content
          ? "saved"
          : "pending",
      );
      return persisted;
    } catch (error) {
      setAutosaveState("error");
      toast.error(quickDraftErrorMessage(error), { className: severeToastClassName });
      return null;
    }
  }, []);

  useEffect(() => {
    registerFlush?.(async () => {
      markdownEditorRef.current?.flush();
      if (autosaveTimerRef.current !== null) { window.clearTimeout(autosaveTimerRef.current); autosaveTimerRef.current = null; }
      await Promise.allSettled([...writesRef.current]);
      const latest = latestDraftRef.current;
      if (latest && !await persistDraft(latest)) throw new Error("旧草稿恢复内容保存失败");
    });
    return () => registerFlush?.(null);
  }, [persistDraft, registerFlush]);

  const scheduleAutosave = useCallback((draft: QuickDraft) => {
    if (autosaveTimerRef.current !== null) window.clearTimeout(autosaveTimerRef.current);
    setAutosaveState("pending");
    autosaveTimerRef.current = window.setTimeout(() => {
      autosaveTimerRef.current = null;
      void persistDraft(draft);
    }, 350);
  }, [persistDraft]);

  useEffect(() => () => {
    markdownEditorRef.current?.flush();
    if (autosaveTimerRef.current !== null) window.clearTimeout(autosaveTimerRef.current);
    void persistDraft(latestDraftRef.current);
  }, [persistDraft]);

  useEffect(() => {
    const flushRecoveryCopy = () => {
      markdownEditorRef.current?.flush();
      void persistDraft(latestDraftRef.current);
    };
    const flushWhenHidden = () => {
      if (document.visibilityState === "hidden") flushRecoveryCopy();
    };
    window.addEventListener("blur", flushRecoveryCopy);
    document.addEventListener("visibilitychange", flushWhenHidden);
    return () => {
      window.removeEventListener("blur", flushRecoveryCopy);
      document.removeEventListener("visibilitychange", flushWhenHidden);
    };
  }, [persistDraft]);

  const updateActiveContent = (content: string) => {
    if (!activeDraft) return;
    const next: QuickDraft = {
      ...activeDraft,
      content,
      fileState: activeDraft.filePath ? "dirty" : "unbound",
      lineEnding: quickDraftLineEnding(content),
    };
    latestDraftRef.current = next;
    setDrafts((current) => replaceDraft(current, next));
    if (isMarkdownDraft(next.name)) {
      setMetrics((current) => ({
        ...current,
        length: content.length,
        lines: content.split(/\r\n|\r|\n/).length,
      }));
    }
    scheduleAutosave(next);
  };

  const commitName = () => {
    if (cancelRenameRef.current) {
      cancelRenameRef.current = false;
      setNameDraft(activeDraft?.name ?? "");
      setRenamingId(null);
      return;
    }
    if (!activeDraft) {
      setRenamingId(null);
      return;
    }
    const name = nameDraft.trim();
    if (!name || name === activeDraft.name) {
      setNameDraft(activeDraft.name);
      setRenamingId(null);
      return;
    }
    const next = { ...activeDraft, name, fileState: activeDraft.filePath ? "dirty" as const : "unbound" as const };
    latestDraftRef.current = next;
    setDrafts((current) => replaceDraft(current, next));
    scheduleAutosave(next);
    setRenamingId(null);
  };

  const activateDraft = (draftId: string) => {
    if (draftId === activeId) return;
    markdownEditorRef.current?.flush();
    void persistDraft(latestDraftRef.current);
    setRenamingId(null);
    setActiveId(draftId);
  };

  const beginRename = (draft: QuickDraft, fromContextMenu = false) => {
    if (draft.id !== activeId) activateDraft(draft.id);
    cancelRenameRef.current = false;
    renameFromContextMenuRef.current = fromContextMenu;
    setNameDraft(draft.name);
    setRenamingId(draft.id);
  };

  const saveFile = useCallback(async (target?: QuickDraft) => {
    if (!target || target.id === latestDraftRef.current?.id) {
      markdownEditorRef.current?.flush();
    }
    const current = target ?? latestDraftRef.current;
    if (!current || busyAction) return;
    const persisted = await persistDraft(current);
    if (!persisted) return;
    setBusyAction("save");
    try {
      const saved = await quickDraftCommandData(commands.saveQuickDraftFile({
        draftId: persisted.id,
        saveAs: false,
      }));
      if (!saved) return;
      setDrafts((list) => replaceDraft(list, saved));
      if (latestDraftRef.current?.id === saved.id) {
        setNameDraft(saved.name);
        latestDraftRef.current = saved;
        setAutosaveState("saved");
      }
      showSaveSuccessToast(`已保存 ${saved.name}`);
    } catch (error) {
      toast.error(quickDraftErrorMessage(error), { className: severeToastClassName });
    } finally {
      setBusyAction(null);
    }
  }, [busyAction, persistDraft]);

  const confirmDelete = async () => {
    if (!deleteTarget || busyAction) return;
    setBusyAction("delete");
    try {
      if (activeId === deleteTarget.id) {
        if (autosaveTimerRef.current !== null) {
          window.clearTimeout(autosaveTimerRef.current);
          autosaveTimerRef.current = null;
        }
        latestDraftRef.current = null;
      }
      await quickDraftCommandData(commands.deleteQuickDraft({ draftId: deleteTarget.id }));
      const remaining = drafts.filter((draft) => draft.id !== deleteTarget.id);
      setDrafts(remaining);
      if (activeId === deleteTarget.id) setActiveId(remaining[0]?.id ?? null);
      setDeleteTarget(null);
    } catch (error) {
      toast.error(quickDraftErrorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (location.pathname !== "/files/drafts") return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLocaleLowerCase() === "s") {
        event.preventDefault();
        void saveFile();
      }
    };
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [location.pathname, saveFile]);

  const filteredDrafts = useMemo(() => quickDraftSearch(drafts, search), [drafts, search]);
  const markdown = activeDraft ? isMarkdownDraft(activeDraft.name) : false;
  const autosaveLabel = autosaveState === "saving"
    ? "正在自动保存…"
    : autosaveState === "pending"
      ? "等待自动保存"
      : autosaveState === "error"
        ? "自动保存失败"
        : "恢复副本已保存";
  const statusPortals = activeDraft && statusBarTargets ? (
    <>
      {createPortal(
        <span className="quick-draft-status" data-state={autosaveState} role="status" aria-live="polite">
          {autosaveState === "saving" || autosaveState === "pending"
            ? <Clock3 size={13} aria-hidden="true" />
            : autosaveState === "error"
              ? <CircleAlert size={13} aria-hidden="true" />
              : <Check size={13} aria-hidden="true" />}
          {autosaveLabel}
        </span>,
        statusBarTargets.left,
        "quick-draft-autosave",
      )}
      {createPortal(
        <div className="quick-draft-metrics" aria-label="编辑器状态">
          <span>{metrics.length} 字符</span>
          <span>{metrics.lines} 行</span>
          {!markdown && <span>行 {metrics.row}，列 {metrics.column}</span>}
          {!markdown && metrics.selectionLength > 0 && <span>已选 {metrics.selectionLength}</span>}
          <span>{quickDraftLineEndingLabel(quickDraftLineEnding(activeDraft.content))}</span>
          <span>{quickDraftEncodingLabel(activeDraft.encoding)}</span>
          <span>{markdown ? "Markdown" : "插入"}</span>
        </div>,
        statusBarTargets.right,
        "quick-draft-metrics",
      )}
    </>
  ) : null;

  return (
    <section className="quick-draft-page" aria-label="快速草稿">
      {statusPortals}
      <ResizablePanelGroup className="quick-draft-layout" orientation="horizontal">
        <ResizablePanel
          defaultSize="15.5rem"
          groupResizeBehavior="preserve-pixel-size"
          maxSize="32rem"
          minSize="12rem"
        >
          <aside className="quick-draft-sidebar">
        <header className="quick-draft-sidebar__header">
          <strong>快速草稿</strong>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button className="icon-button quick-draft-new" type="button" title="新建草稿文件" aria-label="新建草稿文件" disabled={Boolean(busyAction)}>
                {busyAction === "create" ? <LoaderCircle className="is-spinning" size={15} /> : <FilePlus2 size={15} />}
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={() => void createDraft("txt")}><FileText size={14} /> TXT 文件（.txt）</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void createDraft("md")}><FileText size={14} /> Markdown 文件（.md）</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </header>
        <label className="search-field quick-draft-search">
          <Search size={14} aria-hidden="true" />
          <input value={search} placeholder="搜索文件名或路径" onChange={(event) => setSearch(event.target.value)} />
        </label>
        <div className="quick-draft-table-header" role="row">
          <span role="columnheader">文件名</span>
          <span role="columnheader">扩展名</span>
          <span role="columnheader">路径</span>
        </div>
        <div className="quick-draft-list" role="listbox" aria-label="草稿文件列表">
          {draftsQuery.isPending && <div className="quick-draft-list__message"><LoaderCircle className="is-spinning" size={18} />正在恢复草稿…</div>}
          {draftsQuery.isError && <div className="quick-draft-list__message is-error">{quickDraftErrorMessage(draftsQuery.error)}</div>}
          {!draftsQuery.isPending && filteredDrafts.length === 0 && <div className="quick-draft-list__message">没有匹配的草稿</div>}
          {filteredDrafts.map((draft) => (
            <ContextMenu key={draft.id}>
              <ContextMenuTrigger asChild onContextMenu={() => activateDraft(draft.id)}>
                <button
                  className={draft.id === activeId ? "quick-draft-row is-active" : "quick-draft-row"}
                  type="button"
                  role="option"
                  aria-selected={draft.id === activeId}
                  onClick={() => activateDraft(draft.id)}
                >
                  <span title={quickDraftNameStem(draft.name)}>{quickDraftNameStem(draft.name)}</span>
                  <span title={quickDraftExtension(draft.name)}>.{quickDraftExtension(draft.name).toLocaleLowerCase()}</span>
                  <span title={draft.filePath ?? undefined}>{draft.filePath ?? ""}</span>
                </button>
              </ContextMenuTrigger>
              <ContextMenuContent onCloseAutoFocus={(event) => {
                if (!renameFromContextMenuRef.current) return;
                event.preventDefault();
                renameFromContextMenuRef.current = false;
                titleInputRef.current?.focus();
                titleInputRef.current?.select();
              }}>
                <ContextMenuItem
                  disabled={Boolean(busyAction)}
                  onSelect={() => void saveFile(draft)}
                >
                  <Save size={14} /> 保存文件
                </ContextMenuItem>
                <ContextMenuItem disabled={Boolean(busyAction)} onSelect={() => beginRename(draft, true)}>
                  <Pencil size={14} /> 重命名
                </ContextMenuItem>
                <ContextMenuSeparator />
                <ContextMenuItem variant="destructive" disabled={Boolean(busyAction)} onSelect={() => setDeleteTarget(draft)}>
                  <Trash2 size={14} /> 删除草稿
                </ContextMenuItem>
              </ContextMenuContent>
            </ContextMenu>
          ))}
        </div>
          </aside>
        </ResizablePanel>

        <ResizableHandle className="quick-draft-resizable-handle" withHandle />

        <ResizablePanel minSize="18rem">
          <div className="quick-draft-workspace">
        {activeDraft ? (
          <>
            <header className="quick-draft-toolbar">
              <div className="quick-draft-title">
                <input ref={titleInputRef} value={nameDraft} aria-label="文件名" title="点击编辑文件名" readOnly={renamingId !== activeDraft.id} maxLength={160} onClick={() => {
                  if (renamingId !== activeDraft.id) beginRename(activeDraft);
                }} onChange={(event) => setNameDraft(event.target.value)} onBlur={commitName} onKeyDown={(event) => {
                  if (event.key === "Enter") event.currentTarget.blur();
                  if (event.key === "Escape") {
                    cancelRenameRef.current = true;
                    setNameDraft(activeDraft.name);
                    setRenamingId(null);
                    event.currentTarget.blur();
                  }
                }} />
              </div>
              {!markdown && <div className="quick-draft-toolbar__actions">
                <button className="icon-button" type="button" title="查找与替换（Ctrl+F）" aria-label="查找与替换" onClick={() => codeEditorRef.current?.openSearch()}>
                  <Search size={15} />
                </button>
              </div>}
            </header>
            <div
              className={markdown ? "quick-draft-editor quick-draft-markdown" : "quick-draft-editor"}
              data-kind={markdown ? "markdown" : "text"}
            >
              {markdown ? (
                <MarkdownContextMenu editorRef={markdownEditorRef}>
                  <Suspense fallback={<div className="quick-draft-loading"><LoaderCircle className="is-spinning" size={22} />正在加载 Markdown 编辑器…</div>}>
                    <WangMarkdownEditor
                      ref={markdownEditorRef}
                      key={activeDraft.id}
                      disabled={false}
                      value={activeDraft.content}
                      onChange={updateActiveContent}
                    />
                  </Suspense>
                </MarkdownContextMenu>
              ) : (
                <TextCodeEditor
                  ref={codeEditorRef}
                  key={activeDraft.id}
                  ariaLabel={`${activeDraft.name} 快速草稿编辑器`}
                  fileName={activeDraft.name}
                  initialValue={activeDraft.content}
                  onChange={updateActiveContent}
                  onMetricsChange={setMetrics}
                  onSave={() => void saveFile()}
                />
              )}
            </div>
          </>
        ) : (
          <div className="quick-draft-empty">
            <FilePlus2 size={30} aria-hidden="true" />
            <strong>从一张空白草稿开始</strong>
            <span>选择 TXT 或 Markdown 文件，内容会自动恢复。</span>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button className="button button--primary" type="button" disabled={Boolean(busyAction)}><FilePlus2 size={14} />新建草稿</button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="center">
                <DropdownMenuItem onSelect={() => void createDraft("txt")}><FileText size={14} /> TXT 文件（.txt）</DropdownMenuItem>
                <DropdownMenuItem onSelect={() => void createDraft("md")}><FileText size={14} /> Markdown 文件（.md）</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )}
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>

      <ConfirmDialog
        open={deleteTarget !== null}
        contentClassName="workspace-dialog"
        title="删除快速草稿？"
        description={`将删除“${deleteTarget?.name ?? ""}”的自动恢复副本，不会删除已绑定的磁盘文件。`}
        confirmLabel="删除草稿"
        pending={busyAction === "delete"}
        pendingLabel="正在删除…"
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        onConfirm={confirmDelete}
      />
    </section>
  );
}
