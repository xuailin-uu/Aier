import { useWorkspaceLease, usePageValue } from "../../lib/workspace-resources";
import type { DragEndEvent } from "@dnd-kit/core";
import { DragDropContext, useSortableDrag } from "../../components/ui/DragDrop";
import {
  SortableContext,
  arrayMove,
  rectSortingStrategy,
} from "@dnd-kit/sortable";
import {
  forwardRef,
  lazy,
  memo,
  Suspense,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentPropsWithoutRef,
  type MouseEvent,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  ChevronLeft,
  ChevronRight,
  CopyPlus,
  Eye,
  FolderCog,
  GripVertical,
  House,
  LoaderCircle,
  Pencil,
  Plus,
  Search,
  Tags,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog } from "radix-ui";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
  CopyButton,
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type PromptEntry,
  type PromptLibrary,
} from "../../lib/ipc/bindings";
import { commandData, commitPromptMetadata, promptErrorMessage, type MetadataAction } from "./ipc";
import { PromptEditorPage, type PromptEditorValue } from "./PromptEditorPage";
import { PromptMetadataTable } from "./PromptMetadataTable";
import { PromptPreviewDialog } from "./PromptPreviewDialog";
import {
  loadPromptMarkdownModule,
  preloadPromptEditor,
  promptLibraryQueryKey,
  promptLibraryQueryOptions,
  schedulePromptEditorPreload,
} from "./prompt-preload";
import {
  filterPrompts,
  promptPaginationItems,
} from "./prompt-library";
import "./prompt-library.css";

const PromptMarkdownPreview = lazy(() =>
  loadPromptMarkdownModule().then((module) => ({ default: module.PromptMarkdownPreview })),
);

const promptPageSize = 24;
const libraryViews = [
  { id: "home", title: "主页", icon: House, search: "搜索提示词" },
  { id: "category", title: "分类管理", icon: FolderCog, search: "搜索分类" },
  { id: "tag", title: "标签管理", icon: Tags, search: "搜索标签" },
] as const;

type Notice = {
  kind: "error" | "success";
  text: string;
};

