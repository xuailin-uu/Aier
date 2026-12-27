import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronRight, ClipboardPaste, CircleAlert, FolderPlus, FilePlus2, RefreshCw } from "lucide-react";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../../components/ui";
import { useWorkspaceActivity } from "../../lib/workspace-resources";
import { useVirtualScrollPosition } from "../../lib/use-virtual-scroll-position";
import type { DirectoryEntry, ExplorerHandoff } from "../../lib/ipc/bindings";
import { EntryContextMenu, type EntryMenuActions } from "./EntryContextMenu";
import { rangeSelection, type Selection } from "./entry-selection";
import { useEntryMarquee } from "./use-entry-marquee";
import { useQueryClient } from "@tanstack/react-query";
import { continueDirectory, folderKey } from "./locations";
import { useFileDetails } from "./file-details";
import { useDirectoryRows } from "./use-directory-rows";
import { FileManagerIcon } from "./FileManagerIcon";
import { fileTypeLabel, formatFileSize, formatModifiedAt, type EffectiveFileView, type FileSortOption } from "./model";

const FILE_LIST_ROW_HEIGHT = 36;

type FileEntryPaneProps = EntryMenuActions & {
  position: ExplorerHandoff;
  next?: boolean;
  hasMore: boolean;
  title: string;
  entries: DirectoryEntry[];
  view: EffectiveFileView;
  sort: FileSortOption;
  loading: boolean;
  error: string | null;
  selectedRef: string | null;
  selection?: Selection | null;
  onSelection?: (selection: Selection) => void;
  pinned?: ReadonlySet<string>;
  tree: boolean;
  showHidden: boolean;
  revision: number;
  onSelect: (entry: DirectoryEntry, hidden: boolean) => void | boolean;
  onOpen: (entry: DirectoryEntry) => void;
  onRefresh: () => void;
  currentDirectoryRef: string;
};

