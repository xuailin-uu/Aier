import { finishNativeDrag, leaveNativeDrop } from "../../lib/native-drag";
import { allowTerminalEntryDrop, dragTerminalEntry, takeTerminalEntryDrop } from "./entry-drag";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Channel } from "@tauri-apps/api/core";
import Skeleton from "antd/es/skeleton";
import { toast } from "sonner";
import {
  ArrowDown,
  ArrowUp,
  Archive,
  ArchiveRestore,
  Cable,
  ChevronLeft,
  ChevronRight,
  ChevronsUpDown,
  ClipboardPaste,
  Clock3,
  Copy,
  Download,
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
  Upload,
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
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  DirectoryListing,
  DirectoryScope,
  FileOperationEvent,
  FileRecoveryEntry,
  RemoteFileOperationResult,
  ShellCapabilities,
} from "../../lib/ipc/bindings";
import {
  displayBrowserPath,
  formatFileSize,
  formatUnixPermissions,
  formatUserGroup,
  isHiddenDirectoryEntry,
  sortDirectoryEntries,
  summarizeDirectory,
  type FileSortKey,
  type SortDirection,
} from "./file-browser-model";
import { MAX_DIRECTORY_HISTORY, type RemoteDirectories } from "./remote-directories";
import { FileTypeIcon } from "./FileTypeIcon";
import { commandData, errorMessage } from "./ipc";
import { TextPromptDialog } from "./TerminalDialogs";

type PromptState =
  | { type: "createFile" | "createDirectory"; parentRef: string }
  | { type: "rename"; entry: DirectoryEntry }
  | null;
type ClipboardState = { entries: DirectoryEntry[]; mode: "copy" | "cut" } | null;
type DirectoryLocation = { directoryRef: string; displayPath: string };
type CalculatedDirectorySize = { sizeBytes: number; skippedEntries: number };
type FileTableColumnKey = "name" | "modifiedAt" | "sizeBytes" | "permissions" | "userGroup";
type FileTableColumn = {
  key: FileTableColumnKey;
  label: string;
  gridTrack: string;
  minWidthRem: number;
  sortKey?: FileSortKey;
};

type FileTreeProps = {
  scope: DirectoryScope;
  directories: RemoteDirectories;
  scopeError?: string | undefined;
  onRetryScope?: () => void;
  sessionId: string;
  capabilities: ShellCapabilities;
  visible: boolean;
  refreshRevision: number;
  onOpenEditor: (entry: DirectoryEntry, remoteSessionId?: string) => void;
  onTaskEvent: (event: FileOperationEvent) => void;
};

const FILE_ROW_HEIGHT = 32;
const FILE_TREE_SKELETON_MIN_ROWS = 8;
const FILE_TREE_SKELETON_INITIAL_ROWS = 16;
const FILE_TREE_SKELETON_MAX_ROWS = 48;
const FILE_TABLE_COLUMNS: readonly FileTableColumn[] = [
  { key: "name", label: "名称", gridTrack: "minmax(8rem, 1fr)", minWidthRem: 8, sortKey: "name" },
  { key: "modifiedAt", label: "修改时间", gridTrack: "9.5rem", minWidthRem: 9.5, sortKey: "modifiedAt" },
  { key: "sizeBytes", label: "大小", gridTrack: "5rem", minWidthRem: 5, sortKey: "sizeBytes" },
  { key: "permissions", label: "权限", gridTrack: "7rem", minWidthRem: 7 },
  { key: "userGroup", label: "用户组", gridTrack: "7rem", minWidthRem: 7 },
];
const DEFAULT_FILE_TABLE_COLUMNS = FILE_TABLE_COLUMNS.slice(0, 3);
const DEFAULT_REMOTE_COLUMN_KEYS = DEFAULT_FILE_TABLE_COLUMNS.map((column) => column.key);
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

