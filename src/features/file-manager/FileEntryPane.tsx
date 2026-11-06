import { useEffect, useRef, type KeyboardEvent, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ClipboardPaste,
  CircleAlert,
  Copy,
  ExternalLink,
  FolderPlus,
  Pencil,
  RefreshCw,
  Scissors,
  Trash2,
} from "lucide-react";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import type { DirectoryEntry } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import {
  formatFileSize,
  formatModifiedAt,
  type EffectiveFileView,
  type FileSortOption,
} from "./model";

const FILE_LIST_ROW_HEIGHT = 36;

type FileEntryPaneProps = {
  title: string;
  entries: DirectoryEntry[];
  view: EffectiveFileView;
  sort: FileSortOption;
  loading: boolean;
  error: string | null;
  selectedRef: string | null;
  clipboardAvailable: boolean;
  onSelect: (entry: DirectoryEntry) => void | boolean;
  onOpen: (entry: DirectoryEntry) => void;
  onCopy: (entry: DirectoryEntry) => void;
  onCut: (entry: DirectoryEntry) => void;
  onPaste: (directoryRef: string) => void;
  onRename: (entry: DirectoryEntry) => void;
  onDelete: (entry: DirectoryEntry) => void;
  onReveal: (entry: DirectoryEntry) => void;
  onCreateFolder: () => void;
  onRefresh: () => void;
  onSortChange: (sort: FileSortOption) => void;
  currentDirectoryRef: string;
};