export function FileEntryPane({
  position,
  next = false,
  hasMore,
  title,
  entries,
  view,
  sort,
  loading,
  error,
  selectedRef,
  selection,
  onSelection,
  clipboardAvailable,
  pinned,
  tree,
  showHidden,
  revision,
  onPin,
  onSelect,
  onOpen,
  onCopy,
  onCut,
  onPaste,
  onRename,
  onDelete,
  onReveal,
  onCreate,
  onSearch,
  onAction,
  onSystemMenu,
  onRefresh,
  currentDirectoryRef,
}: FileEntryPaneProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const focusFrame = useRef<number | null>(null);
  const foreground = useWorkspaceActivity();
  const [intersecting, setActive] = useState(false);
  const active = foreground && intersecting;
  useEffect(() => {
    const element = scrollRef.current;
    if (!foreground || !element) return;
    const observer = new IntersectionObserver(([info]) => setActive(!!info?.isIntersecting));
    observer.observe(element);
    return () => observer.disconnect();
  }, [foreground]);
  const { rows, sizes, visible, toggle, atLimit, partial } =
    useDirectoryRows(entries, tree, showHidden, sort, revision, active, position);
  useEffect(
    () => () => {
      if (focusFrame.current !== null) cancelAnimationFrame(focusFrame.current);
    },
    [],
  );
  // Read the actual auto-fill tracks so changing the pane width, theme or
  // display scale never leaves a partially inaccessible row of icons.
  const [columns, setColumns] = useState(1);
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!foreground || view !== "grid" || !scroller || !rows.length) return;
    const observer = new ResizeObserver(() => {
      const grid = scroller.querySelector(".file-entry-grid");
      if (grid) setColumns(Math.max(1, getComputedStyle(grid).gridTemplateColumns.split(" ").length));
    });
    observer.observe(scroller);
    return () => observer.disconnect();
  }, [foreground, view, rows.length]);
  const grid = useVirtualizer({
    count: Math.ceil(rows.length / columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 108,
    initialRect: { width: 1, height: 108 },
    overscan: 3,
    enabled: foreground && view === "grid",
  });
  useEffect(() => grid.measure(), [columns, grid]);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILE_LIST_ROW_HEIGHT,
    overscan: 8,
    enabled: foreground && view === "list",
    getItemKey: (index) => {
      const row = rows[index];
      return row && "entry" in row ? row.entry.entryRef : index;
    },
  });
  const offsetKey = next ? "nextOffset" : "offset";
  useVirtualScrollPosition(scrollRef, active, rows.length, position[offsetKey], offset => { position[offsetKey] = offset; });
  const slots = virtualizer.getVirtualItems();
  const client = useQueryClient();
  const gridRows = grid.getVirtualItems();
  const visibleEnd = view === "list" ? (virtualizer.range?.endIndex ?? -1) + 1
    : Math.min(rows.length, columns * ((grid.range?.endIndex ?? -1) + 1));
  useEffect(() => {
    if (!active || !visibleEnd || !currentDirectoryRef) return;
    if (!tree) {
      continueDirectory(client, currentDirectoryRef, sort, showHidden, false, visibleEnd);
      return;
    }
    const parents = new Map<string, number>();
    for (let i = 0; i < visibleEnd; i++) {
      const row = rows[i];
      if (row && "entry" in row) parents.set(row.parent, (parents.get(row.parent) ?? 0) + 1);
    }
    for (const [ref, count] of parents)
      continueDirectory(client, ref || currentDirectoryRef, sort, showHidden, false, count);
  }, [active, client, currentDirectoryRef, rows, showHidden, sort, tree, view, visibleEnd]);
  useEffect(() => {
    visible.current = slots.flatMap(({ index }) => {
      const row = rows[index];
      return row && "entry" in row && row.entry.isDirectory ? [row.entry.entryRef] : [];
    });
  }, [rows, slots, visible]);

  const current = useMemo<Selection>(() => {
    if (selection) return selection;
    const selected = selectedRef && rows.find((row) => "entry" in row && row.entry.entryRef === selectedRef);
    return { entries: selected && "entry" in selected ? [selected.entry] : [], anchor: selectedRef };
  }, [rows, selectedRef, selection]);
  useEffect(() => {
    // While reattaching, entries below the first page are still valid.
    // Wait until all loaded branches are complete before pruning selections.
    if (!active || partial || hasMore || error || !selection || loading || !onSelection) return;
    const visible = new Set(rows.map((row) => ("entry" in row ? row.entry.entryRef : null)));
    const entries = selection.entries.filter((item) => visible.has(item.entryRef));
    if (entries.length !== selection.entries.length) {
      onSelection({ entries, anchor: visible.has(selection.anchor) ? selection.anchor : null });
    }
  }, [active, partial, hasMore, error, rows, selection, loading, onSelection]);
  const { drag, onPointerDown, suppressClick } = useEntryMarquee(
    rows,
    view === "list" ? FILE_LIST_ROW_HEIGHT : null,
    current,
    (next) => onSelection?.(next),
  );
  const selectedRefs = useMemo(
    () => new Set((drag?.selection ?? current).entries.map((entry) => entry.entryRef)),
    [drag, current],
  );

  const navigateByKeyboard = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-file-index]");
    if (event.altKey || !event.currentTarget.contains(event.target as Node)) return;
    const additive = event.ctrlKey || event.metaKey;
    if (additive && event.key.toLowerCase() === "a") {
      event.preventDefault();
      const entries = rows.flatMap((row) => ("entry" in row ? [row.entry] : []));
      onSelection?.({ entries, anchor: entries[0]?.entryRef ?? null });
      return;
    }
    if (!target || (additive && !event.shiftKey && event.key !== " ")) return;
    const index = Number(target.dataset.fileIndex);
    const row = rows[index];
    if (!row || !("entry" in row)) return;
    if (event.key === " " && (event.shiftKey || additive)) {
      event.preventDefault();
      onSelection?.(rangeSelection(rows, current, index, event.shiftKey, additive));
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      if (row.entry.isDirectory) onOpen(row.entry);
      else onSelect(row.entry, row.hiddenParent);
      return;
    }
    let nextIndex = index;
    let direction = 1;
    switch (event.key) {
      case "ArrowDown":
        nextIndex++;
        break;
      case "ArrowUp":
        nextIndex--;
        direction = -1;
        break;
      case "Home":
        nextIndex = 0;
        break;
      case "End":
        nextIndex = rows.length - 1;
        direction = -1;
        break;
      case "ArrowRight":
        if (!tree || !row.entry.isDirectory) return;
        if (!row.open) {
          event.preventDefault();
          toggle(index, selectedRef, onSelect);
          return;
        }
        if (rows[index + 1]?.depth !== row.depth + 1) return;
        nextIndex++;
        if (!("entry" in (rows[nextIndex] ?? {}))) return;
        break;
      case "ArrowLeft":
        if (!tree) return;
        if (row.open) {
          event.preventDefault();
          toggle(index, selectedRef, onSelect);
          return;
        }
        nextIndex = rows.findIndex((other) => "entry" in other && other.entry.entryRef === row.parent);
        break;
      default:
        return;
    }
    event.preventDefault();
    while (rows[nextIndex] && !("entry" in (rows[nextIndex] ?? {}))) nextIndex += direction;
    if (!rows[nextIndex]) return;
    if (event.shiftKey) onSelection?.(rangeSelection(rows, current, nextIndex, true, additive));
    if (view === "list") virtualizer.scrollToIndex(nextIndex);
    else grid.scrollToIndex(Math.floor(nextIndex / columns));
    if (focusFrame.current !== null) cancelAnimationFrame(focusFrame.current);
    focusFrame.current = requestAnimationFrame(() => {
      focusFrame.current = null;
      const next = scrollRef.current?.querySelector<HTMLElement>('[data-file-index="' + nextIndex + '"]');
      next?.focus({ preventScroll: view === "list" });
      if (view === "grid") next?.scrollIntoView({ block: "nearest" });
    });
  };

  const renderEntry = (index: number) => {
    const row = rows[index];
    if (!row) return null;
    const indent = tree ? "calc(var(--file-directory-indent) * " + Math.min(row.depth, 10) + ")" : undefined;
    if ("message" in row)
      return (
        <div
          className="file-branch-message"
          style={{ marginInlineStart: indent }}
          role={row.failed ? "alert" : "status"}
        >
          <span title={row.message}>{row.message}</span>
          {row.failed && (
            <button className="icon-button" aria-label="重试" onClick={onRefresh}>
              <RefreshCw size={14} />
            </button>
          )}
        </div>
      );
    const { entry, open } = row;
    const selected = selectedRefs.has(entry.entryRef);
    const expandable = tree && entry.isDirectory && !entry.isSymlink;
    const scan = sizes.get(entry.entryRef);
    const size = entry.isDirectory && !entry.isSymlink ? (scan?.text ?? "…") : formatFileSize(entry.sizeBytes);
    const content = (
      <EntryContextMenu
        key={entry.entryRef}
        entry={entry}
        clipboardAvailable={clipboardAvailable}
        pinned={pinned?.has(folderKey(entry.displayPath)) ?? false}
        onCreate={onCreate}
        onSearch={onSearch}
        onAction={onAction}
        onSystemMenu={onSystemMenu}
        onPin={onPin}
        onCopy={onCopy}
        onCut={onCut}
        onDelete={onDelete}
        onPaste={onPaste}
        onRename={onRename}
        onReveal={onReveal}
        selectedEntries={selected ? current.entries : []}
        onSelect={() => (selected && selection ? true : onSelect(entry, row.hiddenParent))}
      >
        <button
          className={view === "grid" ? "file-grid-item" : "file-list-item"}
          data-directory={entry.isDirectory || undefined}
          data-selected={selected || undefined}
          data-hidden={entry.isHidden || undefined}
          role={tree ? "treeitem" : "option"}
          aria-level={tree ? row.depth + 1 : undefined}
          aria-expanded={expandable ? open : undefined}
          aria-selected={selected}
          data-file-index={index}
          data-entry-ref={entry.entryRef}
          aria-posinset={tree ? undefined : index + 1}
          aria-setsize={tree ? undefined : rows.length}
          type="button"
          title={entry.displayPath + (scan ? " · " + scan.title : "")}
          onClick={(event) => {
            if (event.shiftKey || event.ctrlKey || event.metaKey) {
              onSelection?.(rangeSelection(rows, current, index, event.shiftKey, event.ctrlKey || event.metaKey));
            } else onSelect(entry, row.hiddenParent);
          }}
          onDoubleClick={(event) => {
            if (!event.shiftKey && !event.ctrlKey && !event.metaKey && entry.isDirectory) onOpen(entry);
          }}
        >
          <EntryContent entry={entry} view={view} size={size} sizeTitle={scan?.title ?? size} />
        </button>
      </EntryContextMenu>
    );
    if (!tree) return content;
    return (
      <div className="file-tree-row" data-selected={selected || undefined} style={{ paddingInlineStart: indent }}>
        {expandable ? (
          <button
            type="button"
            className="file-tree-arrow icon-button"
            aria-label={(open ? "收起" : "展开") + entry.name}
            aria-expanded={open}
            disabled={!open && atLimit}
            title={!open && atLimit ? "请先收起一个目录" : undefined}
            onClick={() => toggle(index, selectedRef, onSelect)}
          >
            {open ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
          </button>
        ) : (
          <span className="file-tree-arrow" />
        )}
        {content}
      </div>
    );
  };

  return (
    <section className="file-entry-pane" aria-label={title} data-directory-ref={currentDirectoryRef}>
      <header className="file-entry-pane__header">
        <strong title={title}>{title}</strong>
        <div className="file-entry-pane__header-actions">
          <span>
            {loading
              ? "读取中"
              : error
                ? "读取失败"
                : selectedRefs.size > 1
                  ? "已选 " + selectedRefs.size + " 项"
                  : entries.length + " 项"}
          </span>
        </div>
      </header>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div
            className="file-entry-pane__body"
            ref={scrollRef}
            tabIndex={-1}
            onKeyDown={navigateByKeyboard}
            onPointerDown={onPointerDown}
            onClickCapture={(event) => {
              if (!event.currentTarget.contains(event.target as Node)) return;
              if (suppressClick.current && event.detail) {
                suppressClick.current = false;
                event.preventDefault();
                event.stopPropagation();
              } else if (!(event.target as HTMLElement).closest("button") && !event.ctrlKey && !event.shiftKey) {
                onSelection?.({ entries: [], anchor: null });
              }
            }}
          >
            {drag && <div className="file-entry-marquee" style={drag.box} aria-hidden="true" />}
            {loading ? (
              <div className="loading-state file-entry-state" role="status">
                正在加载目录…
              </div>
            ) : error ? (
              <div className="empty-panel file-entry-state file-entry-state--error" role="alert">
                <CircleAlert size={24} aria-hidden="true" />
                <strong>无法读取目录</strong>
                <span>{error}</span>
                <button className="button button--secondary" type="button" onClick={onRefresh}>
                  重试
                </button>
              </div>
            ) : entries.length === 0 ? (
              <div className="empty-panel file-entry-state">
                <FolderPlus size={24} aria-hidden="true" />
                <strong>此目录为空</strong>
                <button
                  className="button button--primary"
                  type="button"
                  disabled={!currentDirectoryRef}
                  onClick={() => onCreate(currentDirectoryRef, "folder")}
                >
                  新建文件夹
                </button>
              </div>
            ) : view === "grid" ? (
              <div className="file-entry-list" role="listbox" aria-multiselectable="true" aria-label={title + "文件"}
                style={{ height: grid.getTotalSize() }}>
                {gridRows.map(item => (
                  <div key={item.key} className="file-entry-grid" data-index={item.index} ref={grid.measureElement}
                    style={{ position: "absolute", top: 0, width: "100%", transform: "translateY(" + item.start + "px)" }}>
                    {rows.slice(item.index * columns, (item.index + 1) * columns)
                      .map((_, index) => renderEntry(item.index * columns + index))}
                  </div>
                ))}
              </div>
            ) : (
              <div
                className="file-entry-list"
                role={tree ? "tree" : "listbox"}
                aria-multiselectable="true"
                aria-label={title + "文件"}
                style={{ height: virtualizer.getTotalSize() }}
              >
                {slots.map((item) => (
                  <div
                    className="file-entry-virtual-row"
                    key={item.key}
                    style={{ transform: "translateY(" + item.start + "px)" }}
                  >
                    {renderEntry(item.index)}
                  </div>
                ))}
              </div>
            )}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent className="file-manager-scroll-surface">
          <ContextMenuItem
            disabled={!clipboardAvailable || !currentDirectoryRef || loading}
            onSelect={() => onPaste(currentDirectoryRef)}
          >
            <ClipboardPaste size={14} /> 粘贴
          </ContextMenuItem>
          <ContextMenuItem
            disabled={!currentDirectoryRef || loading}
            onSelect={() => onCreate(currentDirectoryRef, "file")}
          >
            <FilePlus2 size={14} /> 新建文件
          </ContextMenuItem>
          <ContextMenuItem
            disabled={!currentDirectoryRef || loading}
            onSelect={() => onCreate(currentDirectoryRef, "folder")}
          >
            <FolderPlus size={14} /> 新建文件夹
          </ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={onRefresh}>
            <RefreshCw size={14} /> 刷新
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
    </section>
  );
}

