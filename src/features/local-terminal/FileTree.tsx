import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Channel } from "@tauri-apps/api/core";
import Skeleton from "antd/es/skeleton";
import {
  ArrowDown,
  ArrowUp,
  ChevronLeft,
  ChevronRight,
  ChevronsUpDown,
  ClipboardPaste,
  Clock3,
  Copy,
  FilePlus2,
  FolderOpen,
  FolderPlus,
  LocateFixed,
  MoreHorizontal,
  MoreVertical,
  Pencil,
  RefreshCw,
  RotateCcw,
  Scissors,
  Search,
  TextCursorInput,
  Trash2,
} from "lucide-react";
import {
  ConfirmDialog,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  DirectoryScope,
  FileOperationEvent,
  FileRecoveryEntry,
  ShellCapabilities,
} from "../../lib/ipc/bindings";
import {
  displayBrowserPath,
  formatFileSize,
  sortDirectoryEntries,
  summarizeDirectory,
  type FileSortKey,
  type SortDirection,
} from "./file-browser-model";
import { FileTypeIcon } from "./FileTypeIcon";
import { commandData, errorMessage } from "./ipc";
import { TextPromptDialog } from "./TerminalDialogs";

type PromptState =
  | { type: "createFile" | "createDirectory"; parentRef: string }
  | { type: "rename"; entry: DirectoryEntry }
  | null;
type ClipboardState = { refs: string[]; mode: "copy" | "cut" } | null;
type DirectoryLocation = { directoryRef: string; displayPath: string };
type CalculatedDirectorySize = { sizeBytes: number; skippedEntries: number };

type FileTreeProps = {
  scope: DirectoryScope;
  sessionId: string;
  capabilities: ShellCapabilities;
  refreshRevision: number;
  onOpenEditor: (entry: DirectoryEntry) => void;
  onTaskEvent: (event: FileOperationEvent) => void;
};

const MAX_DIRECTORY_HISTORY = 50;
const FILE_ROW_HEIGHT = 32;
const FILE_TREE_SKELETON_MIN_ROWS = 8;
const FILE_TREE_SKELETON_INITIAL_ROWS = 16;
const FILE_TREE_SKELETON_MAX_ROWS = 48;
const FILE_TREE_SKELETON_WIDTHS = [
  ["74%", "76%", "48%"],
  ["58%", "82%", "62%"],
  ["86%", "68%", "42%"],
  ["66%", "88%", "54%"],
  ["79%", "72%", "68%"],
  ["52%", "84%", "46%"],
  ["71%", "64%", "58%"],
  ["61%", "80%", "40%"],
] as const;