function FileTreeRowsSkeleton({
  columns = DEFAULT_FILE_TABLE_COLUMNS,
}: {
  columns?: readonly FileTableColumn[];
}) {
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
    <div className="file-tree__skeleton" ref={skeletonRef} role="status" aria-label="目录加载中">
      {Array.from({ length: rowCount }, (_, index) => {
        const widths = FILE_TREE_SKELETON_WIDTHS[index % FILE_TREE_SKELETON_WIDTHS.length]!;
        return (
          <div className="file-tree__skeleton-row" key={`skeleton-${index}`}>
            {columns.map((column, columnIndex) => (
              <div
                className={`file-tree__skeleton-cell${column.key === "sizeBytes" ? " file-tree__skeleton-cell--size" : ""}`}
                key={column.key}
              >
                <Skeleton.Input
                  active
                  block
                  size="small"
                  style={{ width: widths[columnIndex % widths.length] }}
                />
              </div>
            ))}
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
      <div className="file-table" role="table" aria-label="当前目录内容">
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
  directories,
  scopeError,
  onRetryScope,
  sessionId,
  capabilities,
  visible,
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
  const [confirmReader, setConfirmReader] = useState(false);
  const [menuRef, setMenuRef] = useState<string>();
  const [refreshing, setRefreshing] = useState(false);
  const revision = useSyncExternalStore(directories.subscribe, directories.revision) + refreshRevision;
  const [loading, setLoading] = useState(false);
  const [selectedRef, setSelectedRef] = useState<string | null>(null);
  const [sortKey, setSortKey] = useState<FileSortKey>("name");
  const [sortDirection, setSortDirection] = useState<SortDirection>("ascending");
  const [showHiddenFiles, setShowHiddenFiles] = useState(false);
  const [remoteVisibleColumns, setRemoteVisibleColumns] = useState<Set<FileTableColumnKey>>(
    () => new Set(DEFAULT_REMOTE_COLUMN_KEYS),
  );
  const [directorySizes, setDirectorySizes] = useState<Map<string, CalculatedDirectorySize>>(
    () => new Map(),
  );
  const [sizeLoadingRef, setSizeLoadingRef] = useState<string | null>(null);
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [prompt, setPrompt] = useState<PromptState>(null);
  const [deleteEntry, setDeleteEntry] = useState<DirectoryEntry | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [remoteOperation, setRemoteOperation] = useState<string | null>(null);
  const [sessionRecoveries, setSessionRecoveries] = useState<FileRecoveryEntry[]>([]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const requestSequenceRef = useRef(0);
  const handledRefreshRevisionRef = useRef(revision);
  const queryClient = useQueryClient();
  const currentLocation = history[historyIndex] ?? initialLocation;
  const remote = scope.providerKind === "ssh";

  const recoveriesQuery = useQuery({
    queryKey: ["file-recoveries"],
    queryFn: () => commandData(commands.listFileRecoveries()),
    enabled: visible && scope.providerKind === "wsl",
    retry: false,
  });
  const recoveries = useMemo(() => {
    const byId = new Map<string, FileRecoveryEntry>();
    for (const recovery of recoveriesQuery.data ?? []) byId.set(recovery.id, recovery);
    for (const recovery of sessionRecoveries) byId.set(recovery.id, recovery);
    return [...byId.values()].sort((left, right) => right.createdAt.localeCompare(left.createdAt));
  }, [recoveriesQuery.data, sessionRecoveries]);

  const filteredEntries = useMemo(
    () => showHiddenFiles ? entries : entries.filter((entry) => !isHiddenDirectoryEntry(entry)),
    [entries, showHiddenFiles],
  );
  const sortedEntries = useMemo(
    () => sortDirectoryEntries(filteredEntries, sortKey, sortDirection),
    [filteredEntries, sortDirection, sortKey],
  );
  const visibleEntries = useMemo<(DirectoryEntry | null)[]>(
    () => parentLocation ? [null, ...sortedEntries] : sortedEntries,
    [parentLocation, sortedEntries],
  );
  const summary = useMemo(() => summarizeDirectory(filteredEntries), [filteredEntries]);
  const tableColumns = useMemo(
    () => remote
      ? FILE_TABLE_COLUMNS.filter((column) => remoteVisibleColumns.has(column.key))
      : DEFAULT_FILE_TABLE_COLUMNS,
    [remote, remoteVisibleColumns],
  );
  const tableLayoutStyle = useMemo(() => ({
    "--file-table-columns": tableColumns.map((column) => column.gridTrack).join(" "),
    "--file-table-min-width": `${tableColumns.reduce(
      (width, column) => width + column.minWidthRem,
      0,
    )}rem`,
  }) as CSSProperties, [tableColumns]);
  const virtualizer = useVirtualizer({
    count: visibleEntries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILE_ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => visibleEntries[index]?.entryRef ?? "parent-directory",
  });

  const loadLocation = useCallback(async (location: DirectoryLocation, useSnapshot = true): Promise<boolean> => {
    const sequence = ++requestSequenceRef.current;
    const generation = directories.revision();
    const current = () => requestSequenceRef.current === sequence && directories.revision() === generation;
    const cached = remote && useSnapshot ? directories.snapshot(location.directoryRef) : undefined;
    setLoading(!cached);
    setRefreshing(!!cached);
    function display(listing: DirectoryListing, navigating: boolean) {
      setEntries(listing.entries);
      setParentLocation(listing.parent ? {
        directoryRef: listing.parent.directoryRef,
        displayPath: displayBrowserPath(listing.parent.displayPath, scope.providerKind),
      } : null);
      if (navigating) {
        setDirectorySizes(new Map());
        setSelectedRef(null);
        setPathDraft(location.displayPath);
        setMessage(null);
        if (scrollRef.current) scrollRef.current.scrollTop = 0;
      }
    }
    async function fetchListing() {
      try {
        const listing = remote ? await directories.read(location.directoryRef)
          : await commandData(commands.listDirectoryEntries({ directoryRef: location.directoryRef }));
        if (!current()) return false;
        display(listing, !cached);
        return true;
      } catch (error) {
        if (current()) {
          if (cached || (remote && !useSnapshot)) {
            setEntries([]);
            setSelectedRef(null);
          }
          setMessage(errorMessage(error));
        }
        return false;
      } finally {
        if (current()) {
          setLoading(false);
          setRefreshing(false);
        }
      }
    }
    if (!cached) return fetchListing();
    display(cached, true);
    void fetchListing();
    return true;
  }, [directories, remote, scope.providerKind]);

  useEffect(() => {
    setHistory([initialLocation]);
    setHistoryIndex(0);
    setPathDraft(initialLocation.displayPath);
    setClipboard(null);
    setPrompt(null);
    setDeleteEntry(null);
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
    () => {
      if (scopeError && onRetryScope) onRetryScope();
      return loadLocation(currentLocation, false);
    },
    [currentLocation, loadLocation, onRetryScope, scopeError],
  );

  useEffect(() => {
    if (!visible || handledRefreshRevisionRef.current === revision) return;
    handledRefreshRevisionRef.current = revision;
    void refreshCurrent();
  }, [refreshCurrent, revision, visible]);

  const mutate = useCallback(
    async (operation: () => Promise<unknown>) => {
      try {
        await operation();
        setMessage(null);
        if (remote) directories.invalidate();
        else await refreshCurrent();
      } catch (error) {
        setMessage(errorMessage(error));
      }
    },
    [directories, refreshCurrent, remote],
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
    if (remote) {
      void runRemoteOperation(
        clipboard.mode === "cut" ? "移动" : "复制",
        async () => {
          let result: RemoteFileOperationResult | null = null;
          for (const entry of clipboard.entries) {
            const request = {
              sessionId,
              entryPath: entry.entryRef,
              isDirectory: entry.isDirectory,
              targetDirectory: targetDirectoryRef,
            };
            result = await commandData(
              clipboard.mode === "cut"
                ? commands.moveRemoteEntry(request)
                : commands.copyRemoteEntry(request),
            );
          }
          if (clipboard.mode === "cut") setClipboard(null);
          return result;
        },
        true,
      );
      return;
    }
    void mutate(async () => {
      const request = {
        sourceRefs: clipboard.entries.map((entry) => entry.entryRef),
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
      isHidden: false,
      sizeBytes: null,
      modifiedAt: null,
      permissions: null,
      userId: null,
      groupId: null,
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

  const setRemoteColumnVisibility = (key: FileTableColumnKey, visible: boolean) => {
    setRemoteVisibleColumns((current) => {
      if (visible === current.has(key) || (!visible && current.size === 1)) return current;
      const next = new Set(current);
      if (visible) next.add(key);
      else next.delete(key);
      return next;
    });
  };

  const runRemoteOperation = useCallback(
    async (
      label: string,
      operation: () => Promise<RemoteFileOperationResult | null>,
      refreshAfter = false,
    ) => {
      if (remoteOperation) return;
      setRemoteOperation(label);
      try {
        const result = await operation();
        if (!result) return;
        if (refreshAfter) directories.invalidate();
        setMessage(null);
        toast.success(`${label}完成`, result.outputPath ? { description: result.outputPath } : undefined);
      } catch (error) {
        setMessage(errorMessage(error));
      } finally {
        setRemoteOperation(null);
      }
    },
    [directories, remoteOperation],
  );

  const contextContent = (entry: DirectoryEntry) => {
    const targetDirectoryRef = entry.isDirectory && !entry.isSymlink
      ? entry.entryRef
      : currentLocation.directoryRef;
    const operationRequest = {
      sessionId,
      entryPath: entry.entryRef,
      isDirectory: entry.isDirectory,
    };
    const busy = remote && (refreshing || remoteOperation !== null);
    return (
      <ContextMenuContent className="file-tree-context-menu terminal-scroll-surface">
        <div className="file-tree-context-menu__shortcuts" role="group" aria-label="常用文件操作">
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title={remote ? "设为当前目录" : "在资源管理器中定位"}
            aria-label={remote ? "设为当前目录" : "在资源管理器中定位"}
            disabled={busy || (remote && (!entry.isDirectory || !scope.synchronized || !capabilities.cwdTracking))}
            onSelect={() => {
              if (remote) {
                void mutate(() =>
                  commandData(commands.changeTerminalDirectory({ entryRef: entry.entryRef, sessionId })),
                );
                return;
              }
              void mutate(() => commandData(commands.revealEntry({ entryRef: entry.entryRef })));
            }}
          >
            <LocateFixed size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="粘贴"
            aria-label="粘贴"
            disabled={!clipboard || busy}
            onSelect={() => pasteInto(targetDirectoryRef)}
          >
            <ClipboardPaste size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="剪切"
            aria-label="剪切"
            disabled={busy}
            onSelect={() => setClipboard({ entries: [entry], mode: "cut" })}
          >
            <Scissors size={16} aria-hidden="true" />
          </ContextMenuItem>
          <ContextMenuItem
            className="file-tree-context-menu__shortcut"
            title="复制"
            aria-label="复制"
            disabled={busy || (remote && entry.isSymlink)}
            onSelect={() => setClipboard({ entries: [entry], mode: "copy" })}
          >
            <Copy size={16} aria-hidden="true" />
          </ContextMenuItem>
        </div>
        <ContextMenuSeparator />
        {remote && (
          <>
            <MenuItem
              icon={<Download size={14} />}
              disabled={busy || entry.isSymlink}
              onSelect={() => void runRemoteOperation(
                "下载",
                () => commandData(commands.downloadRemoteEntry(operationRequest)),
              )}
            >
              下载到
            </MenuItem>
            <MenuItem
              icon={<Upload size={14} />}
              disabled={busy}
              onSelect={() => void runRemoteOperation(
                "上传文件",
                () => commandData(commands.uploadRemoteFiles({ sessionId, targetDirectory: targetDirectoryRef })),
                true,
              )}
            >
              上传文件
            </MenuItem>
            <MenuItem
              icon={<FolderOpen size={14} />}
              disabled={busy}
              onSelect={() => void runRemoteOperation(
                "上传文件夹",
                () => commandData(commands.uploadRemoteDirectory({ sessionId, targetDirectory: targetDirectoryRef })),
                true,
              )}
            >
              上传文件夹
            </MenuItem>
            <ContextMenuSub>
              <ContextMenuSubTrigger disabled={busy}>
                <Cable size={14} aria-hidden="true" />
                <span>SCP</span>
              </ContextMenuSubTrigger>
              <ContextMenuSubContent className="terminal-scroll-surface">
                <MenuItem
                  icon={<Download size={14} />}
                  disabled={busy || entry.isSymlink}
                  onSelect={() => void runRemoteOperation(
                    "SCP 下载",
                    () => commandData(commands.scpDownloadRemoteEntry(operationRequest)),
                  )}
                >
                  SCP下载
                </MenuItem>
                <MenuItem
                  icon={<Upload size={14} />}
                  disabled={busy}
                  onSelect={() => void runRemoteOperation(
                    "SCP 文件上传",
                    () => commandData(commands.scpUploadRemoteFile({
                      sessionId,
                      targetDirectory: targetDirectoryRef,
                    })),
                    true,
                  )}
                >
                  SCP文件上传
                </MenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
            <MenuItem
              icon={<Archive size={14} />}
              disabled={busy || entry.isSymlink}
              onSelect={() => void runRemoteOperation(
                "压缩",
                () => commandData(commands.compressRemoteEntry(operationRequest)),
                true,
              )}
            >
              压缩
            </MenuItem>
            <MenuItem
              icon={<ArchiveRestore size={14} />}
              disabled={busy || entry.isDirectory || entry.isSymlink || !isExtractableArchive(entry.name)}
              onSelect={() => void runRemoteOperation(
                "解压",
                () => commandData(commands.extractRemoteArchive(operationRequest)),
                true,
              )}
            >
              解压
            </MenuItem>
            <ContextMenuSeparator />
          </>
        )}
        <MenuItem
          icon={<FolderOpen size={14} />}
          disabled={busy || !entry.isDirectory || entry.isSymlink}
          onSelect={() => enterDirectory(entry)}
        >
          打开
        </MenuItem>
        <MenuItem
          icon={<Pencil size={14} />}
          disabled={busy || entry.isDirectory || entry.isSymlink}
          onSelect={() => onOpenEditor(entry, remote ? sessionId : undefined)}
        >
          编辑
        </MenuItem>
        <MenuItem disabled={busy} icon={<RefreshCw size={14} />} onSelect={() => void refreshCurrent()}>
          刷新
        </MenuItem>
        <MenuItem
          icon={<TextCursorInput size={14} />}
          disabled={busy}
          onSelect={() => setPrompt({ type: "rename", entry })}
        >
          重命名
        </MenuItem>
        <ContextMenuSub>
          <ContextMenuSubTrigger disabled={busy}>
            <MoreHorizontal size={14} aria-hidden="true" />
            <span>更多</span>
          </ContextMenuSubTrigger>
          <ContextMenuSubContent className="terminal-scroll-surface">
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
        <ContextMenuSeparator />
        <MenuItem
          destructive
          icon={<Trash2 size={14} />}
          disabled={busy}
          onSelect={() => setDeleteEntry(entry)}
        >
          删除
        </MenuItem>
      </ContextMenuContent>
    );
  };

  const parentCell = (column: FileTableColumn) => {
    if (column.key === "name") {
      return (
        <div className="file-row__name" key={column.key} role="cell">
          <FileTypeIcon name=".." isDirectory />
          <span title={parentLocation?.displayPath ?? "返回上一级目录"}>..</span>
        </div>
      );
    }
    return (
      <span className={`file-row__${fileColumnClass(column.key)}`} key={column.key} role="cell">
        —
      </span>
    );
  };

  const entryCell = (
    entry: DirectoryEntry,
    column: FileTableColumn,
    calculatedSize: CalculatedDirectorySize | undefined,
    calculatingSize: boolean,
    sizeTitle: string,
  ) => {
    switch (column.key) {
      case "name":
        return (
          <div className="file-row__name" key={column.key} role="cell">
            <FileTypeIcon name={entry.name} isDirectory={entry.isDirectory} />
            <span title={entry.displayPath}>{entry.name}</span>
          </div>
        );
      case "modifiedAt":
        return (
          <time
            className="file-row__modified"
            dateTime={entry.modifiedAt ?? undefined}
            key={column.key}
            role="cell"
          >
            {formatModifiedTime(entry.modifiedAt)}
          </time>
        );
      case "sizeBytes":
        return (
          <div className="file-row__size" key={column.key} role="cell">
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
        );
      case "permissions": {
        const permissions = formatUnixPermissions(entry);
        return (
          <span className="file-row__permissions" key={column.key} role="cell" title={permissions}>
            {permissions}
          </span>
        );
      }
      case "userGroup": {
        const userGroup = formatUserGroup(entry);
        return (
          <span className="file-row__user-group" key={column.key} role="cell" title={`UID:GID ${userGroup}`}>
            {userGroup}
          </span>
        );
      }
    }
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
            <DropdownMenuContent className="file-tree__history-menu terminal-scroll-surface" align="end">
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
        <button className="icon-button" type="button" title="刷新" aria-label="刷新"
          disabled={loading || Boolean(remoteOperation)} onClick={() => void refreshCurrent()}>
          <RefreshCw size={16} className={loading || refreshing ? "is-spinning" : undefined} />
        </button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button className="icon-button" type="button" title="更多操作" aria-label="更多操作">
              <MoreVertical size={18} />
            </button>
          </DropdownMenuTrigger>
            <DropdownMenuContent className="terminal-scroll-surface" align="end">
              <DropdownMenuCheckboxItem
                checked={showHiddenFiles}
                className="file-tree__visibility-option"
                onCheckedChange={(checked) => setShowHiddenFiles(checked === true)}
                onSelect={(event) => event.preventDefault()}
              >
                显示隐藏文件
              </DropdownMenuCheckboxItem>
              {remote && (
                <DropdownMenuCheckboxItem
                  className="file-tree__visibility-option"
                  checked={directories.accelerated}
                  disabled={loading || Boolean(remoteOperation)}
                  onCheckedChange={checked => {
                    if (checked === true) setConfirmReader(true);
                    else directories.setAccelerated(false);
                  }}
                >
                  高速目录（当前会话）
                </DropdownMenuCheckboxItem>
              )}
              {remote && (
                <DropdownMenuSub>
                  <DropdownMenuSubTrigger>远程显示列</DropdownMenuSubTrigger>
                  <DropdownMenuSubContent className="terminal-scroll-surface">
                    {FILE_TABLE_COLUMNS.map((column) => {
                      const checked = remoteVisibleColumns.has(column.key);
                      return (
                        <DropdownMenuCheckboxItem
                          checked={checked}
                          disabled={checked && remoteVisibleColumns.size === 1}
                          key={column.key}
                          onCheckedChange={(nextChecked) =>
                            setRemoteColumnVisibility(column.key, nextChecked === true)
                          }
                          onSelect={(event) => event.preventDefault()}
                        >
                          {column.label}
                        </DropdownMenuCheckboxItem>
                      );
                    })}
                  </DropdownMenuSubContent>
                </DropdownMenuSub>
              )}
            </DropdownMenuContent>
        </DropdownMenu>
      </div>

      <div className="file-tree__summary" aria-live="polite">
        {!loading && (
          <span>
            <span>共 <strong>{summary.fileCount}</strong> 个文件，</span>
            <span><strong>{summary.directoryCount}</strong> 个文件夹，</span>
            <strong>{formatFileSize(summary.totalBytes)}</strong>
          </span>
        )}
      </div>

      {!remote && !scope.synchronized && (
        <div className="file-tree__notice">当前 Shell 为原始模式，文件浏览目录未自动同步</div>
      )}
      {(scopeError || message) && <div className="file-tree__error" role="status">{scopeError || message}</div>}
      {clipboard && (
        <div className="file-tree__clipboard">
          {clipboard.mode === "cut" ? "已剪切" : "已复制"} {clipboard.entries.length} 个项目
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
        style={tableLayoutStyle}
        aria-busy={loading || refreshing}
        aria-label="当前目录内容"
        aria-colcount={tableColumns.length}
        aria-rowcount={loading ? undefined : visibleEntries.length}
      >
        <div className="file-table__header" role="row">
          {tableColumns.map((column) => column.sortKey ? (
            <SortButton
              key={column.key}
              label={column.label}
              sortKey={column.sortKey}
              activeKey={sortKey}
              direction={sortDirection}
              onSelect={changeSort}
            />
          ) : (
            <span
              className="file-table__column-header"
              key={column.key}
              role="columnheader"
            >
              {column.label}
            </span>
          ))}
        </div>
        <ContextMenu>
          <ContextMenuTrigger asChild>
            <div
              className={`file-tree__scroll${loading ? " file-tree__scroll--loading" : ""}`}
              ref={scrollRef}
              onClick={() => setSelectedRef(null)}
              onDragOver={(event) => { if (!remote) allowTerminalEntryDrop(event, "move"); }}
              onDragLeave={leaveNativeDrop}
              onDrop={(event) => {
                if (remote) return;
                const sourceRef = takeTerminalEntryDrop(event);
                if (!sourceRef || sourceRef === currentLocation.directoryRef) return;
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
                <FileTreeRowsSkeleton columns={tableColumns} />
              ) : (
              <div className="file-tree__virtual" style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((item) => {
                  const entry = visibleEntries[item.index];
                  const classNames = [
                    "file-row",
                    selectedRef === (entry?.entryRef ?? "parent-directory") ? "is-selected" : "",
                  ].filter(Boolean).join(" ");
                  if (!entry) {
                    return (
                      <div
                        key="parent-directory"
                        className={`${classNames} file-row--parent`}
                        role="row"
                        aria-label="返回上一级目录"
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
                        {tableColumns.map(parentCell)}
                      </div>
                    );
                  }
                  const calculatedSize = directorySizes.get(entry.entryRef);
                  const calculatingSize = sizeLoadingRef === entry.entryRef;
                  const sizeTitle = calculatedSize
                    ? `重新统计文件夹大小：${formatFileSize(calculatedSize.sizeBytes)}${calculatedSize.skippedEntries > 0 ? `，已跳过 ${calculatedSize.skippedEntries} 项` : ""}`
                    : "统计文件夹大小";
                  return (
                    <ContextMenu
                      key={entry.entryRef}
                      onOpenChange={open => setMenuRef(previous =>
                        open ? entry.entryRef : previous === entry.entryRef ? undefined : previous)}
                    >
                      <ContextMenuTrigger asChild>
                        <div
                          className={classNames}
                          role="row"
                          aria-label={entry.name}
                          aria-rowindex={item.index + 1}
                          draggable={!remote && !entry.isSymlink}
                          style={{ transform: `translateY(${item.start}px)` }}
                          onClick={(event) => {
                            event.stopPropagation();
                            setSelectedRef(entry.entryRef);
                          }}
                          onDoubleClick={() => {
                            if (entry.isDirectory) enterDirectory(entry);
                            else onOpenEditor(entry, remote ? sessionId : undefined);
                          }}
                          onDragStart={(event) => {
                            if (!remote && !entry.isSymlink) dragTerminalEntry(event, entry.entryRef, entry.name);
                          }}
                          onDragEnd={finishNativeDrag}
                          onDragOver={(event) => {
                            if (!remote && entry.isDirectory && !entry.isSymlink && allowTerminalEntryDrop(event, "move")) {
                              event.stopPropagation();
                            }
                          }}
                          onDragLeave={leaveNativeDrop}
                          onDrop={(event) => {
                            if (remote || !entry.isDirectory || entry.isSymlink) return;
                            const sourceRef = takeTerminalEntryDrop(event);
                            if (!sourceRef) return;
                            event.stopPropagation();
                            if (sourceRef === entry.entryRef) return;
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
                          {tableColumns.map((column) => entryCell(
                            entry,
                            column,
                            calculatedSize,
                            calculatingSize,
                            sizeTitle,
                          ))}
                        </div>
                      </ContextMenuTrigger>
                      {menuRef === entry.entryRef && contextContent(entry)}
                    </ContextMenu>
                  );
                })}
                {visibleEntries.length === 0 && (
                  <div className="file-tree__empty">
                    {!showHiddenFiles && entries.length > 0 ? "当前目录没有可见项目" : "当前目录为空"}
                  </div>
                )}
              </div>
              )}
            </div>
          </ContextMenuTrigger>
            <ContextMenuContent className="terminal-scroll-surface">
              <MenuItem icon={<RefreshCw size={14} />} onSelect={() => void refreshCurrent()}>
                刷新
              </MenuItem>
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
          if (remote) {
            void runRemoteOperation(
              action.type === "rename"
                ? "重命名"
                : action.type === "createDirectory"
                  ? "新建目录"
                  : "新建文件",
              () => action.type === "rename"
                ? commandData(commands.renameRemoteEntry({
                  sessionId,
                  entryPath: action.entry.entryRef,
                  newName: name,
                }))
                : commandData(commands.createRemoteEntry({
                    sessionId,
                    targetDirectory: action.parentRef,
                    name,
                    isDirectory: action.type === "createDirectory",
                  })),
              true,
            );
            return;
          }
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
        open={confirmReader}
        contentClassName="terminal-dialog"
        title="启用高速目录？"
        description="本次 SSH 连接会在远端 Linux x86-64 的 /tmp 下临时运行只读程序，用于浏览目录和打开文本文件。保存和传输文件仍使用 SFTP。需要 gzip、GNU dd 和执行权限。请确认 Shell 与 SFTP 使用相同路径。关闭高速目录或断开会话后程序退出。"
        confirmLabel="启用"
        confirmVariant="primary"
        onOpenChange={setConfirmReader}
        onConfirm={() => {
          setConfirmReader(false);
          directories.setAccelerated(true);
        }}
      />
      <ConfirmDialog
        open={deleteEntry !== null}
        contentClassName="terminal-dialog"
        title="删除项目"
        description={
          remote
            ? `“${deleteEntry?.name ?? ""}”将从远程服务器永久删除，此操作无法撤销。`
            : scope.providerKind === "windows"
            ? `“${deleteEntry?.name ?? ""}”将移入 Windows 回收站。`
            : `“${deleteEntry?.name ?? ""}”将移入 WSL 应用恢复区。`
        }
        onOpenChange={(open) => !open && setDeleteEntry(null)}
        onConfirm={() => {
          const entry = deleteEntry;
          setDeleteEntry(null);
          if (!entry) return;
          if (remote) {
            void runRemoteOperation(
              "删除",
              () => commandData(commands.deleteRemoteEntry({
                sessionId,
                entryPath: entry.entryRef,
                isDirectory: entry.isDirectory,
              })),
              true,
            );
            return;
          }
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
}: {
  label: string;
  sortKey: FileSortKey;
  activeKey: FileSortKey;
  direction: SortDirection;
  onSelect: (key: FileSortKey) => void;
}) {
  const active = activeKey === sortKey;
  return (
    <button
      className={`file-table__sort${active ? " is-active" : ""}`}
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

function fileColumnClass(key: FileTableColumnKey): string {
  switch (key) {
    case "name": return "name";
    case "modifiedAt": return "modified";
    case "sizeBytes": return "size";
    case "permissions": return "permissions";
    case "userGroup": return "user-group";
  }
}

function directoryName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? path;
}

function isExtractableArchive(name: string): boolean {
  const lower = name.toLocaleLowerCase("en-US");
  return [".zip", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz"]
    .some((extension) => lower.endsWith(extension));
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
