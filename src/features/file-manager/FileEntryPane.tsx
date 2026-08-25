import { useRef, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ClipboardPaste,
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
  selectedRef: string | null;
  clipboardAvailable: boolean;
  onSelect: (entry: DirectoryEntry) => void;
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
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILE_LIST_ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => entries[index]?.entryRef ?? index,
  });

  return (
    <section className="file-entry-pane" aria-label={title}>
      <header className="file-entry-pane__header">
        <strong>{title}</strong>
        <div className="file-entry-pane__header-actions">
          <span>{entries.length} 项</span>
          <Select
            value={sort}
            onValueChange={(value) => onSortChange(value as FileSortOption)}
          >
            <SelectTrigger size="sm" className="file-entry-sort" aria-label={`${title}排序方式`}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end">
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
          <div className="file-entry-pane__body" ref={scrollRef}>
            {loading ? (
              <div className="file-entry-state" role="status">正在加载目录…</div>
            ) : entries.length === 0 ? (
              <div className="file-entry-state">此目录为空</div>
            ) : view === "grid" ? (
              <div className="file-entry-grid">
                {entries.map((entry) => (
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
              <div className="file-entry-list" style={{ height: virtualizer.getTotalSize() }}>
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
        <ContextMenuContent>
          <ContextMenuItem disabled={!clipboardAvailable} onSelect={() => onPaste(currentDirectoryRef)}>
            <ClipboardPaste size={14} /> 粘贴
          </ContextMenuItem>
          <ContextMenuItem onSelect={onCreateFolder}>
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
  onSelect: (entry: DirectoryEntry) => void;
  onCopy: (entry: DirectoryEntry) => void;
  onCut: (entry: DirectoryEntry) => void;
  onPaste: (directoryRef: string) => void;
  onRename: (entry: DirectoryEntry) => void;
  onDelete: (entry: DirectoryEntry) => void;
  onReveal: (entry: DirectoryEntry) => void;
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild onContextMenu={() => onSelect(entry)}>
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent>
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