export function FileEntryPane({
  title,
  entries,
  view,
  sort,
  loading,
  error,
  selectedRef,
  clipboardAvailable,
  onSelect,
  onOpen,
  onCopy,
  onCut,
  onPaste,
  onRename,
  onDelete,
  onReveal,
  onCreateFolder,
  onRefresh,
  onSortChange,
  currentDirectoryRef,
}: FileEntryPaneProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const focusFrame = useRef<number | null>(null);
  useEffect(() => () => { if (focusFrame.current !== null) cancelAnimationFrame(focusFrame.current); }, []);
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILE_LIST_ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => entries[index]?.entryRef ?? index,
  });

  const navigateByKeyboard = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-file-index]");
    if (!target || event.altKey || event.ctrlKey || event.metaKey) return;
    const index = Number(target.dataset.fileIndex);
    const entry = entries[index];
    if (!entry) return;
    if (event.key === "Enter") { event.preventDefault(); onOpen(entry); return; }
    const nextIndex = event.key === "ArrowDown" ? Math.min(entries.length - 1, index + 1)
      : event.key === "ArrowUp" ? Math.max(0, index - 1)
      : event.key === "Home" ? 0 : event.key === "End" ? entries.length - 1 : null;
    if (nextIndex === null) return;
    event.preventDefault();
    if (view === "list") virtualizer.scrollToIndex(nextIndex);
    if (focusFrame.current !== null) cancelAnimationFrame(focusFrame.current);
    focusFrame.current = requestAnimationFrame(() => {
      focusFrame.current = null;
      const next = scrollRef.current?.querySelector<HTMLElement>(`[data-file-index="${nextIndex}"]`);
      next?.focus({ preventScroll: view === "list" });
      if (view === "grid") next?.scrollIntoView({ block: "nearest" });
    });
  };

  return (
    <section className="file-entry-pane" aria-label={title}>
      <header className="file-entry-pane__header">
        <strong>{title}</strong>
        <div className="file-entry-pane__header-actions">
          <span>{loading ? "读取中" : error ? "读取失败" : `${entries.length} 项`}</span>
          <Select
            value={sort}
            onValueChange={(value) => onSortChange(value as FileSortOption)}
          >
            <SelectTrigger size="sm" className="file-entry-sort" aria-label={`${title}排序方式`}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end" className="file-manager-scroll-surface">
              <SelectItem value="nameAsc">名称 · A 到 Z</SelectItem>
              <SelectItem value="nameDesc">名称 · Z 到 A</SelectItem>
              <SelectItem value="modifiedDesc">修改时间 · 从新到旧</SelectItem>
              <SelectItem value="modifiedAsc">修改时间 · 从旧到新</SelectItem>
              <SelectItem value="sizeDesc">文件大小 · 从大到小</SelectItem>
              <SelectItem value="sizeAsc">文件大小 · 从小到大</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </header>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div className="file-entry-pane__body" ref={scrollRef} onKeyDown={navigateByKeyboard}>
            {loading ? (
              <div className="file-entry-state" role="status">正在加载目录…</div>
            ) : error ? (
              <div className="file-entry-state file-entry-state--error" role="alert">
                <CircleAlert size={24} aria-hidden="true" /><strong>无法读取目录</strong><span>{error}</span>
                <button className="button button--secondary" type="button" onClick={onRefresh}>重试</button>
              </div>
            ) : entries.length === 0 ? (
              <div className="file-entry-state"><FolderPlus size={24} aria-hidden="true" /><strong>此目录为空</strong><button className="button button--primary" type="button" disabled={!currentDirectoryRef} onClick={onCreateFolder}>新建文件夹</button></div>
            ) : view === "grid" ? (
              <div className="file-entry-grid" role="listbox" aria-label={`${title}文件`}>
                {entries.map((entry, index) => (
                  <EntryContextMenu
                    entry={entry}
                    clipboardAvailable={clipboardAvailable}
                    key={entry.entryRef}
                    onCopy={onCopy}
                    onCut={onCut}
                    onDelete={onDelete}
                    onPaste={onPaste}
                    onRename={onRename}
                    onReveal={onReveal}
                    onSelect={onSelect}
                  >
                    <button
                      className="file-grid-item"
                      data-selected={selectedRef === entry.entryRef || undefined}
                      role="option"
                      aria-selected={selectedRef === entry.entryRef}
                      data-file-index={index}
                      type="button"
                      title={entry.displayPath}
                      onClick={() => onSelect(entry)}
                      onDoubleClick={() => onOpen(entry)}
                    >
                      <FileManagerIcon entry={entry} size={32} />
                      <span>{entry.name}</span>
                    </button>
                  </EntryContextMenu>
                ))}
              </div>
            ) : (
              <div className="file-entry-list" role="listbox" aria-label={`${title}文件`} style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((item) => {
                  const entry = entries[item.index];
                  if (!entry) return null;
                  return (
                    <div
                      className="file-entry-virtual-row"
                      key={entry.entryRef}
                      style={{ transform: `translateY(${item.start}px)` }}
                    >
                      <EntryContextMenu
                        entry={entry}
                        clipboardAvailable={clipboardAvailable}
                        onCopy={onCopy}
                        onCut={onCut}
                        onDelete={onDelete}
                        onPaste={onPaste}
                        onRename={onRename}
                        onReveal={onReveal}
                        onSelect={onSelect}
                      >
                        <button
                          className="file-list-item"
                          data-directory={entry.isDirectory || undefined}
                          data-selected={selectedRef === entry.entryRef || undefined}
                          role="option"
                          aria-selected={selectedRef === entry.entryRef}
                          data-file-index={item.index}
                          aria-posinset={item.index + 1}
                          aria-setsize={entries.length}
                          type="button"
                          title={entry.displayPath}
                          onClick={() => onSelect(entry)}
                          onDoubleClick={() => onOpen(entry)}
                        >
                          <FileManagerIcon entry={entry} />
                          <span className="file-list-item__name">{entry.name}</span>
                          <span className="file-list-item__modified">{formatModifiedAt(entry.modifiedAt)}</span>
                          <span className="file-list-item__type">
                            {entry.isDirectory ? "文件夹" : "文件"}
                          </span>
                          <span className="file-list-item__size">{formatFileSize(entry.sizeBytes)}</span>
                        </button>
                      </EntryContextMenu>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent className="file-manager-scroll-surface">
          <ContextMenuItem disabled={!clipboardAvailable || !currentDirectoryRef || loading} onSelect={() => onPaste(currentDirectoryRef)}>
            <ClipboardPaste size={14} /> 粘贴
          </ContextMenuItem>
          <ContextMenuItem disabled={!currentDirectoryRef || loading} onSelect={onCreateFolder}>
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

function EntryContextMenu({
  entry,
  clipboardAvailable,
  children,
  onSelect,
  onCopy,
  onCut,
  onPaste,
  onRename,
  onDelete,
  onReveal,
}: {
  entry: DirectoryEntry;
  clipboardAvailable: boolean;
  children: ReactNode;
  onSelect: (entry: DirectoryEntry) => void | boolean;
  onCopy: (entry: DirectoryEntry) => void;
  onCut: (entry: DirectoryEntry) => void;
  onPaste: (directoryRef: string) => void;
  onRename: (entry: DirectoryEntry) => void;
  onDelete: (entry: DirectoryEntry) => void;
  onReveal: (entry: DirectoryEntry) => void;
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild onContextMenu={event => {
        // Do not open a second focus-trapping surface over a discard dialog.
        if (onSelect(entry) === false) event.preventDefault();
      }}>
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent className="file-manager-scroll-surface">
        <ContextMenuItem onSelect={() => onCopy(entry)}><Copy size={14} /> 复制</ContextMenuItem>
        <ContextMenuItem onSelect={() => onCut(entry)}><Scissors size={14} /> 剪切</ContextMenuItem>
        <ContextMenuItem
          disabled={!clipboardAvailable || !entry.isDirectory}
          onSelect={() => onPaste(entry.entryRef)}
        >
          <ClipboardPaste size={14} /> 粘贴到此处
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => onRename(entry)}><Pencil size={14} /> 重命名</ContextMenuItem>
        <ContextMenuItem onSelect={() => onReveal(entry)}><ExternalLink size={14} /> 在资源管理器中定位</ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem variant="destructive" onSelect={() => onDelete(entry)}>
          <Trash2 size={14} /> 移到回收站
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