function EntryContent({
  entry,
  view,
  size,
  sizeTitle,
}: {
  entry: DirectoryEntry;
  view: EffectiveFileView;
  size: string;
  sizeTitle: string;
}) {
  const label = useRef<HTMLSpanElement>(null);
  const [inView, setInView] = useState(false);
  useEffect(() => {
    const element = label.current;
    if (!element || view !== "grid" || entry.isDirectory) return;
    const observer = new IntersectionObserver(([info]) => setInView(!!info?.isIntersecting));
    observer.observe(element);
    return () => observer.disconnect();
  }, [entry.isDirectory, view]);
  const details = useFileDetails(entry, view === "list" || inView);
  const type = fileTypeLabel(entry, details?.typeName);
  const [broken, setBroken] = useState<string>();
  const thumbnail = details?.thumbnailUrl;
  return (
    <>
      {thumbnail && broken !== thumbnail ? (
        <img
          className="file-thumbnail"
          src={thumbnail}
          alt=""
          decoding="async"
          draggable={false}
          onError={() => setBroken(thumbnail)}
        />
      ) : (
        <FileManagerIcon entry={entry} size={view === "grid" ? 32 : 18} />
      )}
      <span ref={label} className="file-list-item__name" title={entry.displayPath + " · " + type + " · " + sizeTitle}>
        {entry.name}
      </span>
      {view === "list" ? (
        <>
          <span className="file-list-item__modified">{formatModifiedAt(entry.modifiedAt)}</span>
          <span className="file-list-item__type" title={type}>
            {type}
          </span>
          <span className="file-list-item__size" title={sizeTitle}>
            {size}
          </span>
        </>
      ) : (
        <small title={entry.isDirectory ? sizeTitle : type}>{entry.isDirectory ? size : type}</small>
      )}
    </>
  );
}