export function PromptLibraryPage() {
  const queryClient = useQueryClient();
  const libraryQuery = useQuery(promptLibraryQueryOptions());
  const library = libraryQuery.data ?? emptyLibrary;
  const [activeView, setActiveView] = useState<(typeof libraryViews)[number]>(libraryViews[0]);
  const { id: view, search: searchLabel } = activeView;
  const [searches, setSearches] = usePageValue("/ai/prompt", "searches", { home: "", category: "", tag: "" });
  const query = searches[view];
  const setQuery = (value: string) => setSearches((current) => ({ ...current, [view]: value }));
  const searchRef = useRef<HTMLInputElement>(null);
  const deferredQuery = useDeferredValue(searches.home);
  const [categoryId, setCategoryId] = usePageValue("/ai/prompt", "categoryId", "");
  const [tagId, setTagId] = usePageValue("/ai/prompt", "tagId", "");
  const [page, setPage] = usePageValue("/ai/prompt", "page", 0);
  const [editor, setEditor] = useState<PromptEntry | "new" | null>(null);
  const [previewTarget, setPreviewTarget] = useState<PromptEntry | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<PromptEntry | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [reordering, setReordering] = useState(false);
  useWorkspaceLease("/ai/prompt", !!editor || !!busyAction || reordering);
  const [notice, setNotice] = useState<Notice | null>(null);
  const noticeTimerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (noticeTimerRef.current !== null) window.clearTimeout(noticeTimerRef.current);
    },
    [],
  );

  useEffect(() => schedulePromptEditorPreload(), []);

  useEffect(() => setPage(0), [deferredQuery, categoryId, tagId]);

  const filteredPrompts = useMemo(
    () => filterPrompts(library.prompts, { query: deferredQuery, categoryId, tagId }),
    [categoryId, deferredQuery, library.prompts, tagId],
  );
  const pageCount = Math.max(1, Math.ceil(filteredPrompts.length / promptPageSize));
  const safePage = Math.min(page, pageCount - 1);
  const visiblePrompts = useMemo(
    () => filteredPrompts.slice(safePage * promptPageSize, (safePage + 1) * promptPageSize),
    [filteredPrompts, safePage],
  );
  const categoryCounts = useMemo(
    () => countPromptMetadata(library.prompts, "category"),
    [library.prompts],
  );
  const tagCounts = useMemo(
    () => countPromptMetadata(library.prompts, "tag"),
    [library.prompts],
  );
  const visiblePromptIds = useMemo(
    () => visiblePrompts.map((prompt) => prompt.id),
    [visiblePrompts],
  );
  const paginationItems = useMemo(
    () => promptPaginationItems(safePage, pageCount),
    [pageCount, safePage],
  );

  const showNotice = (nextNotice: Notice) => {
    if (noticeTimerRef.current !== null) window.clearTimeout(noticeTimerRef.current);
    setNotice(nextNotice);
    noticeTimerRef.current = window.setTimeout(() => {
      noticeTimerRef.current = null;
      setNotice(null);
    }, 2_600);
  };

  const refreshLibrary = async () => {
    await queryClient.invalidateQueries({ queryKey: promptLibraryQueryKey });
  };

  const savePrompt = async (value: PromptEditorValue) => {
    const current = editor;
    if (current === null) return;
    setBusyAction("editor");
    try {
      if (current === "new") {
        await commandData(commands.createPrompt(value));
      } else {
        await commandData(commands.updatePrompt({ promptId: current.id, ...value }));
      }
      await refreshLibrary();
      setEditor(null);
      showSaveSuccessToast(current === "new" ? "提示词已创建。" : "提示词已保存。");
    } catch (error) {
      throw new Error(promptErrorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const clonePrompt = async (prompt: PromptEntry) => {
    if (busyAction) return;
    setBusyAction(`clone:${prompt.id}`);
    try {
      await commandData(commands.clonePrompt({ promptId: prompt.id }));
      await refreshLibrary();
      showNotice({ kind: "success", text: `已克隆“${prompt.title}”` });
    } catch (error) {
      showNotice({ kind: "error", text: promptErrorMessage(error) });
    } finally {
      setBusyAction(null);
    }
  };

  const deletePrompt = async () => {
    if (!deleteTarget || busyAction) return;
    setBusyAction(`delete:${deleteTarget.id}`);
    try {
      await commandData(commands.deletePrompt({ promptId: deleteTarget.id }));
      const title = deleteTarget.title;
      setDeleteTarget(null);
      await refreshLibrary();
      showNotice({ kind: "success", text: `已删除“${title}”` });
    } catch (error) {
      showNotice({ kind: "error", text: promptErrorMessage(error) });
    } finally {
      setBusyAction(null);
    }
  };

  const reorderPrompts = async ({ active, over }: DragEndEvent) => {
    if (!over || active.id === over.id || reordering) return;
    const previous = queryClient.getQueryData<PromptLibrary>(promptLibraryQueryKey);
    if (!previous) return;
    const fromIndex = previous.prompts.findIndex((prompt) => prompt.id === active.id);
    const toIndex = previous.prompts.findIndex((prompt) => prompt.id === over.id);
    if (fromIndex < 0 || toIndex < 0) return;

    const reorderedPrompts = arrayMove(previous.prompts, fromIndex, toIndex);
    queryClient.setQueryData<PromptLibrary>(promptLibraryQueryKey, {
      ...previous,
      prompts: reorderedPrompts,
    });
    setReordering(true);
    try {
      await commandData(commands.reorderPrompts({
        promptIds: reorderedPrompts.map((prompt) => prompt.id),
      }));
    } catch (error) {
      queryClient.setQueryData(promptLibraryQueryKey, previous);
      showNotice({ kind: "error", text: promptErrorMessage(error) });
    } finally {
      setReordering(false);
    }
  };

  const commitMetadata = async (action: MetadataAction) => {
    if (view === "home" || busyAction || reordering) return;
    setBusyAction("metadata");
    try {
      await commitPromptMetadata(view, action);
      if (action.type === "delete") {
        if (view === "category" && categoryId === action.id) setCategoryId("");
        if (view === "tag" && tagId === action.id) setTagId("");
      }
      await refreshLibrary();
    } finally {
      setBusyAction(null);
    }
  };

  if (editor !== null) {
    return (
      <PromptEditorPage
        busy={busyAction === "editor"}
        categories={library.categories}
        key={editor === "new" ? "new" : editor.id}
        prompt={editor === "new" ? null : editor}
        tags={library.tags}
        onBack={() => {
          if (busyAction !== "editor") setEditor(null);
        }}
        onSubmit={savePrompt}
      />
    );
  }

  const busy = busyAction !== null || reordering;
  const home = view === "home" && (
    <div className="prompt-library-home">
      <header className="prompt-library-heading">
        <div className="prompt-library-title">
          <h1>主页</h1>
          <span aria-live="polite">
            {searches.home.trim() || categoryId || tagId
              ? `筛选结果 ${filteredPrompts.length} / ${library.prompts.length} 条`
              : `共 ${library.prompts.length} 条`}
          </span>
        </div>
        <div className="prompt-library-toolbar" aria-label="筛选与新建提示词">
          <Select value={categoryId || "all"} onValueChange={(value) => setCategoryId(value === "all" ? "" : value)}>
            <SelectTrigger className="prompt-library-filter" aria-label="按分类筛选">
              <SelectValue />
            </SelectTrigger>
            <SelectContent className="prompt-scroll-surface">
              <SelectItem value="all">全部分类</SelectItem>
              {library.categories.map((category) => (
                <SelectItem value={category.id} key={category.id}>
                  {category.name}（{categoryCounts.get(category.id) ?? 0}）
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select value={tagId || "all"} onValueChange={(value) => setTagId(value === "all" ? "" : value)}>
            <SelectTrigger className="prompt-library-filter" aria-label="按标签筛选">
              <SelectValue />
            </SelectTrigger>
            <SelectContent className="prompt-scroll-surface">
              <SelectItem value="all">全部标签</SelectItem>
              {library.tags.map((tag) => (
                <SelectItem value={tag.id} key={tag.id}>
                  {tag.name}（{tagCounts.get(tag.id) ?? 0}）
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <button
            className="button button--primary prompt-library-create"
            type="button"
            aria-label="新建提示词"
            title="新建提示词"
            disabled={busy}
            onClick={() => setEditor("new")}
            onFocus={() => void preloadPromptEditor()}
            onPointerEnter={() => void preloadPromptEditor()}
          >
            <Plus size={15} aria-hidden="true" />
            <span>新建提示词</span>
          </button>
        </div>
      </header>

      {notice && (
        <div
          className={`prompt-library-notice prompt-library-notice--${notice.kind}`}
          role={notice.kind === "error" ? "alert" : "status"}
        >
          {notice.text}
        </div>
      )}

      <div className="prompt-library-results" key={safePage}>
        {visiblePrompts.length > 0 ? (
          <DragDropContext
            onDragEnd={(event) => void reorderPrompts(event)}
          >
            <SortableContext items={visiblePromptIds} strategy={rectSortingStrategy}>
              <div className="prompt-card-grid">
                {visiblePrompts.map((prompt) => (
                  <SortablePromptCard
                    busy={busy}
                    prompt={prompt}
                    key={prompt.id}
                    onClone={() => void clonePrompt(prompt)}
                    onDelete={() => setDeleteTarget(prompt)}
                    onEdit={() => setEditor(prompt)}
                    onPreview={() => setPreviewTarget(prompt)}
                  />
                ))}
              </div>
            </SortableContext>
          </DragDropContext>
        ) : (
          <div className="prompt-library-state">
            <Search size={22} aria-hidden="true" />
            <strong>{library.prompts.length === 0 ? "还没有提示词" : "没有匹配的提示词"}</strong>
            <p>{library.prompts.length === 0 ? "创建第一条 Markdown 提示词开始整理。" : "尝试调整关键词、分类或标签。"}</p>
          </div>
        )}

        {filteredPrompts.length > promptPageSize && (
          <nav className="prompt-pagination" aria-label="提示词分页">
            <button
              className="icon-button"
              type="button"
              aria-label="上一页"
              disabled={safePage === 0}
              onClick={() => setPage((current) => Math.max(0, current - 1))}
            >
              <ChevronLeft size={16} aria-hidden="true" />
            </button>
            <span className="prompt-pagination__summary">
              第 {safePage + 1} / {pageCount} 页 · {safePage * promptPageSize + 1}–{Math.min((safePage + 1) * promptPageSize, filteredPrompts.length)} 条
            </span>
            <div className="prompt-pagination__pages" aria-label="选择页码">
              {paginationItems.map((item) => typeof item === "number" ? (
                <button
                  className={`prompt-pagination__page${item === safePage ? " is-active" : ""}`}
                  type="button"
                  aria-current={item === safePage ? "page" : undefined}
                  aria-label={`第 ${item + 1} 页`}
                  key={item}
                  onClick={() => setPage(item)}
                >
                  {item + 1}
                </button>
              ) : (
                <span className="prompt-pagination__ellipsis" aria-hidden="true" key={item}>…</span>
              ))}
            </div>
            <button
              className="icon-button"
              type="button"
              aria-label="下一页"
              disabled={safePage >= pageCount - 1}
              onClick={() => setPage((current) => Math.min(pageCount - 1, current + 1))}
            >
              <ChevronRight size={16} aria-hidden="true" />
            </button>
          </nav>
        )}
      </div>
    </div>
  );

  return (
    <section className="prompt-library-page split-pane-page prompt-scroll-surface" aria-label="提示词">
      <ResizablePanelGroup orientation="horizontal">
        <ResizablePanel defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
          <aside className="prompt-library-sidebar">
            <header><strong>提示词</strong></header>
            <label className="search-field feature-sidebar-search">
              <Search size={16} aria-hidden="true" />
              <input
                ref={searchRef}
                type="search"
                aria-label={searchLabel}
                placeholder={searchLabel}
                value={query}
                disabled={busy}
                onChange={(event) => setQuery(event.target.value)}
              />
              {query && (
                <button
                  className="icon-button feature-sidebar-search__clear"
                  type="button"
                  aria-label="清空搜索"
                  title="清空搜索"
                  disabled={busy}
                  onClick={() => {
                    setQuery("");
                    searchRef.current?.focus();
                  }}
                >
                  <X size={14} aria-hidden="true" />
                </button>
              )}
            </label>
            <nav aria-label="提示词导航">
              {libraryViews.map((item) => (
                <button
                  className="feature-sidebar-menu split-pane-list-item"
                  type="button"
                  key={item.id}
                  aria-current={view === item.id ? "page" : undefined}
                  disabled={busy}
                  onClick={() => setActiveView(item)}
                >
                  <item.icon size={19} aria-hidden="true" />{item.title}
                </button>
              ))}
            </nav>
          </aside>
        </ResizablePanel>
        <ResizableHandle aria-label="调整提示词侧栏宽度" />
        <ResizablePanel minSize="320px">
          <div className="prompt-library-content">
            {libraryQuery.isLoading ? (
              <div className="prompt-library-state">
                <LoaderCircle className="is-spinning" size={20} aria-hidden="true" />
                正在读取提示词…
              </div>
            ) : libraryQuery.isError ? (
              <div className="prompt-library-state prompt-library-state--error">
                <p>{promptErrorMessage(libraryQuery.error)}</p>
                <button className="button button--secondary" type="button" onClick={() => void libraryQuery.refetch()}>
                  重新加载
                </button>
              </div>
            ) : view === "home" ? home : (
              <PromptMetadataTable
                key={view}
                kind={view}
                items={view === "category" ? library.categories : library.tags}
                counts={view === "category" ? categoryCounts : tagCounts}
                query={query}
                busy={busy}
                onCommit={commitMetadata}
              />
            )}
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>

      <PromptPreviewDialog
        open={previewTarget !== null}
        prompt={previewTarget}
        onOpenChange={(open) => {
          if (!open) setPreviewTarget(null);
        }}
      />

      <AlertDialog.Root
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open && !busyAction?.startsWith("delete:")) setDeleteTarget(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
            <AlertDialog.Title>删除提示词</AlertDialog.Title>
            <AlertDialog.Description>
              确定删除“{deleteTarget?.title}”吗？此操作不会影响分类和标签。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary" disabled={busyAction !== null}>
                取消
              </AlertDialog.Cancel>
              <AlertDialog.Action
                className="button button--destructive"
                disabled={busyAction !== null}
                onClick={(event) => {
                  event.preventDefault();
                  void deletePrompt();
                }}
              >
                删除
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}

type PromptCardProps = {
  busy: boolean;
  onClone: () => void;
  onDelete: () => void;
  onEdit: () => void;
  onPreview: () => void;
  prompt: PromptEntry;
};

function SortablePromptCard(props: PromptCardProps) {
  const {
    attributes,
    listeners,
    setNodeRef,
    setActivatorNodeRef,
    style,
    dragSource,
  } = useSortableDrag({
    id: props.prompt.id,
    disabled: props.busy,
    preview: { label: props.prompt.title },
  });

  return (
    <div
      className="prompt-card-sortable"
      ref={setNodeRef}
      data-drag-source={dragSource}
      style={style}
    >
      <button
        className="prompt-card__drag-handle"
        ref={setActivatorNodeRef}
        type="button"
        disabled={props.busy}
        aria-label={`拖动“${props.prompt.title}”调整排序`}
        title="拖动排序"
        {...attributes}
        {...listeners}
      >
        <GripVertical size={15} aria-hidden="true" />
      </button>
      <ContextMenu onOpenChange={(open) => { if (open) void preloadPromptEditor(); }}>
        <ContextMenuTrigger asChild>
          <PromptCard
            busy={props.busy}
            onPreview={props.onPreview}
            prompt={props.prompt}
          />
        </ContextMenuTrigger>
        <ContextMenuContent className="prompt-scroll-surface">
          <ContextMenuItem disabled={props.busy} onSelect={props.onPreview}>
            <Eye size={14} aria-hidden="true" /> 预览
          </ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem disabled={props.busy} onSelect={props.onClone}>
            <CopyPlus size={14} aria-hidden="true" /> 克隆
          </ContextMenuItem>
          <ContextMenuItem disabled={props.busy} onSelect={props.onEdit}>
            <Pencil size={14} aria-hidden="true" /> 编辑
          </ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem variant="destructive" disabled={props.busy} onSelect={props.onDelete}>
            <Trash2 size={14} aria-hidden="true" /> 删除
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
    </div>
  );
}

type PromptCardViewProps = Pick<PromptCardProps, "busy" | "onPreview" | "prompt">
  & Omit<ComponentPropsWithoutRef<"article">, "children">;

const PromptCard = memo(forwardRef<HTMLElement, PromptCardViewProps>(function PromptCard({
  busy,
  className,
  onDoubleClick,
  onPreview,
  prompt,
  title,
  ...articleProps
}, ref) {
  const visibleTags = prompt.tags.slice(0, 4);
  const handleDoubleClick = (event: MouseEvent<HTMLElement>) => {
    onDoubleClick?.(event);
    if (event.defaultPrevented) return;
    if (event.target instanceof Element && event.target.closest("button")) return;
    onPreview();
  };
  return (
    <article
      {...articleProps}
      className={`prompt-card${className ? ` ${className}` : ""}`}
      ref={ref}
      title={title ?? "双击预览提示词"}
      onDoubleClick={handleDoubleClick}
    >
      <header className="prompt-card__header">
        <div className="prompt-card__category-wrap">
          <span className="prompt-card__category" title={prompt.category?.name}>{prompt.category?.name ?? "未分类"}</span>
        </div>
        <span className="prompt-card__date">{formatUpdatedAt(prompt.updatedAt)}</span>
        <CopyButton
          className="prompt-card__copy"
          disabled={busy}
          text={prompt.content}
          aria-label={`复制“${prompt.title}”`}
          title="复制提示词"
          onCopyError={() => {
            toast.error("复制失败", {
              description: "无法写入剪贴板，请检查系统权限",
            });
          }}
        />
      </header>
      <div className="prompt-card__body">
        <h2 title={prompt.title}>{prompt.title}</h2>
        <PromptCardPreview prompt={prompt} />
      </div>
      <div className="prompt-card__tags" aria-label="提示词标签">
        {visibleTags.map((tag) => <span key={tag.id}>#{tag.name}</span>)}
        {prompt.tags.length > visibleTags.length && <span>+{prompt.tags.length - visibleTags.length}</span>}
      </div>
    </article>
  );
}));

function PromptCardPreview({ prompt }: { prompt: PromptEntry }) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    const root = rootRef.current;
    if (!root || ready) return;
    if (!("IntersectionObserver" in window)) {
      setReady(true);
      return;
    }

    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry?.isIntersecting) return;
        setReady(true);
        observer.disconnect();
      },
      { rootMargin: "280px 0px" },
    );
    observer.observe(root);
    return () => observer.disconnect();
  }, [ready]);

  return (
    <div className="prompt-card__preview" ref={rootRef} aria-busy={!ready}>
      {ready ? (
        <Suspense fallback={<span className="prompt-card__preview-loading">正在生成预览…</span>}>
          <PromptMarkdownPreview id={`prompt-card-${prompt.id}`} value={prompt.content} />
        </Suspense>
      ) : (
        <span className="prompt-card__preview-loading">正在准备预览…</span>
      )}
    </div>
  );
}

function countPromptMetadata(
  prompts: readonly PromptEntry[],
  kind: "category" | "tag",
): ReadonlyMap<string, number> {
  const counts = new Map<string, number>();
  for (const prompt of prompts) {
    const ids = kind === "category"
      ? prompt.category ? [prompt.category.id] : []
      : prompt.tags.map((tag) => tag.id);
    for (const id of ids) counts.set(id, (counts.get(id) ?? 0) + 1);
  }
  return counts;
}

function formatUpdatedAt(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "刚刚更新";
  return new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit" }).format(date);
}

const emptyLibrary: PromptLibrary = { prompts: [], categories: [], tags: [] };