function FileTreeRowsSkeleton() {
  const skeletonRef = useRef<HTMLDivElement>(null);
  const [rowCount, setRowCount] = useState(FILE_TREE_SKELETON_INITIAL_ROWS);

  useLayoutEffect(() => {
    const scrollContainer = skeletonRef.current?.parentElement;
    if (!scrollContainer) return;

    const updateRowCount = () => {
      const nextRowCount = Math.max(
        FILE_TREE_SKELETON_MIN_ROWS,
        Math.min(
          FILE_TREE_SKELETON_MAX_ROWS,
          Math.ceil(scrollContainer.clientHeight / FILE_ROW_HEIGHT),
        ),
      );
      setRowCount((currentRowCount) => (
        currentRowCount === nextRowCount ? currentRowCount : nextRowCount
      ));
    };

    updateRowCount();
    if (typeof ResizeObserver === "undefined") return;
    const resizeObserver = new ResizeObserver(updateRowCount);
    resizeObserver.observe(scrollContainer);
    return () => resizeObserver.disconnect();
  }, []);

  return (
    <div className="file-tree__skeleton" ref={skeletonRef} role="status">
      <span className="sr-only">正在读取目录</span>
      {Array.from({ length: rowCount }, (_, index) => {
        const [nameWidth, modifiedWidth, sizeWidth] =
          FILE_TREE_SKELETON_WIDTHS[index % FILE_TREE_SKELETON_WIDTHS.length]!;
        return (
          <div className="file-tree__skeleton-row" key={`skeleton-${index}`}>
            <div className="file-tree__skeleton-cell">
              <Skeleton.Input active block size="small" style={{ width: nameWidth }} />
            </div>
            <div className="file-tree__skeleton-cell">
              <Skeleton.Input active block size="small" style={{ width: modifiedWidth }} />
            </div>
            <div className="file-tree__skeleton-cell file-tree__skeleton-cell--size">
              <Skeleton.Input active block size="small" style={{ width: sizeWidth }} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

export function FileTreeLoadingPlaceholder() {
  return (
    <aside className="file-tree file-tree--loading" aria-busy="true" aria-label="正在加载终端目录文件浏览器">
      <div className="file-tree__navigation file-tree__navigation--skeleton">
        <Skeleton.Input active block size="small" />
      </div>
      <div className="file-tree__summary">
        <Skeleton.Input active block size="small" style={{ width: "14rem" }} />
      </div>
      <div className="file-table" role="table" aria-label="正在读取当前目录内容">
        <div className="file-table__header" role="row">
          <span>名称</span>
          <span>修改时间</span>
          <span>大小</span>
        </div>
        <div className="file-tree__scroll file-tree__scroll--loading">
          <FileTreeRowsSkeleton />
        </div>
      </div>
    </aside>
  );
}

export function FileTree({
  scope,
  sessionId,
  capabilities,
  refreshRevision,
  onOpenEditor,
  onTaskEvent,
}: FileTreeProps) {
  const initialLocation = useMemo<DirectoryLocation>(
    () => ({
      directoryRef: scope.initialRef,
      displayPath: displayBrowserPath(scope.displayPath, scope.providerKind),
    }),
    [scope.displayPath, scope.initialRef, scope.providerKind],
  );
  const [history, setHistory] = useState<DirectoryLocation[]>([initialLocation]);
  const [historyIndex, setHistoryIndex] = useState(0);
  const [pathDraft, setPathDraft] = useState(initialLocation.displayPath);
  const [entries, setEntries] = useState<DirectoryEntry[]>([]);
  const [parentLocation, setParentLocation] = useState<DirectoryLocation | null>(null);
  const [loading, setLoading] = useState(false);
  const [selectedRef, setSelectedRef] = useState<string | null>(null);
  const [sortKey, setSortKey] = useState<FileSortKey>("name");
  const [sortDirection, setSortDirection] = useState<SortDirection>("ascending");
  const [directorySizes, setDirectorySizes] = useState<Map<string, CalculatedDirectorySize>>(
    () => new Map(),
  );
  const [sizeLoadingRef, setSizeLoadingRef] = useState<string | null>(null);
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [prompt, setPrompt] = useState<PromptState>(null);
  const [deleteEntry, setDeleteEntry] = useState<DirectoryEntry | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [sessionRecoveries, setSessionRecoveries] = useState<FileRecoveryEntry[]>([]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const requestSequenceRef = useRef(0);
  const handledRefreshRevisionRef = useRef(refreshRevision);
  const queryClient = useQueryClient();
  const currentLocation = history[historyIndex] ?? initialLocation;
  const remote = scope.providerKind === "ssh";

  const recoveriesQuery = useQuery({
    queryKey: ["file-recoveries"],
    queryFn: () => commandData(commands.listFileRecoveries()),
    enabled: scope.providerKind === "wsl",
    retry: false,
  });
  const recoveries = useMemo(() => {
    const byId = new Map<string, FileRecoveryEntry>();
    for (const recovery of recoveriesQuery.data ?? []) byId.set(recovery.id, recovery);
    for (const recovery of sessionRecoveries) byId.set(recovery.id, recovery);
    return [...byId.values()].sort((left, right) => right.createdAt.localeCompare(left.createdAt));
  }, [recoveriesQuery.data, sessionRecoveries]);

  const sortedEntries = useMemo(
    () => sortDirectoryEntries(entries, sortKey, sortDirection),
    [entries, sortDirection, sortKey],
  );
  const visibleEntries = useMemo<(DirectoryEntry | null)[]>(
    () => parentLocation ? [null, ...sortedEntries] : sortedEntries,
    [parentLocation, sortedEntries],
  );
  const summary = useMemo(() => summarizeDirectory(entries), [entries]);
  const virtualizer = useVirtualizer({
    count: visibleEntries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILE_ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => visibleEntries[index]?.entryRef ?? "parent-directory",
  });

  const loadLocation = useCallback(async (location: DirectoryLocation): Promise<boolean> => {
    const sequence = ++requestSequenceRef.current;
    setLoading(true);
    try {
      const listing = await commandData(
        remote
          ? commands.listRemoteDirectoryEntries({
              sessionId,
              path: location.directoryRef,
            })
          : commands.listDirectoryEntries({ directoryRef: location.directoryRef }),
      );
      if (requestSequenceRef.current !== sequence) return false;
      setEntries(listing.entries);
      setParentLocation(listing.parent ? {
        directoryRef: listing.parent.directoryRef,
        displayPath: displayBrowserPath(listing.parent.displayPath, scope.providerKind),
      } : null);
      setDirectorySizes(new Map());
      setSelectedRef(null);
      setPathDraft(location.displayPath);
      setMessage(null);
      if (scrollRef.current) scrollRef.current.scrollTop = 0;
      return true;
    } catch (error) {
      if (requestSequenceRef.current === sequence) setMessage(errorMessage(error));
      return false;
    } finally {
      if (requestSequenceRef.current === sequence) setLoading(false);
    }
  }, [remote, scope.providerKind, sessionId]);

  useEffect(() => {
    setHistory([initialLocation]);
    setHistoryIndex(0);
    setPathDraft(initialLocation.displayPath);
    void loadLocation(initialLocation);
    return () => {
      requestSequenceRef.current += 1;
    };
  }, [initialLocation, loadLocation, scope.id]);

  const commitLocation = useCallback(
    async (location: DirectoryLocation) => {
      if (!(await loadLocation(location))) return;
      setHistory((current) => {
        const previous = current.slice(0, historyIndex + 1);
        if (previous.at(-1)?.directoryRef !== location.directoryRef) previous.push(location);
        const bounded = previous.slice(-MAX_DIRECTORY_HISTORY);
        setHistoryIndex(bounded.length - 1);
        return bounded;
      });
    },
    [historyIndex, loadLocation],
  );

  const goToHistory = useCallback(
    async (nextIndex: number) => {
      const location = history[nextIndex];
      if (!location || nextIndex === historyIndex || !(await loadLocation(location))) return;
      setHistoryIndex(nextIndex);
    },
    [history, historyIndex, loadLocation],
  );

  const enterDirectory = useCallback(
    (entry: DirectoryEntry) => {
      if (!entry.isDirectory || entry.isSymlink || loading) return;
      void commitLocation({
        directoryRef: entry.entryRef,
        displayPath: displayBrowserPath(entry.displayPath, scope.providerKind),
      });
    },
    [commitLocation, loading, scope.providerKind],
  );

  const enterPath = useCallback(
    async (path: string) => {
      if (loading) return;
      try {
        const location = await commandData(
          remote
            ? commands.resolveRemoteDirectoryPath({
                sessionId,
                directoryRef: currentLocation.directoryRef,
                path,
              })
            : commands.resolveDirectoryPath({
                directoryRef: currentLocation.directoryRef,
                path,
              }),
        );
        await commitLocation({
          directoryRef: location.directoryRef,
          displayPath: displayBrowserPath(location.displayPath, scope.providerKind),
        });
      } catch (error) {
        setMessage(errorMessage(error));
      }
    },
    [commitLocation, currentLocation.directoryRef, loading, remote, scope.providerKind, sessionId],
  );

  const submitPath = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    await enterPath(pathDraft);
  };

  const calculateFolderSize = useCallback(async (entry: DirectoryEntry) => {
    if (loading || sizeLoadingRef || entry.isSymlink || !entry.isDirectory) return;
    setSizeLoadingRef(entry.entryRef);
    try {
      const result = await commandData(commands.calculateDirectorySize({ entryRef: entry.entryRef }));
      setDirectorySizes((current) => new Map(current).set(entry.entryRef, {
        sizeBytes: result.sizeBytes,
        skippedEntries: result.skippedEntries,
      }));
      setEntries((current) => current.map((item) =>
        item.entryRef === entry.entryRef ? { ...item, sizeBytes: result.sizeBytes } : item,
      ));
      setMessage(null);
    } catch (error) {
      setMessage(errorMessage(error));
    } finally {
      setSizeLoadingRef((current) => current === entry.entryRef ? null : current);
    }
  }, [loading, sizeLoadingRef]);

  const refreshCurrent = useCallback(
    () => loadLocation(currentLocation),
    [currentLocation, loadLocation],
  );

  useEffect(() => {
    if (handledRefreshRevisionRef.current === refreshRevision) return;
    handledRefreshRevisionRef.current = refreshRevision;
    void refreshCurrent();
  }, [refreshCurrent, refreshRevision]);

  const mutate = useCallback(
    async (operation: () => Promise<unknown>) => {
      try {
        await operation();
        setMessage(null);
        await refreshCurrent();
      } catch (error) {
        setMessage(errorMessage(error));
      }
    },
    [refreshCurrent],
  );

  const runFileOperation = useCallback(
    async (
      operation: (channel: Channel<FileOperationEvent>) => ReturnType<typeof commands.copyEntries>,
    ) => {
      const channel = new Channel<FileOperationEvent>();
      channel.onmessage = onTaskEvent;
      try {
        const response = await commandData(operation(channel));
        return response.result;
      } finally {
        channel.onmessage = () => undefined;
      }
    },
    [onTaskEvent],
  );

  const pasteInto = (targetDirectoryRef: string) => {
    if (!clipboard) return;
    void mutate(async () => {
      const request = {
        sourceRefs: clipboard.refs,
        targetDirectoryRef,
        conflictStrategy: "keepBoth" as const,
      };
      if (clipboard.mode === "cut") {
        await runFileOperation((channel) => commands.moveEntries(request, channel));
        setClipboard(null);
      } else {
        await runFileOperation((channel) => commands.copyEntries(request, channel));
      }
    });
  };

  const restoreRecovery = (recoveryId: string) => {
    void mutate(async () => {
      await runFileOperation((channel) => commands.restoreTrashedEntry({ recoveryId }, channel));
      setSessionRecoveries((current) => current.filter((item) => item.id !== recoveryId));
      await queryClient.invalidateQueries({ queryKey: ["file-recoveries"] });
    });
  };

  const currentDirectoryEntry = useMemo<DirectoryEntry>(
    () => ({
      entryRef: currentLocation.directoryRef,
      name: directoryName(currentLocation.displayPath),
      displayPath: currentLocation.displayPath,
      isDirectory: true,
      isSymlink: false,
      sizeBytes: null,
      modifiedAt: null,
    }),
    [currentLocation],
  );

  const copyPath = (path: string) => {
    void navigator.clipboard.writeText(path).catch((error: unknown) => setMessage(errorMessage(error)));
  };

  const changeSort = (key: FileSortKey) => {
    if (sortKey === key) {
      setSortDirection((current) => current === "ascending" ? "descending" : "ascending");
    } else {
      setSortKey(key);
      setSortDirection("ascending");
    }
  };

  const contextContent = (entry: DirectoryEntry) => {
    if (remote) {
      return (
        <ContextMenuContent>
          {entry.isDirectory && (
            <>
              <MenuItem icon={<FolderOpen size={14} />} onSelect={() => enterDirectory(entry)}>
                进入目录
              </MenuItem>
              <MenuItem
                icon={<LocateFixed size={14} />}
                disabled={!scope.synchronized || !capabilities.cwdTracking}
                onSelect={() =>
                  void mutate(() =>
                    commandData(commands.changeTerminalDirectory({ entryRef: entry.entryRef, sessionId })),
                  )
                }
              >
                设为当前目录
              </MenuItem>
            </>
          )}
          {entry.isDirectory && <ContextMenuSeparator />}
          <MenuItem onSelect={() => copyPath(entry.displayPath)}>复制路径</MenuItem>
        </ContextMenuContent>
      );
    }

    const targetDirectoryRef = entry.isDirectory && !entry.isSymlink
      ? entry.entryRef
      : currentLocation.directoryRef;
    return (
      <ContextMenuContent className="file-tree-context-menu">
        <div className="file-tree-context-menu__shortcuts" role="group" aria-label="常用文件操作">
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="在资源管理器中定位"
            aria-label="在资源管理器中定位"
            onSelect={() => void mutate(() => commandData(commands.revealEntry({ entryRef: entry.entryRef })))}
          >
            <LocateFixed size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="粘贴"
            aria-label="粘贴"
            disabled={!clipboard}
            onSelect={() => pasteInto(targetDirectoryRef)}
          >
            <ClipboardPaste size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="剪切"
            aria-label="剪切"
            onSelect={() => setClipboard({ refs: [entry.entryRef], mode: "cut" })}
          >
            <Scissors size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="复制"
            aria-label="复制"
            onSelect={() => setClipboard({ refs: [entry.entryRef], mode: "copy" })}
          >
            <Copy size={16} aria-hidden="true" />
          </ContextMenuItem>
        </div>
        <ContextMenuSeparator />
        <MenuItem
          icon={<FolderOpen size={14} />}
          disabled={!entry.isDirectory || entry.isSymlink}
          onSelect={() => enterDirectory(entry)}
        >
          打开
        </MenuItem>
        <MenuItem
          icon={<Pencil size={14} />}
          disabled={entry.isDirectory}
          onSelect={() => onOpenEditor(entry)}
        >
          编辑
        </MenuItem>
        <MenuItem icon={<RefreshCw size={14} />} onSelect={() => void refreshCurrent()}>
          刷新
        </MenuItem>
        <MenuItem
          icon={<TextCursorInput size={14} />}
          onSelect={() => setPrompt({ type: "rename", entry })}
        >
          重命名
        </MenuItem>
        <MenuItem
          destructive
          icon={<Trash2 size={14} />}
          onSelect={() => setDeleteEntry(entry)}
        >
          删除
        </MenuItem>
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <MoreHorizontal size={14} aria-hidden="true" />
            <span>更多</span>
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            <MenuItem icon={<Copy size={14} />} onSelect={() => copyPath(entry.displayPath)}>
              复制路径
            </MenuItem>
            <MenuItem
              icon={<FolderPlus size={14} />}
              onSelect={() => setPrompt({ type: "createDirectory", parentRef: targetDirectoryRef })}
            >
              新建文件夹
            </MenuItem>
            <MenuItem
              icon={<FilePlus2 size={14} />}
              onSelect={() => setPrompt({ type: "createFile", parentRef: targetDirectoryRef })}
            >
              新建文件
            </MenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
      </ContextMenuContent>
    );
  };

  return (
    <aside className="file-tree" aria-label={remote ? "SSH 远程目录文件浏览器" : "终端目录文件浏览器"}>
      <div className="file-tree__navigation">
        <button
          className="icon-button"
          type="button"
          title="上一条路径"
          aria-label="上一条路径"
          disabled={loading || historyIndex === 0}
          onClick={() => void goToHistory(historyIndex - 1)}
        >
          <ChevronLeft size={18} />
        </button>
        <button
          className="icon-button"
          type="button"
          title="下一条路径"
          aria-label="下一条路径"
          disabled={loading || historyIndex >= history.length - 1}
          onClick={() => void goToHistory(historyIndex + 1)}
        >
          <ChevronRight size={18} />
        </button>
        <form className="file-tree__path-form" onSubmit={(event) => void submitPath(event)}>
          <input
            value={pathDraft}
            aria-label="目录路径"
            spellCheck={false}
            autoComplete="off"
            disabled={loading}
            onChange={(event) => setPathDraft(event.target.value)}
            onFocus={(event) => event.currentTarget.select()}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                setPathDraft(currentLocation.displayPath);
                event.currentTarget.blur();
              }
            }}
          />
          <button className="icon-button" type="submit" title="进入路径" aria-label="进入路径" disabled={loading}>
            <Search size={17} />
          </button>
        </form>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button className="icon-button" type="button" title="路径历史" aria-label="路径历史">
              <Clock3 size={17} />
            </button>
          </DropdownMenuTrigger>
            <DropdownMenuContent className="file-tree__history-menu" align="end">
              {[...history].reverse().map((location, reverseIndex) => {
                const index = history.length - reverseIndex - 1;
                return (
                  <DropdownItem
                    key={`${location.directoryRef}-${index}`}
                    disabled={loading || index === historyIndex}
                    onSelect={() => void goToHistory(index)}
                  >
                    <code title={location.displayPath}>{location.displayPath}</code>
                  </DropdownItem>
                );
              })}
            </DropdownMenuContent>
        </DropdownMenu>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button className="icon-button" type="button" title="更多操作" aria-label="更多操作">
              <MoreVertical size={18} />
            </button>
          </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownItem icon={<RefreshCw size={14} />} onSelect={() => void refreshCurrent()}>
                刷新
              </DropdownItem>
              {!remote && (
                <>
                  <DropdownItem
                    icon={<FilePlus2 size={14} />}
                    onSelect={() => setPrompt({ type: "createFile", parentRef: currentLocation.directoryRef })}
                  >
                    新建文件
                  </DropdownItem>
                  <DropdownItem
                    icon={<FolderPlus size={14} />}
                    onSelect={() => setPrompt({ type: "createDirectory", parentRef: currentLocation.directoryRef })}
                  >
                    新建目录
                  </DropdownItem>
                  <DropdownItem disabled={!clipboard} onSelect={() => pasteInto(currentDirectoryEntry.entryRef)}>
                    粘贴到当前目录
                  </DropdownItem>
                </>
              )}
            </DropdownMenuContent>
        </DropdownMenu>
      </div>

      <div className="file-tree__summary" aria-live="polite">
        {loading ? (
          <span><RefreshCw className="is-spinning" size={15} />正在读取目录…</span>
        ) : (
          <span>
            共 <strong>{summary.fileCount}</strong> 个文件，<strong>{summary.directoryCount}</strong> 个文件夹，
            <strong>{formatFileSize(summary.totalBytes)}</strong>
          </span>
        )}
      </div>

      {!scope.synchronized && (
        <div className="file-tree__notice">
          {remote
            ? "远程 Shell 不支持目录标记，文件树可浏览但无法跟随 cd 自动同步"
            : "当前 Shell 为原始模式，文件浏览目录未自动同步"}
        </div>
      )}
      {message && <div className="file-tree__error" role="status">{message}</div>}
      {!remote && clipboard && (
        <div className="file-tree__clipboard">
          {clipboard.mode === "cut" ? "已剪切" : "已复制"} {clipboard.refs.length} 个项目
          <button type="button" onClick={() => setClipboard(null)}>取消</button>
        </div>
      )}
      {scope.providerKind === "wsl" && recoveries.length > 0 && (
        <div className="file-tree__recovery">
          <span title={recoveries[0]?.displayPath}>WSL 恢复区 · {recoveries.length} 项</span>
          <button type="button" onClick={() => restoreRecovery(recoveries[0]!.id)}>
            <RotateCcw size={13} />恢复最近一项
          </button>
        </div>
      )}

      <div
        className="file-table"
        role="table"
        aria-busy={loading}
        aria-label="当前目录内容"
        aria-rowcount={loading ? undefined : visibleEntries.length}
      >
        <div className="file-table__header" role="row">
          <SortButton
            label="名称"
            sortKey="name"
            activeKey={sortKey}
            direction={sortDirection}
            onSelect={changeSort}
          />
          <SortButton
            label="修改时间"
            sortKey="modifiedAt"
            activeKey={sortKey}
            direction={sortDirection}
            onSelect={changeSort}
          />
          <SortButton
            label="大小"
            sortKey="sizeBytes"
            activeKey={sortKey}
            direction={sortDirection}
            onSelect={changeSort}
            end
          />
        </div>
        <ContextMenu>
          <ContextMenuTrigger asChild>
            <div
              className={`file-tree__scroll${loading ? " file-tree__scroll--loading" : ""}`}
              ref={scrollRef}
              onClick={() => setSelectedRef(null)}
              onDragOver={(event) => { if (!remote) event.preventDefault(); }}
              onDrop={(event) => {
                if (remote) return;
                const sourceRef = event.dataTransfer.getData("application/x-tools-entry-ref");
                if (!sourceRef) return;
                event.preventDefault();
                void mutate(() =>
                  runFileOperation((channel) =>
                    commands.moveEntries({
                      sourceRefs: [sourceRef],
                      targetDirectoryRef: currentLocation.directoryRef,
                      conflictStrategy: "keepBoth",
                    }, channel),
                  ),
                );
              }}
            >
              {loading ? (
                <FileTreeRowsSkeleton />
              ) : (
              <div className="file-tree__virtual" style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((item) => {
                  const entry = visibleEntries[item.index];
                  const classNames = [
                    "file-row",
                    item.index % 2 === 1 ? "is-alternate" : "",
                    selectedRef === (entry?.entryRef ?? "parent-directory") ? "is-selected" : "",
                  ].filter(Boolean).join(" ");
                  if (!entry) {
                    return (
                      <div
                        key="parent-directory"
                        className={`${classNames} file-row--parent`}
                        role="row"
                        aria-rowindex={item.index + 1}
                        style={{ transform: `translateY(${item.start}px)` }}
                        onClick={(event) => {
                          event.stopPropagation();
                          setSelectedRef("parent-directory");
                        }}
                        onDoubleClick={() => {
                          if (parentLocation) void commitLocation(parentLocation);
                        }}
                      >
                        <div className="file-row__name" role="cell">
                          <FileTypeIcon name=".." isDirectory />
                          <span title={parentLocation?.displayPath ?? "返回上一级目录"}>..</span>
                        </div>
                        <span className="file-row__modified" role="cell">—</span>
                        <span className="file-row__size" role="cell">—</span>
                      </div>
                    );
                  }
                  const calculatedSize = directorySizes.get(entry.entryRef);
                  const calculatingSize = sizeLoadingRef === entry.entryRef;
                  const sizeTitle = calculatedSize
                    ? `重新统计文件夹大小：${formatFileSize(calculatedSize.sizeBytes)}${calculatedSize.skippedEntries > 0 ? `，已跳过 ${calculatedSize.skippedEntries} 项` : ""}`
                    : "统计文件夹大小";
                  return (
                    <ContextMenu key={entry.entryRef}>
                      <ContextMenuTrigger asChild>
                        <div
                          className={classNames}
                          role="row"
                          aria-rowindex={item.index + 1}
                          draggable={!remote && !entry.isSymlink}
                          style={{ transform: `translateY(${item.start}px)` }}
                          onClick={(event) => {
                            event.stopPropagation();
                            setSelectedRef(entry.entryRef);
                          }}
                          onDoubleClick={() => {
                            if (entry.isDirectory) enterDirectory(entry);
                            else if (!remote) onOpenEditor(entry);
                          }}
                          onDragStart={(event) => {
                            event.dataTransfer.effectAllowed = "copyMove";
                            event.dataTransfer.setData("application/x-tools-entry-ref", entry.entryRef);
                          }}
                          onDragOver={(event) => {
                            if (!remote && entry.isDirectory && !entry.isSymlink) event.preventDefault();
                          }}
                          onDrop={(event) => {
                            if (remote || !entry.isDirectory || entry.isSymlink) return;
                            const sourceRef = event.dataTransfer.getData("application/x-tools-entry-ref");
                            if (!sourceRef || sourceRef === entry.entryRef) return;
                            event.preventDefault();
                            event.stopPropagation();
                            void mutate(() =>
                              runFileOperation((channel) =>
                                commands.moveEntries({
                                  sourceRefs: [sourceRef],
                                  targetDirectoryRef: entry.entryRef,
                                  conflictStrategy: "keepBoth",
                                }, channel),
                              ),
                            );
                          }}
                        >
                          <div className="file-row__name" role="cell">
                            <FileTypeIcon name={entry.name} isDirectory={entry.isDirectory} />
                            <span title={entry.displayPath}>{entry.name}</span>
                          </div>
                          <time className="file-row__modified" role="cell" dateTime={entry.modifiedAt ?? undefined}>
                            {formatModifiedTime(entry.modifiedAt)}
                          </time>
                          <div className="file-row__size" role="cell">
                            {entry.isDirectory && remote ? (
                              "—"
                            ) : entry.isDirectory ? (
                              <button
                                className={`file-row__size-action${calculatedSize ? " is-calculated" : ""}`}
                                type="button"
                                title={sizeTitle}
                                aria-label={`${sizeTitle}：${entry.name}`}
                                disabled={
                                  entry.isSymlink
                                  || loading
                                  || (sizeLoadingRef !== null && !calculatingSize)
                                }
                                aria-busy={calculatingSize}
                                onPointerDown={(event) => event.stopPropagation()}
                                onDoubleClick={(event) => event.stopPropagation()}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  void calculateFolderSize(entry);
                                }}
                              >
                                {calculatingSize ? (
                                  <><RefreshCw className="is-spinning" size={14} /><span>计算中</span></>
                                ) : calculatedSize ? (
                                  formatFileSize(calculatedSize.sizeBytes)
                                ) : (
                                  <><FolderOpen size={17} /><Search size={11} /></>
                                )}
                              </button>
                            ) : (
                              formatFileSize(entry.sizeBytes ?? 0)
                            )}
                          </div>
                        </div>
                      </ContextMenuTrigger>
                      {contextContent(entry)}
                    </ContextMenu>
                  );
                })}
                {visibleEntries.length === 0 && (
                  <div className="file-tree__empty">当前目录为空</div>
                )}
              </div>
              )}
            </div>
          </ContextMenuTrigger>
            <ContextMenuContent>
              <MenuItem icon={<RefreshCw size={14} />} onSelect={() => void refreshCurrent()}>
                刷新
              </MenuItem>
              {!remote && (
                <>
                  <MenuItem
                    icon={<FilePlus2 size={14} />}
                    onSelect={() => setPrompt({ type: "createFile", parentRef: currentLocation.directoryRef })}
                  >
                    新建文件
                  </MenuItem>
                  <MenuItem
                    icon={<FolderPlus size={14} />}
                    onSelect={() => setPrompt({ type: "createDirectory", parentRef: currentLocation.directoryRef })}
                  >
                    新建目录
                  </MenuItem>
                  <MenuItem disabled={!clipboard} onSelect={() => pasteInto(currentDirectoryEntry.entryRef)}>
                    粘贴到当前目录
                  </MenuItem>
                </>
              )}
              <ContextMenuSeparator />
              <MenuItem onSelect={() => copyPath(currentLocation.displayPath)}>复制当前路径</MenuItem>
            </ContextMenuContent>
        </ContextMenu>
      </div>

      <TextPromptDialog
        open={prompt !== null}
        title={prompt?.type === "rename" ? "重命名" : prompt?.type === "createDirectory" ? "新建目录" : "新建文件"}
        label="名称"
        initialValue={prompt?.type === "rename" ? prompt.entry.name : ""}
        onOpenChange={(open) => !open && setPrompt(null)}
        onSubmit={(name) => {
          const action = prompt;
          setPrompt(null);
          if (!action) return;
          void mutate(() => {
            if (action.type === "rename") {
              return commandData(commands.renameEntry({ entryRef: action.entry.entryRef, newName: name }));
            }
            const request = { parentRef: action.parentRef, name };
            return action.type === "createDirectory"
              ? commandData(commands.createDirectory(request))
              : commandData(commands.createFile(request));
          });
        }}
      />
      <ConfirmDialog
        open={deleteEntry !== null}
        contentClassName="terminal-dialog"
        title="删除项目"
        description={
          scope.providerKind === "windows"
            ? `“${deleteEntry?.name ?? ""}”将移入 Windows 回收站。`
            : `“${deleteEntry?.name ?? ""}”将移入 WSL 应用恢复区。`
        }
        onOpenChange={(open) => !open && setDeleteEntry(null)}
        onConfirm={() => {
          const entry = deleteEntry;
          setDeleteEntry(null);
          if (!entry) return;
          void mutate(async () => {
            const result = await commandData(commands.trashEntries({ entryRefs: [entry.entryRef] }));
            if (result.recoveryIds.length === 0) return;
            const createdAt = new Date().toISOString();
            setSessionRecoveries((current) => [
              ...result.recoveryIds.map((id) => ({
                id,
                providerKind: "wsl" as const,
                displayPath: entry.displayPath,
                createdAt,
              })),
              ...current,
            ]);
            await queryClient.invalidateQueries({ queryKey: ["file-recoveries"] });
          });
        }}
      />
    </aside>
  );
}

