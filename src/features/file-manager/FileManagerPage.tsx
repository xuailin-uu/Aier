import { SearchField } from "../../components/ui/SearchField";
import { emptyExplorerPosition, entryStamp, explorerPath, needsResolution, resolveExplorer } from "./handoff";
import { readPageMetadata, runWorkspaceOperation, usePageMetadata, useWorkspaceActivity, useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import {
  ArrowUp,
  RefreshCw,
  ChevronDown,
  CircleAlert,
  Filter,
  FolderSearch2,
  LoaderCircle,
  Search,
  X,
} from "lucide-react";
import { toast } from "sonner";

import {
  PathBreadcrumbs,
  PathBreadcrumb,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  showSaveSuccessToast,
} from "../../components/ui";
import { useWorkspaceProtection, useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import type {
  ChangeFileFavoriteRequest,
  FileEntryAction,
  FileSearchEngine,
  FileSearchRequest,
  DirectoryEntry,
  DirectoryLocation,
  FileSearchType,
  FileOperationEvent,
  FileSearchResponse,
  FileSearchResult,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { describeFileIndex } from "./file-index-progress";
import { everythingStatusQueryKey, observeEverythingStatus } from "./everything-status";
import { DeleteEntryDialog, TextEntryDialog } from "./FileManagerDialogs";
import { FileViewControls } from "./FileViewControls";
import { operationRoots, type Selection } from "./entry-selection";
import { FileEntryPane } from "./FileEntryPane";
import { FilePreviewPane } from "./FilePreviewPane";
import { FileSearchResults } from "./FileSearchResults";
import { readFileSearchEngine, saveFileSearchEngine } from "./search-engine";
import { fileCommandData, fileErrorMessage, FileManagerCommandError } from "./ipc";
import {
  SEARCH_DEBOUNCE_MS,
  SEARCH_WINDOW_ITEMS,
  acceptsSearchResponse,
  canAppendSearchPage,
  nextSearchOffset,
  pathBreadcrumbs,
  resolveFileView,
  type FileSortOption,
  type FileViewPreference,
} from "./model";
import { FileLocationOverview, FileSidebar } from "./FileLocations";
import { RecycleBin } from "./RecycleBin";
import { directoryListing, driveScope, favoriteLocations, folderKey, sectionTitles, type Section } from "./locations";
import "./file-manager.css";
import "./file-locations.css";

type ClipboardState = { entries: DirectoryEntry[]; mode: "copy" | "cut" } | null;

const FILE_TYPE_OPTIONS: ReadonlyArray<{ value: FileSearchType; label: string }> = [
  { value: "document", label: "文档" },
  { value: "image", label: "图片" },
  { value: "audio", label: "音频" },
  { value: "video", label: "视频" },
  { value: "code", label: "代码" },
  { value: "archive", label: "压缩包" },
  { value: "executable", label: "可执行文件" },
];

export function FileManagerPage() {
  const visible = useWorkspaceActivity();
  const [position] = useState(() => readPageMetadata(explorerPath, "position", emptyExplorerPosition()));
  const [restoring, setRestoring] = useState(() => needsResolution(position));
  const active = visible && !restoring;
  usePageMetadata(explorerPath, "position", position);
  const pageRef = useRef<HTMLElement>(null);
  const { request: requestProtectedAction, wouldBlock } = useWorkspaceProtection();
  const protect = useCallback(
    (action: () => void | Promise<void>) => {
      void requestProtectedAction(["/files/explorer"], action);
    },
    [requestProtectedAction],
  );
  const mutationPendingRef = useRef(false);
  const transferPending = useRef(false);
  const [mutationPending, setMutationPending] = useState(false);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [section, setSection] = useState<Section>(position.section as Section);
  const [hiddenParent, setHiddenParent] = useState(position.hiddenParent);
  const [tree, setTree] = useState(position.tree);
  const [showHidden, setShowHidden] = useState(position.showHidden);
  const [showNext, setShowNext] = useState(position.showNext);
  const [column, setColumn] = useState<DirectoryEntry | null>(null);
  const [searchOpen, setSearchOpen] = useState(position.searchOpen);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState<{ driveId: string; path: string | undefined; message: string } | null>(
    null,
  );
  const navigationSequenceRef = useRef(0);
  useEffect(
    () => () => {
      navigationSequenceRef.current += 1;
    },
    [],
  );
  const [selectedDriveId, setSelectedDriveId] = useState<string | null>(position.selectedDriveId);
  const [location, setLocation] = useState<DirectoryLocation | null>(position.location);
  const breadcrumbsRef = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const path = breadcrumbsRef.current;
    if (!active || !path) return;
    const revealCurrent = () => {
      path.scrollLeft = path.scrollWidth;
    };
    revealCurrent();
    const observer = new ResizeObserver(revealCurrent);
    observer.observe(path);
    return () => observer.disconnect();
  }, [active, location, searchOpen]);

  const [selection, setSelection] = useState<(Selection & { directoryRef: string }) | null>(null);
  const [selectedEntry, setSelectedEntry] = useState<DirectoryEntry | null>(null);
  const [viewPreference, setViewPreference] = useState<FileViewPreference>(position.viewPreference as FileViewPreference);
  const [sort, setSort] = useState<FileSortOption>(position.sort as FileSortOption);
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [renameDirty, setRenameDirty] = useState(false);
  const [creationDirty, setCreationDirty] = useState(false);
  const [renameEntry, setRenameEntry] = useState<DirectoryEntry | null>(null);
  const [deleteEntry, setDeleteEntry] = useState<{
    entry: DirectoryEntry;
    entries: DirectoryEntry[];
    permanent: boolean;
  } | null>(null);
  const [creation, setCreation] = useState<{ parentRef: string; kind: "file" | "folder" } | null>(null);
  const [searchFolder, setSearchFolder] = useState<DirectoryEntry | null>(null);
  const [searchScope, setSearchScope] = useState(position.searchScope);
  const [searchDraft, setSearchDraft] = useState(position.searchDraft);
  const [searchRegex, setSearchRegex] = useState(position.searchRegex);
  const [searchMatchCase, setSearchMatchCase] = useState(position.searchMatchCase);
  const [searchFileType, setSearchFileType] = useState(position.searchFileType as FileSearchType | null);
  useEffect(() => {
    if (!restoring) return;
    let alive = true;
    queueMicrotask(() => {
      if (!alive) return;
      void resolveExplorer(position).then(result => {
        if (!alive) return;
        if (result.errors.length) toast.warning(fileErrorMessage(result.errors[0]));
        // Never broaden a folder search after losing the scoped handle.
        if (position.searchFolder && !result.searchFolder) setSearchScope("");
        setColumn(result.column);
        setSelectedEntry(result.selected);
        setClipboard(result.clipboard);
        setSelection(result.selection);
        setSearchFolder(result.searchFolder);
        position.expanded = result.expanded.map(entryStamp);
        setRestoring(false);
      });
    });
    return () => { alive = false; };
  }, [position, restoring]);
  useLayoutEffect(() => {
    if (restoring) return;
    if (position.editor?.entryRef !== selectedEntry?.entryRef) position.editor = null;
    if (position.column?.entryRef !== column?.entryRef) position.nextOffset = 0;
    Object.assign(position, {
      section, hiddenParent, tree, showHidden, showNext, selectedDriveId, location, viewPreference, sort,
      searchOpen, searchScope, searchDraft, searchRegex, searchMatchCase, searchFileType,
      selection: selection?.entries.length ? { ...selection, entries: selection.entries.map(entryStamp) } : null,
      clipboard: clipboard && { mode: clipboard.mode, entries: clipboard.entries.map(entryStamp) },
      selected: selectedEntry && entryStamp(selectedEntry), column: column && entryStamp(column),
      searchFolder: searchFolder && entryStamp(searchFolder),
    });
  }, [position, restoring, section, hiddenParent, tree, showHidden, showNext, selectedDriveId, location,
    viewPreference, sort, searchOpen, searchScope, searchDraft, searchRegex, searchMatchCase, searchFileType,
    selection, clipboard, selectedEntry, column, searchFolder]);
  const searchLabel = searchDraft.trim() || FILE_TYPE_OPTIONS.find(({ value }) => value === searchFileType)?.label;
  const searchActive = searchOpen && Boolean(searchLabel);
  const [searchResponse, setSearchResponse] = useState<FileSearchResponse | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const statusBarTargets = useStatusBarTargets("/files/explorer");
  const searchRequestSequenceRef = useRef(0);
  const queryClient = useQueryClient();

  const drivesQuery = useQuery({
    enabled: active,
    queryKey: ["file-manager-drives"],
    queryFn: () => fileCommandData(commands.listFileDrives()),
    retry: false,
  });

  const [engine, setEngine] = useState<FileSearchEngine>(readFileSearchEngine);
  const local = engine === "native";
  const switchEngine = () => {
    const next = local ? "everything" : "native";
    setEngine(next);
    try {
      saveFileSearchEngine(next);
    } catch {
      toast.warning("已切换检索引擎，本次选择未能保存");
    }
  };
  const indexQuery = useQuery({
    queryKey: ["native-file-index"],
    queryFn: () => fileCommandData(commands.getFileIndexStatus(false)),
    enabled: active && local,
    refetchInterval: (query) => query.state.data?.building ? 1200 : 10000,
    retry: false,
  });
  const rebuildIndex = useMutation({
    mutationFn: () => fileCommandData(commands.getFileIndexStatus(true)),
    onMutate: () => queryClient.cancelQueries({ queryKey: ["native-file-index"] }),
    onSuccess: (status) => queryClient.setQueryData(["native-file-index"], status),
    onError: (error) => toast.error(fileErrorMessage(error)),
  });
  const everythingQuery = useQuery({
    enabled: active && !local,
    queryKey: everythingStatusQueryKey,
    queryFn: () => fileCommandData(commands.getEverythingStatus(false)),
    retry: false,
  });

  useEffect(() => !active || local ? undefined : observeEverythingStatus(queryClient), [active, local, queryClient]);
  const drives = useMemo(() => drivesQuery.data ?? [], [drivesQuery.data]);
  const disks = drives.filter((d) => d.kind === "disk" || d.kind === "wsl");
  const searchDrive = disks.find((drive) => drive.id === searchScope);
  const wslSearch = !searchFolder && searchDrive?.kind === "wsl";
  const searchTimer = useRef<number | undefined>(undefined);
  const folderRequest = useRef<string | null>(null);
  const beginSearch = () => {
    if (!searchOpen) {
      const current = drives.find((drive) => drive.id === selectedDriveId);
      setSearchScope(current?.kind === "wsl" ? current.id : "all");
      setSearchOpen(true);
    }
    searchInputRef.current?.focus();
  };
  const favoritesQuery = useQuery({
    enabled: active,
    queryKey: ["file-manager-favorites"],
    queryFn: () => fileCommandData(commands.listFileFavorites()),
    retry: false,
    refetchOnWindowFocus: false,
  });
  const favorites = useMemo(() => favoriteLocations(drives, favoritesQuery.data ?? []), [drives, favoritesQuery.data]);
  const pinned = useMemo(() => new Set(favorites.map((item) => folderKey(item.path))), [favorites]);
  const changeFavorite = useMutation({
    mutationFn: (request: ChangeFileFavoriteRequest) => fileCommandData(commands.changeFileFavorite(request)),
    retry: false,
    onSuccess: async (paths) => {
      await queryClient.cancelQueries({ queryKey: ["file-manager-favorites"] });
      queryClient.setQueryData(["file-manager-favorites"], paths);
    },
    onError: (error) => {
      toast.error(fileErrorMessage(error));
      void favoritesQuery.refetch();
    },
  });
  useEffect(() => {
    if (!active) return;
    const sync = () => void queryClient.invalidateQueries({ queryKey: ["file-manager-favorites"] });
    window.addEventListener("focus", sync);
    return () => window.removeEventListener("focus", sync);
  }, [active, queryClient]);
  useWorkspaceLease(explorerPath, restoring || mutationPending || opening || rebuildIndex.isPending || changeFavorite.isPending, "pending");
  useWorkspaceTabLease(explorerPath, !!renameEntry || !!deleteEntry || !!creation);
  useWorkspaceTabDraft(explorerPath, (!!renameEntry && renameDirty) || (!!creation && creationDirty),
    "文件或文件夹名称有未保存的修改。", () => {
      if (!mutationPendingRef.current) { setRenameEntry(null); setCreation(null); }
    });
  const removeBookmark = (path: string) => {
    if (!changeFavorite.isPending) changeFavorite.mutate({ action: "unpin", path });
  };
  const toggleBookmark = (entry: DirectoryEntry) => {
    if (pinned.has(folderKey(entry.displayPath))) removeBookmark(entry.displayPath);
    else if (!changeFavorite.isPending) changeFavorite.mutate({ action: "pin", entryRef: entry.entryRef });
  };

  const directoryQuery = useQuery({
    ...directoryListing(location?.directoryRef ?? "", sort, showHidden),
    enabled: active && !!location,
  });
  const nextColumn =
    tree || !showNext || !column
      ? undefined
      : directoryQuery.data?.entries.find(
          (item) => item.entryRef === column.entryRef && item.isDirectory && (showHidden || !item.isHidden),
        );
  const nextQuery = useQuery({
    ...directoryListing(nextColumn?.entryRef ?? "", sort, showHidden),
    enabled: active && !!nextColumn,
  });

  const closeSearch = () => {
    searchRequestSequenceRef.current += 1;
    setSearchOpen(false);
    setSearchFolder(null);
    setSearchDraft("");
    setSearchFileType(null);
    setSearchLoading(false);
    setSearchResponse(null);
    setSearchError(null);
  };

  const show = (next: Section, driveId: string | null = null, location: DirectoryLocation | null = null) => {
    protect(() => {
      navigationSequenceRef.current += 1;
      setOpening(false);
      setOpenError(null);
      closeSearch();
      setSection(next);
      setSelectedDriveId(driveId);
      position.offset = position.nextOffset = 0;
      position.expanded = [];
      setLocation(location);
      setSelection(null);
      setColumn(null);
      setSelectedEntry(null);
    });
  };

  const openLocation = async (driveId: string, path?: string) => {
    const sequence = ++navigationSequenceRef.current;
    setOpening(true);
    setOpenError(null);
    try {
      const scope = await queryClient.fetchQuery(driveScope(driveId));
      if (sequence !== navigationSequenceRef.current) return;
      const location = path
        ? await fileCommandData(
            commands.resolveDirectoryPath({
              directoryRef: scope.initialRef,
              path,
            }),
          )
        : { directoryRef: scope.initialRef, displayPath: scope.displayPath };
      // Check the live editor after resolving. A slow drive must not replace
      // more recent navigation or discard changes made while opening it.
      if (sequence === navigationSequenceRef.current) {
        show("directory", driveId, location);
      }
    } catch (error) {
      if (sequence === navigationSequenceRef.current) setOpenError({ driveId, path, message: fileErrorMessage(error) });
    } finally {
      if (sequence === navigationSequenceRef.current) setOpening(false);
    }
  };

  const navigation = {
    drives,
    favorites,
    favoriteStatus: favoritesQuery.isPending
      ? "正在读取快速访问…"
      : favoritesQuery.isError
        ? "无法同步快速访问，请刷新"
        : undefined,
    showHidden,
    section,
    currentPath: location?.displayPath,
    onSection: show,
    onOpen: openLocation,
    onRemove: removeBookmark,
  };

  const entries = useMemo(
    () => (directoryQuery.data?.entries ?? []).filter((entry) => showHidden || !entry.isHidden),
    [directoryQuery.data, showHidden],
  );
  const nextEntries = useMemo(
    () => (nextQuery.data?.entries ?? []).filter((entry) => showHidden || !entry.isHidden),
    [nextQuery.data, showHidden],
  );
  const activeDirectoryRef = location?.directoryRef;
  const everythingStatus = everythingQuery.data;
  const everythingReady = everythingStatus?.canSearch === true;
  const hasScope = !!searchFolder || searchScope === "all" || !!searchDrive;
  const canSearch = active && hasScope && (!!searchFolder || wslSearch || local || everythingReady);
  const index = indexQuery.data;
  const localRevision = local && !searchFolder && !wslSearch ? index?.revision : undefined;
  const indexProgress = index ? describeFileIndex(index) : undefined;
  const localLabel = indexQuery.error ? fileErrorMessage(indexQuery.error)
    : indexProgress?.label ?? "正在加载本地索引…";
  const searchIndexLabel = everythingReady
    ? `Everything${everythingStatus?.version ? ` ${everythingStatus.version}` : ""} 服务已就绪`
    : (everythingStatus?.message ?? "正在检测 Everything…");
  const statusBarPortals = statusBarTargets ? (
    <>
      {createPortal(
        <div className="file-everything-status" data-ready={(local ? indexProgress?.ready : everythingReady) ? "true" : undefined}>
          {local ? (
            <>
              {index?.building ? <LoaderCircle className="is-spinning" size={13} aria-hidden="true" /> :
                indexQuery.error || (indexProgress && !indexProgress.ready) ? <CircleAlert size={13} aria-hidden="true" /> :
                indexProgress?.ready ? <span className="file-everything-status__dot" aria-hidden="true" /> :
                <LoaderCircle className="is-spinning" size={13} aria-hidden="true" />}
              <span role="status" title={[localLabel, indexProgress?.detail, index?.warning].filter(Boolean).join("\n")}>
                {localLabel}
              </span>
              {index?.warning && <small title={index.warning}>{index.warning}</small>}
              <button type="button" className="button button--secondary file-status-action"
                disabled={index?.building || rebuildIndex.isPending} onClick={() => rebuildIndex.mutate()}>
                重建索引
              </button>
            </>
          ) : (
            <>
                {everythingStatus?.availability === "checking" ||
                everythingStatus?.availability === "starting" ||
                everythingStatus?.availability === "databaseLoading" ? (
                  <LoaderCircle className="is-spinning" size={13} aria-hidden="true" />
                ) : everythingReady ? (
                  <span className="file-everything-status__dot" aria-hidden="true" />
                ) : (
                  <CircleAlert size={13} aria-hidden="true" />
                )}
                <span role="status" aria-live="polite">
                  {searchIndexLabel}
                </span>
                {!everythingReady && everythingStatus?.cleanupWarning && <small>{everythingStatus.cleanupWarning}</small>}
                {!everythingReady && (
                  <>
                    <button
                      className="button button--secondary file-status-action"
                      type="button"
                      disabled={everythingStatus?.canRetry === false}
                      onClick={() => {
                        void fileCommandData(commands.retryEverythingConnection())
                          .then(() => queryClient.invalidateQueries({ queryKey: ["everything-status"] }))
                          .catch((error) => toast.error(fileErrorMessage(error)));
                      }}
                    >
                      重新检测
                    </button>
                    <button
                      className="button button--primary file-status-action"
                      type="button"
                      onClick={() => {
                        void fileCommandData(commands.openEverythingDownloadPage()).catch((error) =>
                          toast.error(fileErrorMessage(error)),
                        );
                      }}
                    >
                      安装服务
                    </button>
                  </>
                )}
            </>
          )}
          <button className="button button--secondary file-status-action" type="button"
            onClick={switchEngine}>
            {local ? "切换到 Everything" : "切换到本地索引"}
          </button>
        </div>,
        statusBarTargets.left,
        "file-manager-everything-status",
      )}
    </>
  ) : null;

  const refreshDirectories = useCallback(async () => {
    void queryClient.invalidateQueries({ queryKey: ["file-manager-favorites"] });
    await queryClient.invalidateQueries({ queryKey: ["file-manager-directory"] });
  }, [queryClient]);

  const selectEntry = (entry: DirectoryEntry, inNext = false, inHiddenFolder = false) => {
    if (entry.entryRef === selectedEntry?.entryRef) return true;
    const blocked = wouldBlock(["/files/explorer"]);
    protect(() => {
      navigationSequenceRef.current += 1;
      setOpening(false);
      setOpenError(null);
      setSelection(null);
      setHiddenParent(inHiddenFolder);
      if (!inNext) setColumn(!tree && entry.isDirectory && !entry.isSymlink ? entry : null);
      setSelectedEntry(entry);
    });
    return !blocked;
  };

  const openEntry = (entry: DirectoryEntry) => {
    if (!entry.isDirectory) return;
    show("directory", selectedDriveId, { directoryRef: entry.entryRef, displayPath: entry.displayPath });
  };

  const goToParent = () => {
    if (directoryQuery.data?.parent) show("directory", selectedDriveId, directoryQuery.data.parent);
    else show(section === "directory" ? "computer" : "home");
  };

  const selectMany = (directoryRef: string, next: Selection) => {
    protect(() => {
      navigationSequenceRef.current += 1;
      setOpening(false);
      setOpenError(null);
      setSelectedEntry(null);
      if (directoryRef === activeDirectoryRef) setColumn(null);
      setSelection(next.entries.length ? { ...next, directoryRef } : null);
    });
  };

  const targets = (entry: DirectoryEntry) =>
    selection?.entries.some((item) => item.entryRef === entry.entryRef) ? operationRoots(selection.entries) : [entry];

  const prepareTransfer = (entry: DirectoryEntry, mode: "copy" | "cut") => {
    const items = targets(entry);
    if (items.some((item) => item.isSymlink)) return toast.warning("所选项目包含链接，请先取消选择链接");
    setClipboard({ entries: items, mode });
  };
  const requestDelete = (entry: DirectoryEntry, permanent: boolean) => {
    const entries = targets(entry);
    if (entries.some((item) => item.isSymlink)) return toast.warning("所选项目包含链接，请先取消选择链接");
    if (permanent && entries.length > 1) return;
    protect(() => setDeleteEntry({ entry: entries[0] ?? entry, entries, permanent }));
  };

  const pasteInto = useCallback(
    (directoryRef: string) => runWorkspaceOperation(explorerPath, async () => {
      if (!clipboard || transferPending.current) return;
      const channel = new Channel<FileOperationEvent>();
      transferPending.current = true;
      try {
        const request = {
          sourceRefs: clipboard.entries.map((entry) => entry.entryRef),
          targetDirectoryRef: directoryRef,
          conflictStrategy: "keepBoth" as const,
        };
        if (clipboard.mode === "copy") {
          await fileCommandData(commands.copyEntries(request, channel));
        } else {
          await fileCommandData(commands.moveEntries(request, channel));
          if (clipboard.entries.some((item) => item.entryRef === selectedEntry?.entryRef)) setSelectedEntry(null);
          setSelection(null);
          setClipboard(null);
        }
        toast.success(clipboard.mode === "copy" ? "已复制项目" : "已移动项目");
      } catch (error) {
        toast.error(fileErrorMessage(error));
      } finally {
        transferPending.current = false;
        await refreshDirectories();
      }
    }),
    [clipboard, refreshDirectories, selectedEntry?.entryRef],
  );

  const paste = (directoryRef: string) => {
    if (clipboard?.mode === "cut") protect(() => pasteInto(directoryRef));
    else void pasteInto(directoryRef);
  };

  const revealEntry = useCallback(async (entry: DirectoryEntry) => {
    try {
      await fileCommandData(commands.revealEntry({ entryRef: entry.entryRef }));
    } catch (error) {
      toast.error(fileErrorMessage(error));
    }
  }, []);

  const confirmRename = async (newName: string) => {
    if (!renameEntry || mutationPendingRef.current) return;
    mutationPendingRef.current = true;
    setMutationPending(true);
    try {
      const updated = await fileCommandData(
        commands.renameEntry({
          entryRef: renameEntry.entryRef,
          newName,
        }),
      );
      if (column?.entryRef === renameEntry.entryRef) setColumn(updated);
      setRenameEntry(null);
      setSelection(null);
      setSelectedEntry(updated);
      await refreshDirectories();
      showSaveSuccessToast("已重命名");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
      mutationPendingRef.current = false;
      setMutationPending(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteEntry || mutationPendingRef.current) return;
    mutationPendingRef.current = true;
    setMutationPending(true);
    let completed = 0;
    try {
      const { entry, entries, permanent } = deleteEntry;
      if (permanent) {
        await fileCommandData(
          commands.runFileEntryAction(entry.entryRef, {
            action: "deletePermanently",
            confirmed: true,
            displayPath: entry.displayPath,
            isDirectory: entry.isDirectory,
          }),
        );
      } else {
        // Persist each recovery receipt before advancing, including on a partial WSL failure.
        for (const item of entries) {
          await fileCommandData(commands.trashEntries({ entryRefs: [item.entryRef] }));
          completed++;
        }
      }
      const removed = new Set(entries.map((item) => item.entryRef));
      if (clipboard?.entries.some((item) => removed.has(item.entryRef))) setClipboard(null);
      if (column && removed.has(column.entryRef)) setColumn(null);
      setSelection(null);
      setDeleteEntry(null);
      setSelectedEntry(null);
      toast.success(permanent ? "已永久删除" : "已移到回收站");
    } catch (error) {
      toast.error((completed ? "已移到回收站 " + completed + " 项，其余操作已停止。" : "") + fileErrorMessage(error));
      if (deleteEntry.entries.length > 1) {
        setSelection(null);
        setDeleteEntry(null);
      }
    } finally {
      void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
      await refreshDirectories();
      mutationPendingRef.current = false;
      setMutationPending(false);
    }
  };

  const confirmCreate = async (name: string) => {
    if (!creation || mutationPendingRef.current) return;
    mutationPendingRef.current = true;
    setMutationPending(true);
    try {
      const create = creation.kind === "file" ? commands.createFile : commands.createDirectory;
      await fileCommandData(create({ parentRef: creation.parentRef, name }));
      setCreation(null);
      await refreshDirectories();
      showSaveSuccessToast(creation.kind === "file" ? "已创建文件" : "已创建文件夹");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
      mutationPendingRef.current = false;
      setMutationPending(false);
    }
  };

  const submitSearch = useCallback(
    async (event?: FormEvent, offset = 0, append = false) => {
      event?.preventDefault();
      window.clearTimeout(searchTimer.current);
      const query = searchDraft.trim();
      if (!canSearch) {
        setSearchError(everythingStatus?.message ?? "Everything 尚未就绪");
        return;
      }
      if (!query && !searchFileType) {
        setSearchError("请输入文件名或选择文件类型");
        return;
      }
      setSearchLoading(true);
      setSearchError(null);
      const requestSequence = searchRequestSequenceRef.current + 1;
      searchRequestSequenceRef.current = requestSequence;
      try {
        const request: FileSearchRequest = {
          query,
          driveIds: searchFolder || wslSearch || searchScope === "all" ? [] : [searchScope],
          regex: searchRegex,
          matchCase: searchMatchCase,
          fileType: searchFileType,
          limit: 256,
          offset,
        };
        const folderRef =
          searchFolder?.entryRef ??
          (wslSearch ? (await queryClient.fetchQuery(driveScope(searchScope))).rootRef : null);
        if (requestSequence !== searchRequestSequenceRef.current) return;
        folderRequest.current = folderRef;
        const response = await fileCommandData(commands.searchFiles(engine, folderRef, request));
        if (!response) return;
        // A slower page must never replace a newer query/page.  This also makes
        // repeated "加载更多" clicks safe while the previous request is in
        // flight.
        if (!acceptsSearchResponse(requestSequence, searchRequestSequenceRef.current)) return;
        setSearchResponse((previous) =>
          append && previous
            ? {
                ...response,
                offset: previous.offset,
                items: [...previous.items, ...response.items],
              }
            : response,
        );
      } catch (error) {
        if (!acceptsSearchResponse(requestSequence, searchRequestSequenceRef.current)) return;
        if (!append) setSearchResponse(null);
        setSearchError(fileErrorMessage(error));
      } finally {
        if (acceptsSearchResponse(requestSequence, searchRequestSequenceRef.current)) {
          setSearchLoading(false);
        }
      }
    },
    [
      canSearch,
      engine,
      queryClient,
      wslSearch,
      searchFolder,
      everythingStatus?.message,
      searchDraft,
      searchFileType,
      searchMatchCase,
      searchRegex,
      searchScope,
    ],
  );

  useEffect(() => {
    searchRequestSequenceRef.current += 1;
    setSearchResponse(null);
    setSearchLoading(false);
    setSearchError(null);
    if (!active || !searchActive) return;
    if (!canSearch) {
      setSearchError(!hasScope ? "请重新选择搜索范围" : "Everything 尚未就绪，可选择 WSL 发行版或在文件夹内搜索");
      return;
    }
    searchTimer.current = window.setTimeout(
      () => {
        void submitSearch();
      },
      wslSearch ? 400 : SEARCH_DEBOUNCE_MS,
    );
    return () => {
      searchRequestSequenceRef.current += 1;
      window.clearTimeout(searchTimer.current);
      void commands.searchFiles(engine, folderRequest.current, null).catch(() => undefined);
      folderRequest.current = null;
    };
  }, [active, canSearch, hasScope, engine, localRevision, searchActive, submitSearch, wslSearch]);

  const chooseSearchResult = (result: FileSearchResult) =>
    void openLocation(result.driveId, result.isDirectory ? result.displayPath : result.parentPath);

  useEffect(() => {
    if (searchOpen && canSearch) searchInputRef.current?.focus();
  }, [searchOpen, canSearch, searchScope]);

  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      // Cached workspace pages stay mounted. Only the focused, visible pane owns
      // these shortcuts; editor and portalled dialog/menu keystrokes stay local.
      if (
        event.defaultPrevented ||
        !target ||
        !pageRef.current?.contains(target) ||
        target.closest('[role="dialog"], [role="alertdialog"], [role="menu"], .cm-editor')
      )
        return;
      if (target?.matches("input, textarea, select") || target?.isContentEditable) return;
      if (event.ctrlKey && event.key.toLowerCase() === "k") {
        event.preventDefault();
        beginSearch();
        return;
      }
      if (searchActive || !target.closest(".file-entry-pane")) return;
      if (event.ctrlKey && event.key.toLowerCase() === "v" && activeDirectoryRef) {
        event.preventDefault();
        paste(target.closest<HTMLElement>(".file-entry-pane")?.dataset.directoryRef || activeDirectoryRef);
        return;
      }
      const ref = target.closest<HTMLElement>("[data-entry-ref]")?.dataset.entryRef;
      const pane = target.closest<HTMLElement>(".file-entry-pane");
      const active =
        selection &&
        selection.directoryRef === pane?.dataset.directoryRef &&
        (ref || target.matches(".file-entry-pane__body"))
          ? selection.entries[0]
          : selectedEntry && selectedEntry.entryRef === ref
            ? selectedEntry
            : null;
      if (!active) return;
      if (event.key === "F2" && (selection?.entries.length ?? 1) === 1) {
        event.preventDefault();
        protect(() => setRenameEntry(active));
      } else if (event.key === "Delete") {
        event.preventDefault();
        requestDelete(active, false);
      } else if (event.ctrlKey && ["c", "x"].includes(event.key.toLowerCase())) {
        event.preventDefault();
        prepareTransfer(active, event.key.toLowerCase() === "c" ? "copy" : "cut");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    active,
    activeDirectoryRef,
    pasteInto,
    protect,
    searchActive,
    selectedEntry,
    selection,
    drives,
    selectedDriveId,
    searchOpen,
  ]);

  const switchTree = (enabled: boolean) => {
    if (tree === enabled) return;
    setSelection(null);
    position.expanded = [];
    setTree(enabled);
    setColumn(null);
    if (selectedEntry?.isDirectory) setSelectedEntry(null);
  };

  const runAction = async (
    entry: DirectoryEntry,
    action: Exclude<FileEntryAction, { action: "deletePermanently" }>,
  ) => runWorkspaceOperation(explorerPath, async () => {
    const notice = action.action === "openTerminal"
      ? undefined
      : { id: toast.loading((action.action === "archive" ? "正在压缩 " : "正在解压 ") + entry.name) };
    try {
      await fileCommandData(commands.runFileEntryAction(entry.entryRef, action));
      if (action.action === "archive") {
        await refreshDirectories();
        toast.success("已创建 " + entry.name + "." + action.format, notice);
      } else if (action.action === "extract") {
        await refreshDirectories();
        toast.success("已解压 " + entry.name, notice);
      }
    } catch (error) {
      if (notice && error instanceof FileManagerCommandError && error.detail.code === "file.picker_cancelled") {
        toast.dismiss(notice.id);
        return;
      }
      toast.error(fileErrorMessage(error), notice);
    }
  });

  const openSystemMenu = (entry: DirectoryEntry) =>
    protect(() => runWorkspaceOperation(explorerPath, async () => {
      try {
        if (await fileCommandData(commands.showNativeFileMenu(entry.entryRef))) {
          await refreshDirectories();
          void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
        }
      } catch (error) {
        toast.error(fileErrorMessage(error));
      }
    }));

  const entryActions = {
    position,
    sort,
    showHidden,
    pinned,
    onPin: toggleBookmark,
    clipboardAvailable: Boolean(clipboard),
    onOpen: openEntry,
    onCopy: (entry: DirectoryEntry) => prepareTransfer(entry, "copy"),
    onCut: (entry: DirectoryEntry) => prepareTransfer(entry, "cut"),
    onPaste: paste,
    onRename: (entry: DirectoryEntry) => protect(() => setRenameEntry(entry)),
    onDelete: requestDelete,
    onCreate: (parentRef: string, kind: "file" | "folder") => setCreation({ parentRef, kind }),
    onSearch: (entry: DirectoryEntry) => {
      searchInputRef.current?.focus();
      setSearchFolder(entry);
      setSearchOpen(true);
    },
    onAction: runAction,
    onSystemMenu: openSystemMenu,
    onReveal: (entry: DirectoryEntry) => void revealEntry(entry),
    onRefresh: () => void refreshDirectories(),
  };

  const refreshLocations = () => {
    void drivesQuery.refetch();
    void refreshDirectories();
    if (section === "recycle") void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
  };

  return (
    <>
      {statusBarPortals}
      <main className="file-manager-page split-pane-page" ref={pageRef} inert={restoring}>
        <ResizablePanelGroup orientation="horizontal" className="file-manager-columns">
          <ResizablePanel
            id="file-manager-sidebar"
            defaultSize="18rem"
            minSize="14rem"
            maxSize="45%"
            groupResizeBehavior="preserve-pixel-size"
          >
            {active && <FileSidebar {...navigation} />}
          </ResizablePanel>
          <ResizableHandle aria-label="调整文件管理侧栏宽度" />
          <ResizablePanel id="file-manager-content" minSize="320px">
            <div className="fm-content">
              {searchOpen ? (
                <section className="file-manager-search" aria-label="快速文件检索">
                  <form id="file-manager-search-form" className="file-manager-search__form" onSubmit={submitSearch}>
                    <SearchField
                        inputRef={searchInputRef}
                        onKeyDown={(event) => {
                          if (event.key === "Escape") closeSearch();
                        }}
                        value={searchDraft}
                        placeholder={
                          searchFolder
                            ? "在“" + searchFolder.name + "”及其子文件夹中搜索"
                            : wslSearch
                              ? "在 WSL 中搜索文件和文件夹"
                              : local
                                ? "本地索引检索（Ctrl+K）"
                                : everythingReady
                                ? "Everything 文件检索（Ctrl+K）"
                                : "等待 Everything 就绪"
                        }
                        aria-label="文件名"
                        disabled={!canSearch}
                        onValueChange={value => {
                          setSearchDraft(value);
                          setSearchError(null);
                          if (!value) {
                            searchRequestSequenceRef.current += 1;
                            setSearchResponse(null);
                            setSearchLoading(false);
                          }
                        }}
                        onClear={() => {
                          setSearchDraft("");
                          searchRequestSequenceRef.current += 1;
                          setSearchResponse(null);
                          setSearchError(null);
                          setSearchLoading(false);
                        }}
                      />
                    <Select
                      value={searchFolder ? "folder" : searchScope}
                      onValueChange={(value) => {
                        if (value === "folder") return;
                        setSearchFolder(null);
                        setSearchScope(value);
                      }}
                    >
                      <SelectTrigger
                        size="sm"
                        className="file-search-drive-select"
                        title={searchFolder?.displayPath}
                        aria-label="搜索范围"
                      >
                        <SelectValue>
                          {searchFolder
                            ? searchFolder.name
                            : searchScope === "all"
                              ? "全部 Windows 盘符"
                              : (wslSearch ? "WSL · " : "") + (searchDrive?.label ?? "盘符不可用")}
                        </SelectValue>
                      </SelectTrigger>
                      <SelectContent className="file-manager-scroll-surface">
                        {searchFolder && <SelectItem value="folder">{searchFolder.name}</SelectItem>}
                        <SelectItem value="all">全部 Windows 盘符</SelectItem>
                        {disks.map((drive) => (
                          <SelectItem value={drive.id} key={drive.id}>
                            {drive.kind === "wsl" ? "WSL · " : ""}
                            {drive.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <button
                          className="file-search-filter-trigger"
                          data-active={searchRegex || searchMatchCase || searchFileType ? "true" : undefined}
                          type="button"
                          aria-label="搜索过滤条件"
                        >
                          <Filter size={15} aria-hidden="true" />
                          <span>过滤</span>
                          {Number(searchRegex) + Number(searchMatchCase) + Number(Boolean(searchFileType)) > 0 && (
                            <small>
                              {Number(searchRegex) + Number(searchMatchCase) + Number(Boolean(searchFileType))}
                            </small>
                          )}
                          <ChevronDown size={13} aria-hidden="true" />
                        </button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent
                        className="file-search-filter-menu file-manager-scroll-surface"
                        align="end"
                        sideOffset={6}
                      >
                        <DropdownMenuCheckboxItem
                          checked={searchRegex}
                          onCheckedChange={(checked) => {
                            const nextRegex = checked === true;
                            setSearchRegex(nextRegex);
                            if (nextRegex) setSearchFileType(null);
                          }}
                          onSelect={(event) => event.preventDefault()}
                        >
                          正则表达式
                        </DropdownMenuCheckboxItem>
                        <DropdownMenuCheckboxItem
                          checked={searchMatchCase}
                          onCheckedChange={(checked) => setSearchMatchCase(checked === true)}
                          onSelect={(event) => event.preventDefault()}
                        >
                          匹配大小写
                        </DropdownMenuCheckboxItem>
                        <DropdownMenuSeparator />
                        <DropdownMenuLabel>常见文件类型</DropdownMenuLabel>
                        <DropdownMenuRadioGroup
                          value={searchFileType ?? "all"}
                          onValueChange={(value) => {
                            const nextFileType = value === "all" ? null : (value as FileSearchType);
                            setSearchFileType(nextFileType);
                            if (nextFileType) setSearchRegex(false);
                          }}
                        >
                          <DropdownMenuRadioItem value="all" indicator="check">全部类型</DropdownMenuRadioItem>
                          {FILE_TYPE_OPTIONS.map((option) => (
                            <DropdownMenuRadioItem key={option.value} value={option.value} indicator="check">
                              {option.label}
                            </DropdownMenuRadioItem>
                          ))}
                        </DropdownMenuRadioGroup>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </form>
                  <button
                    className="button button--primary file-search-submit"
                    type="submit"
                    form="file-manager-search-form"
                    disabled={!canSearch || !searchActive || searchLoading}
                  >
                    搜索
                  </button>
                  <button className="icon-button" type="button" aria-label="关闭搜索" onClick={closeSearch}>
                    <X size={16} />
                  </button>
                </section>
              ) : (
                <section className="file-manager-toolbar" aria-label="文件浏览工具栏">
                  <button
                    className="icon-button"
                    type="button"
                    aria-label="上一级目录"
                    title="上一级目录"
                    disabled={section === "home"}
                    onClick={goToParent}
                  >
                    <ArrowUp size={16} />
                  </button>
                  <PathBreadcrumbs ref={breadcrumbsRef} aria-label="当前目录路径">
                    {section !== "directory" && (
                      <PathBreadcrumb>
                        <button type="button" aria-current="page" onClick={refreshLocations}>
                          {sectionTitles[section]}
                        </button>
                      </PathBreadcrumb>
                    )}
                    {location && selectedDriveId && (
                      <>
                        <PathBreadcrumb>
                          <button type="button" onClick={() => show("computer")}>
                            此电脑
                          </button>
                        </PathBreadcrumb>
                        {pathBreadcrumbs(location.displayPath).map((breadcrumb, index, breadcrumbs) => (
                          <PathBreadcrumb key={breadcrumb.path} separator>
                            <button
                              type="button"
                              title={breadcrumb.path}
                              aria-current={index === breadcrumbs.length - 1 ? "page" : undefined}
                              onClick={() => void openLocation(selectedDriveId, breadcrumb.path)}
                            >
                              {breadcrumb.label}
                            </button>
                          </PathBreadcrumb>
                        ))}
                      </>
                    )}
                  </PathBreadcrumbs>
                  {location && selectedDriveId && (
                    <FileViewControls
                      path={location.displayPath}
                      view={viewPreference}
                      tree={tree}
                      showNext={showNext}
                      sort={sort}
                      showHidden={showHidden}
                      onNavigate={(path) => void openLocation(selectedDriveId, path)}
                      onView={(value) => {
                        setViewPreference(value);
                        if (value !== "list") switchTree(false);
                      }}
                      onTree={switchTree}
                      onNext={(enabled) => {
                        if (!enabled && selectedEntry?.isDirectory) setSelectedEntry(column);
                        if (!enabled && selection?.directoryRef === nextColumn?.entryRef) setSelection(null);
                        setShowNext(enabled);
                      }}
                      onSort={setSort}
                      onToggleHidden={() => {
                        if (
                          showHidden &&
                          selectedEntry &&
                          (selectedEntry.isHidden || hiddenParent || column?.isHidden)
                        ) {
                          protect(() => {
                            setSelectedEntry(null);
                            setColumn(null);
                            setShowHidden(false);
                          });
                        } else setShowHidden(!showHidden);
                      }}
                    />
                  )}
                  <button
                    className="icon-button"
                    type="button"
                    aria-label="刷新"
                    title="刷新"
                    onClick={refreshLocations}
                    disabled={drivesQuery.isFetching || opening}
                  >
                    <RefreshCw size={16} />
                  </button>
                  <button
                    className="icon-button"
                    type="button"
                    aria-label="搜索文件"
                    title="搜索文件（Ctrl+K）"
                    onClick={beginSearch}
                  >
                    <Search size={16} />
                  </button>
                </section>
              )}
              {opening && (
                <div className="fm-notice" role="status">
                  <LoaderCircle className="is-spinning" size={14} />
                  正在打开目录…
                </div>
              )}
              {openError && (
                <div className="fm-notice" role="alert">
                  <CircleAlert size={16} />
                  {openError.message}
                  <button
                    className="button button--secondary"
                    onClick={() => void openLocation(openError.driveId, openError.path)}
                  >
                    重试
                  </button>
                  <button className="icon-button" aria-label="关闭提示" onClick={() => setOpenError(null)}>
                    <X size={14} />
                  </button>
                </div>
              )}
              {searchActive && (
                <section className="file-entry-pane file-entry-pane--search" aria-label="当前目录文件检索结果">
                  <header className="file-entry-pane__header">
                    <div>
                      <strong>搜索结果</strong>
                      <span title={searchFolder?.displayPath ?? searchLabel}>
                        {searchFolder?.name ?? "文件检索"} · {searchLabel}
                      </span>
                    </div>
                  </header>
                  <FileSearchResults
                    key={searchResponse?.offset ?? 0}
                    native={local && !searchFolder && !wslSearch}
                    building={index?.building === true}
                    onPreviousWindow={() => void submitSearch(undefined, Math.max(0, (searchResponse?.offset ?? 0) - SEARCH_WINDOW_ITEMS))}
                    scoped={!!searchFolder}
                    wsl={wslSearch}
                    response={searchResponse}
                    loading={searchLoading}
                    error={searchError}
                    onRetry={() =>
                      void submitSearch(
                        undefined,
                        searchResponse?.items.length ? nextSearchOffset(searchResponse) : 0,
                        Boolean(searchResponse?.items.length),
                      )
                    }
                    onClear={() => {
                      setSearchDraft("");
                      setSearchFileType(null);
                      setSearchError(null);
                      setSearchResponse(null);
                      searchInputRef.current?.focus();
                    }}
                    onSelect={chooseSearchResult}
                    onLoadMore={() => {
                      if (!searchResponse || searchLoading || !searchResponse.hasMore) return;
                      void submitSearch(undefined, nextSearchOffset(searchResponse), canAppendSearchPage(searchResponse, false));
                    }}
                  />
                </section>
              )}
              {/* Search must leave the editor mounted until its unsaved guard approves navigation. */}
              <div className="fm-view" hidden={searchActive}>
                {section === "recycle" ? (
                  <RecycleBin position={position} />
                ) : section === "directory" && !restoring ? (
                  <ResizablePanelGroup orientation="horizontal" className="file-manager-columns">
                    <ResizablePanel id="file-manager-current" minSize="25%">
                      <FileEntryPane
                        {...entryActions}
                        key={JSON.stringify([location?.directoryRef, tree])}
                        revision={directoryQuery.dataUpdatedAt}
                        title="当前目录"
                        entries={entries}
                        tree={tree}
                        view={tree ? "list" : resolveFileView(viewPreference, entries.length)}
                        hasMore={!!directoryQuery.data?.nextCursor}
                        loading={directoryQuery.isPending}
                        error={directoryQuery.isError ? fileErrorMessage(directoryQuery.error) : null}
                        selectedRef={nextColumn?.entryRef ?? selectedEntry?.entryRef ?? null}
                        selection={selection?.directoryRef === activeDirectoryRef ? selection : null}
                        onSelection={(next) => activeDirectoryRef && selectMany(activeDirectoryRef, next)}
                        currentDirectoryRef={location?.directoryRef ?? ""}
                        onSelect={(entry, hidden) => selectEntry(entry, false, hidden)}
                      />
                    </ResizablePanel>
                    {nextColumn && (
                      <>
                        <ResizableHandle aria-label="调整下一级目录宽度" />
                        <ResizablePanel id="file-manager-next" defaultSize="50%" minSize="25%">
                          <FileEntryPane
                            {...entryActions}
                            next
                            key={nextColumn.entryRef}
                            revision={nextQuery.dataUpdatedAt}
                            title={"下一级目录 · " + nextColumn.name}
                            entries={nextEntries}
                            tree={false}
                            view={resolveFileView(viewPreference, nextEntries.length)}
                            hasMore={!!nextQuery.data?.nextCursor}
                        loading={nextQuery.isPending}
                            error={nextQuery.isError ? fileErrorMessage(nextQuery.error) : null}
                            selectedRef={selectedEntry?.entryRef ?? null}
                            selection={selection?.directoryRef === nextColumn.entryRef ? selection : null}
                            onSelection={(next) => selectMany(nextColumn.entryRef, next)}
                            currentDirectoryRef={nextColumn.entryRef}
                            onSelect={(entry) => selectEntry(entry, true)}
                          />
                        </ResizablePanel>
                      </>
                    )}
                    {selectedEntry && !selectedEntry.isDirectory && (
                      <>
                        <ResizableHandle aria-label="调整文件预览宽度" />
                        <ResizablePanel id="file-manager-preview" defaultSize="50%" minSize="30%">
                          <FilePreviewPane
                            position={position}
                            entry={selectedEntry}
                            onEntrySaved={(entryRef, response) => {
                              setSelectedEntry((current) =>
                                current?.entryRef === entryRef
                                  ? {
                                      ...current,
                                      modifiedAt: response.modifiedAt,
                                      sizeBytes: response.sizeBytes,
                                    }
                                  : current,
                              );
                              void refreshDirectories();
                            }}
                          />
                        </ResizablePanel>
                      </>
                    )}
                  </ResizablePanelGroup>
                ) : drivesQuery.isPending ? (
                  <div className="loading-state file-manager-state" role="status">
                    正在读取本机位置…
                  </div>
                ) : drivesQuery.isError || !drives.length ? (
                  <div className="empty-panel file-manager-state file-manager-state--error" role="alert">
                    <FolderSearch2 size={30} />
                    <strong>无法读取本机位置</strong>
                    {drivesQuery.isError && <span>{fileErrorMessage(drivesQuery.error)}</span>}
                    <button className="button button--secondary" onClick={refreshLocations}>
                      重新读取磁盘
                    </button>
                  </div>
                ) : (
                  <FileLocationOverview {...navigation} />
                )}
              </div>
            </div>
          </ResizablePanel>
        </ResizablePanelGroup>

        <TextEntryDialog
          open={Boolean(renameEntry)}
          onDirtyChange={setRenameDirty}
          title="重命名"
          label="新名称"
          initialValue={renameEntry?.name ?? ""}
          pending={mutationPending}
          onOpenChange={(open) => {
            if (!open) setRenameEntry(null);
          }}
          onConfirm={(value) => void confirmRename(value)}
        />
        <TextEntryDialog
          open={Boolean(creation)}
          onDirtyChange={setCreationDirty}
          title={creation?.kind === "file" ? "新建文件" : "新建文件夹"}
          label={creation?.kind === "file" ? "文件名称" : "文件夹名称"}
          confirmLabel="创建"
          pending={mutationPending}
          onOpenChange={(open) => {
            if (!open) setCreation(null);
          }}
          onConfirm={(value) => void confirmCreate(value)}
        />
        <DeleteEntryDialog
          open={Boolean(deleteEntry)}
          entryName={deleteEntry?.entry.name ?? ""}
          count={deleteEntry?.entries.length ?? 0}
          permanent={!!deleteEntry?.permanent}
          entryPath={deleteEntry?.entry.displayPath ?? ""}
          pending={mutationPending}
          onOpenChange={(open) => {
            if (!open) setDeleteEntry(null);
          }}
          onConfirm={confirmDelete}
        />
      </main>
    </>
  );
}