function SortButton({
  label,
  sortKey,
  activeKey,
  direction,
  onSelect,
  end = false,
}: {
  label: string;
  sortKey: FileSortKey;
  activeKey: FileSortKey;
  direction: SortDirection;
  onSelect: (key: FileSortKey) => void;
  end?: boolean;
}) {
  const active = activeKey === sortKey;
  return (
    <button
      className={`file-table__sort${active ? " is-active" : ""}${end ? " is-end" : ""}`}
      type="button"
      role="columnheader"
      aria-sort={active ? direction : "none"}
      onClick={() => onSelect(sortKey)}
    >
      <span>{label}</span>
      {active ? (
        direction === "ascending" ? <ArrowUp size={14} /> : <ArrowDown size={14} />
      ) : (
        <ChevronsUpDown size={14} />
      )}
    </button>
  );
}

function formatModifiedTime(value: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).format(date).replaceAll("/", "-");
}

function directoryName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? path;
}

function MenuItem({
  children,
  icon,
  destructive = false,
  disabled = false,
  onSelect,
}: {
  children: ReactNode;
  icon?: ReactNode;
  destructive?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}) {
  return (
    <ContextMenuItem
      variant={destructive ? "destructive" : "default"}
      disabled={disabled}
      onSelect={onSelect}
    >
      {icon}<span>{children}</span>
    </ContextMenuItem>
  );
}

function DropdownItem({
  children,
  icon,
  disabled = false,
  onSelect,
}: {
  children: ReactNode;
  icon?: ReactNode;
  disabled?: boolean;
  onSelect: () => void;
}) {
  return (
    <DropdownMenuItem disabled={disabled} onSelect={onSelect}>
      {icon}<span>{children}</span>
    </DropdownMenuItem>
  );
}
