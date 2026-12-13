import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { ArrowUp, RefreshCw, ChevronDown, CircleAlert, Filter, FolderSearch2, LoaderCircle, Search, X } from "lucide-react";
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
import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import type {
  ChangeFileFavoriteRequest,
  FileEntryAction,
  SearchEverythingFilesRequest,
  DirectoryEntry,
  DirectoryLocation,
  EverythingFileType,
  FileOperationEvent,
  FileSearchResponse,
  FileSearchResult,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { everythingStatusQueryKey, observeEverythingStatus } from "./everything-status";
import { DeleteEntryDialog, TextEntryDialog } from "./FileManagerDialogs";
import { FileViewControls } from "./FileViewControls";
import { FileEntryPane } from "./FileEntryPane";
import { FilePreviewPane } from "./FilePreviewPane";
import { FileSearchResults } from "./FileSearchResults";
import { fileCommandData, fileErrorMessage } from "./ipc";
import {
  EVERYTHING_SEARCH_DEBOUNCE_MS,
  acceptsEverythingResponse,
  canLoadMoreEverything,
  nextEverythingOffset,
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

type ClipboardState = { entry: DirectoryEntry; mode: "copy" | "cut" } | null;

const FILE_TYPE_OPTIONS: ReadonlyArray<{ value: EverythingFileType; label: string }> = [
  { value: "document", label: "文档" },
  { value: "image", label: "图片" },
  { value: "audio", label: "音频" },
  { value: "video", label: "视频" },
  { value: "code", label: "代码" },
  { value: "archive", label: "压缩包" },
  { value: "executable", label: "可执行文件" },
];

export function FileManagerPage() {
  const pageRef = useRef<HTMLElement>(null);
  const { request: requestProtectedAction, wouldBlock } = useWorkspaceProtection();
  const protect = useCallback(
    (action: () => void | Promise<void>) => {
      void requestProtectedAction(["/files/explorer"], action);
    },
    [requestProtectedAction],
  );
  const mutationPendingRef = useRef(false);
  const [mutationPending, setMutationPending] = useState(false);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [section, setSection] = useState<Section>("home");
  const [hiddenParent, setHiddenParent] = useState(false);
  const [tree, setTree] = useState(false);
  const [showHidden, setShowHidden] = useState(false);
  const [showNext, setShowNext] = useState(true);
  const [column, setColumn] = useState<DirectoryEntry | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState<{ driveId: string; path: string | undefined; message: string } | null>(null);
  const navigationSequenceRef = useRef(0);
  useEffect(
    () => () => {
      navigationSequenceRef.current += 1;
    },
    [],
  );
  const [selectedDriveId, setSelectedDriveId] = useState<string | null>(null);
  const [location, setLocation] = useState<DirectoryLocation | null>(null);
  const breadcrumbsRef = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const path = breadcrumbsRef.current;
    if (!path) return;
    const revealCurrent = () => {
      path.scrollLeft = path.scrollWidth;
    };
    revealCurrent();
    const observer = new ResizeObserver(revealCurrent);
    observer.observe(path);
    return () => observer.disconnect();
  }, [location, searchOpen]);

  const [selectedEntry, setSelectedEntry] = useState<DirectoryEntry | null>(null);
  const [viewPreference, setViewPreference] = useState<FileViewPreference>("auto");
  const [sort, setSort] = useState<FileSortOption>("nameAsc");
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [renameEntry, setRenameEntry] = useState<DirectoryEntry | null>(null);
  const [deleteEntry, setDeleteEntry] = useState<{ entry: DirectoryEntry; permanent: boolean } | null>(null);
  const [creation, setCreation] = useState<{ parentRef: string; kind: "file" | "folder" } | null>(null);
  const [searchFolder, setSearchFolder] = useState<DirectoryEntry | null>(null);
  const [searchScope, setSearchScope] = useState("all");
  const [searchDraft, setSearchDraft] = useState("");
  const [searchRegex, setSearchRegex] = useState(false);
  const [searchMatchCase, setSearchMatchCase] = useState(false);
  const [searchFileType, setSearchFileType] = useState<EverythingFileType | null>(null);
  const [searchResponse, setSearchResponse] = useState<FileSearchResponse | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const statusBarTargets = useStatusBarTargets("/files/explorer");
  const searchRequestSequenceRef = useRef(0);
  const queryClient = useQueryClient();

  const drivesQuery = useQuery({
    queryKey: ["file-manager-drives"],
    queryFn: () => fileCommandData(commands.listFileDrives()),
    retry: false,
  });

  const everythingQuery = useQuery({
    queryKey: everythingStatusQueryKey,
    queryFn: () => fileCommandData(commands.getEverythingStatus(false)),
    retry: false,
  });

  useEffect(() => observeEverythingStatus(queryClient), [queryClient]);
  const wslSpace = useQuery({
    queryKey: ["file-manager-wsl-space"],
    queryFn: () => fileCommandData(commands.listWslDriveSpace()),
    enabled: !!drivesQuery.data?.some((d) => d.kind === "wsl"),
    retry: false,
    staleTime: 30_000,
  });
  const drives = useMemo(
    () =>
      (drivesQuery.data ?? []).map((drive) =>
        !wslSpace.isError && drive.kind === "wsl" ? (wslSpace.data?.find((wsl) => wsl.id === drive.id) ?? drive) : drive,
      ),
    [drivesQuery.data, wslSpace.data, wslSpace.isError],
  );
  const disks = drives.filter((d) => d.kind === "disk");
  const favoritesQuery = useQuery({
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
    const sync = () => void queryClient.invalidateQueries({ queryKey: ["file-manager-favorites"] });
    window.addEventListener("focus", sync);
    return () => window.removeEventListener("focus", sync);
  }, [queryClient]);
  const removeBookmark = (path: string) => {
    if (!changeFavorite.isPending) changeFavorite.mutate({ action: "unpin", path });
  };
  const toggleBookmark = (entry: DirectoryEntry) => {
    if (pinned.has(folderKey(entry.displayPath))) removeBookmark(entry.displayPath);
    else if (!changeFavorite.isPending) changeFavorite.mutate({ action: "pin", entryRef: entry.entryRef });
  };

  const directoryQuery = useQuery({
    ...directoryListing(location?.directoryRef ?? ""),
    enabled: !!location,
  });
  const nextColumn =
    tree || !showNext || !column
      ? undefined
      : directoryQuery.data?.entries.find(
          (item) => item.entryRef === column.entryRef && item.isDirectory && (showHidden || !item.isHidden),
        );
  const nextQuery = useQuery({
    ...directoryListing(nextColumn?.entryRef ?? ""),
    enabled: !!nextColumn,
  });

  const closeSearch = () => {
    searchRequestSequenceRef.current += 1;
    setSearchOpen(false);
    setSearchFolder(null);
    setSearchDraft("");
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
      setLocation(location);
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
        if (scope.providerKind === "wsl" && !wslSpace.data?.some((d) => d.id === driveId)) void wslSpace.refetch();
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
  const canSearch = !!searchFolder || everythingReady;
  const searchIndexLabel = everythingReady
    ? `Everything${everythingStatus?.version ? ` ${everythingStatus.version}` : ""} 服务已就绪`
    : (everythingStatus?.message ?? "正在检测 Everything…");
  const statusBarPortals = statusBarTargets ? (
    <>
      {createPortal(
        <div className="file-everything-status" data-ready={everythingReady ? "true" : undefined}>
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

  const copyEntry = (entry: DirectoryEntry) => setClipboard({ entry, mode: "copy" });
  const cutEntry = (entry: DirectoryEntry) => setClipboard({ entry, mode: "cut" });

  const pasteInto = useCallback(
    async (directoryRef: string) => {
      if (!clipboard) return;
      const channel = new Channel<FileOperationEvent>();
      channel.onmessage = (event) => {
        if (event.type === "failed") toast.error(event.error.message);
      };
      try {
        const request = {
          sourceRefs: [clipboard.entry.entryRef],
          targetDirectoryRef: directoryRef,
          conflictStrategy: "keepBoth" as const,
        };
        if (clipboard.mode === "copy") {
          await fileCommandData(commands.copyEntries(request, channel));
        } else {
          await fileCommandData(commands.moveEntries(request, channel));
          if (selectedEntry?.entryRef === clipboard.entry.entryRef) setSelectedEntry(null);
          setClipboard(null);
        }
        await refreshDirectories();
        toast.success(clipboard.mode === "copy" ? "已复制项目" : "已移动项目");
      } catch (error) {
        toast.error(fileErrorMessage(error));
      }
    },
    [clipboard, refreshDirectories, selectedEntry?.entryRef],
  );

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
    try {
      const { entry, permanent } = deleteEntry;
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
        await fileCommandData(commands.trashEntries({ entryRefs: [entry.entryRef] }));
        void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
      }
      if (clipboard?.entry.entryRef === entry.entryRef) setClipboard(null);
      if (column?.entryRef === entry.entryRef) setColumn(null);
      setDeleteEntry(null);
      setSelectedEntry(null);
      await refreshDirectories();
      toast.success(permanent ? "已永久删除" : "已移到回收站");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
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
      const query = searchDraft.trim();
      if (!canSearch) {
        setSearchError(everythingStatus?.message ?? "Everything 尚未就绪");
        return;
      }
      if (query.length < 1) {
        setSearchError("请输入至少 1 个字符");
        return;
      }
      setSearchLoading(true);
      setSearchError(null);
      const requestSequence = searchRequestSequenceRef.current + 1;
      searchRequestSequenceRef.current = requestSequence;
      try {
        const request: SearchEverythingFilesRequest = {
          query,
          driveIds: searchFolder || searchScope === "all" ? [] : [searchScope],
          regex: searchRegex,
          matchCase: searchMatchCase,
          fileType: searchFileType,
          limit: 256,
          offset,
        };
        const response = searchFolder
          ? await fileCommandData(commands.searchFileFolder(searchFolder.entryRef, request))
          : await fileCommandData(commands.searchEverythingFiles(request));
        if (!response) return;
        // A slower page must never replace a newer query/page.  This also makes
        // repeated "加载更多" clicks safe while the previous request is in
        // flight.
        if (!acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) return;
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
        if (!acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) return;
        if (!append) setSearchResponse(null);
        setSearchError(fileErrorMessage(error));
      } finally {
        if (acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) {
          setSearchLoading(false);
        }
      }
    },
    [
      canSearch,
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
    if (!canSearch || !searchDraft.trim()) return;
    setSearchResponse(null);
    setSearchError(null);
    setSearchLoading(false);
    const timer = window.setTimeout(() => {
      void submitSearch();
    }, EVERYTHING_SEARCH_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
      if (searchFolder) void commands.searchFileFolder(searchFolder.entryRef, null).catch(() => undefined);
    };
  }, [canSearch, searchFolder, searchDraft, searchFileType, searchMatchCase, searchRegex, searchScope, submitSearch]);

  const chooseSearchResult = (result: FileSearchResult) =>
    void openLocation(result.driveId, result.isDirectory ? result.displayPath : result.parentPath);

  useEffect(() => {
    if (searchOpen) searchInputRef.current?.focus();
  }, [searchOpen]);

  useEffect(() => {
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
        setSearchOpen(true);
        searchInputRef.current?.focus();
        return;
      }
      if (searchDraft.trim() || !target.closest(".file-entry-pane")) return;
      if (event.ctrlKey && event.key.toLowerCase() === "v" && activeDirectoryRef) {
        event.preventDefault();
        void pasteInto(target.closest<HTMLElement>(".file-entry-pane")?.dataset.directoryRef || activeDirectoryRef);
        return;
      }
      // A focused expansion arrow or the other column must never operate on
      // a previous, possibly invisible selection.
      if (!selectedEntry || target.closest<HTMLElement>("[data-entry-ref]")?.dataset.entryRef !== selectedEntry.entryRef)
        return;
      if (event.key === "F2") {
        event.preventDefault();
        protect(() => setRenameEntry(selectedEntry));
      } else if (event.key === "Delete") {
        event.preventDefault();
        protect(() => setDeleteEntry({ entry: selectedEntry, permanent: false }));
      } else if (event.ctrlKey && event.key.toLowerCase() === "c") {
        event.preventDefault();
        copyEntry(selectedEntry);
      } else if (event.ctrlKey && event.key.toLowerCase() === "x") {
        event.preventDefault();
        cutEntry(selectedEntry);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeDirectoryRef, pasteInto, protect, searchDraft, selectedEntry]);

  const switchTree = (enabled: boolean) => {
    if (tree === enabled) return;
    setTree(enabled);
    setColumn(null);
    if (selectedEntry?.isDirectory) setSelectedEntry(null);
  };

  const runAction = async (entry: DirectoryEntry, action: Exclude<FileEntryAction, { action: "deletePermanently" }>) => {
    const notice = action.action === "archive" ? { id: toast.loading("正在压缩 " + entry.name) } : undefined;
    try {
      await fileCommandData(commands.runFileEntryAction(entry.entryRef, action));
      if (action.action === "archive") {
        await refreshDirectories();
        toast.success("已创建 " + entry.name + "." + action.format, notice);
      }
    } catch (error) {
      toast.error(fileErrorMessage(error), notice);
    }
  };

  const openSystemMenu = (entry: DirectoryEntry) =>
    protect(async () => {
      try {
        if (await fileCommandData(commands.showNativeFileMenu(entry.entryRef))) {
          await refreshDirectories();
          void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
        }
      } catch (error) {
        toast.error(fileErrorMessage(error));
      }
    });

  const entryActions = {
    sort,
    showHidden,
    pinned,
    onPin: toggleBookmark,
    clipboardAvailable: Boolean(clipboard),
    onOpen: openEntry,
    onCopy: copyEntry,
    onCut: cutEntry,
    onPaste: (ref: string) => void pasteInto(ref),
    onRename: (entry: DirectoryEntry) => protect(() => setRenameEntry(entry)),
    onDelete: (entry: DirectoryEntry, permanent: boolean) => protect(() => setDeleteEntry({ entry, permanent })),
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
    if (drives.some((d) => d.kind === "wsl")) void wslSpace.refetch();
    void refreshDirectories();
    if (section === "recycle") void queryClient.invalidateQueries({ queryKey: ["file-manager-recycle"] });
  };

  return (
    <>
      {statusBarPortals}
      <main className="file-manager-page split-pane-page" ref={pageRef}>
        <ResizablePanelGroup orientation="horizontal" className="file-manager-columns">
          <ResizablePanel
            id="file-manager-sidebar"
            defaultSize="18rem"
            minSize="14rem"
            maxSize="45%"
            groupResizeBehavior="preserve-pixel-size"
          >
            <FileSidebar {...navigation} />
          </ResizablePanel>
          <ResizableHandle aria-label="调整文件管理侧栏宽度" />
          <ResizablePanel id="file-manager-content" minSize="320px">
            <div className="fm-content">
              {searchOpen ? (
                <section className="file-manager-search" aria-label="快速文件检索">
                  <form className="file-manager-search__form" onSubmit={submitSearch}>
                    <Search size={16} aria-hidden="true" />
                    <input
                      ref={searchInputRef}
                      onKeyDown={(event) => {
                        if (event.key === "Escape") closeSearch();
                      }}
                      value={searchDraft}
                      placeholder={
                        searchFolder
                          ? "在“" + searchFolder.name + "”及其子文件夹中搜索"
                          : everythingReady
                            ? "Everything 文件检索（Ctrl+K）"
                            : "等待 Everything 就绪"
                      }
                      aria-label="文件名"
                      disabled={!canSearch}
                      onChange={(event) => {
                        setSearchDraft(event.target.value);
                        setSearchError(null);
                        if (!event.target.value) {
                          searchRequestSequenceRef.current += 1;
                          setSearchResponse(null);
                          setSearchLoading(false);
                        }
                      }}
                    />
                    {searchDraft && (
                      <button
                        className="file-search-clear"
                        type="button"
                        aria-label="清空搜索"
                        onClick={() => {
                          setSearchDraft("");
                          searchRequestSequenceRef.current += 1;
                          setSearchResponse(null);
                          setSearchError(null);
                          setSearchLoading(false);
                        }}
                      >
                        <X size={14} />
                      </button>
                    )}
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
                              ? "全部盘符"
                              : disks.find((drive) => drive.id === searchScope)?.label}
                        </SelectValue>
                      </SelectTrigger>
                      <SelectContent className="file-manager-scroll-surface">
                        {searchFolder && <SelectItem value="folder">{searchFolder.name}</SelectItem>}
                        <SelectItem value="all">全部盘符</SelectItem>
                        {disks.map((drive) => (
                          <SelectItem value={drive.id} key={drive.id}>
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
                            <small>{Number(searchRegex) + Number(searchMatchCase) + Number(Boolean(searchFileType))}</small>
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
                            const nextFileType = value === "all" ? null : (value as EverythingFileType);
                            setSearchFileType(nextFileType);
                            if (nextFileType) setSearchRegex(false);
                          }}
                        >
                          <DropdownMenuRadioItem value="all">全部类型</DropdownMenuRadioItem>
                          {FILE_TYPE_OPTIONS.map((option) => (
                            <DropdownMenuRadioItem key={option.value} value={option.value}>
                              {option.label}
                            </DropdownMenuRadioItem>
                          ))}
                        </DropdownMenuRadioGroup>
                      </DropdownMenuContent>
                    </DropdownMenu>
                    <button className="button button--primary file-search-submit" type="submit" disabled={!canSearch}>
                      搜索
                    </button>
                  </form>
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
                  <PathBreadcrumbs ref={breadcrumbsRef} className="file-path-breadcrumbs" aria-label="当前目录路径">
                    {section !== "directory" && (
                      <PathBreadcrumb className="file-path-breadcrumb" separator={false}>
                        <button type="button" aria-current="page" onClick={refreshLocations}>
                          {sectionTitles[section]}
                        </button>
                      </PathBreadcrumb>
                    )}
                    {location && selectedDriveId && (
                      <>
                        <PathBreadcrumb className="file-path-breadcrumb" separator={false}>
                          <button type="button" onClick={() => show("computer")}>
                            此电脑
                          </button>
                        </PathBreadcrumb>
                        {pathBreadcrumbs(location.displayPath).map((breadcrumb, index, breadcrumbs) => (
                          <PathBreadcrumb className="file-path-breadcrumb" key={breadcrumb.path} separator>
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
                        setShowNext(enabled);
                      }}
                      onSort={setSort}
                      onToggleHidden={() => {
                        if (showHidden && selectedEntry && (selectedEntry.isHidden || hiddenParent || column?.isHidden)) {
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
                    title="Everything 文件检索（Ctrl+K）"
                    onClick={() => setSearchOpen(true)}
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
              {searchDraft.trim() && (
                <section className="file-entry-pane file-entry-pane--search" aria-label="当前目录文件检索结果">
                  <header className="file-entry-pane__header">
                    <div>
                      <strong>搜索结果</strong>
                      <span title={searchFolder?.displayPath ?? searchDraft.trim()}>
                        {searchFolder?.name ?? "文件检索"} · {searchDraft.trim()}
                      </span>
                    </div>
                  </header>
                  <FileSearchResults
                    scoped={!!searchFolder}
                    response={searchResponse}
                    loading={searchLoading}
                    error={searchError}
                    onRetry={() =>
                      void submitSearch(
                        undefined,
                        searchResponse?.items.length ? nextEverythingOffset(searchResponse) : 0,
                        Boolean(searchResponse?.items.length),
                      )
                    }
                    onClear={() => {
                      setSearchDraft("");
                      setSearchError(null);
                      setSearchResponse(null);
                      searchInputRef.current?.focus();
                    }}
                    onSelect={chooseSearchResult}
                    onLoadMore={() => {
                      if (!searchResponse || !canLoadMoreEverything(searchResponse, searchLoading)) return;
                      void submitSearch(undefined, nextEverythingOffset(searchResponse), true);
                    }}
                  />
                </section>
              )}
              {/* Search must leave the editor mounted until its unsaved guard approves navigation. */}
              <div className="fm-view" hidden={!!searchDraft.trim()}>
                {section === "recycle" ? (
                  <RecycleBin />
                ) : section === "directory" ? (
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
                        loading={directoryQuery.isPending}
                        error={directoryQuery.isError ? fileErrorMessage(directoryQuery.error) : null}
                        selectedRef={nextColumn?.entryRef ?? selectedEntry?.entryRef ?? null}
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
                            key={nextColumn.entryRef}
                            revision={nextQuery.dataUpdatedAt}
                            title={"下一级目录 · " + nextColumn.name}
                            entries={nextEntries}
                            tree={false}
                            view={resolveFileView(viewPreference, nextEntries.length)}
                            loading={nextQuery.isPending}
                            error={nextQuery.isError ? fileErrorMessage(nextQuery.error) : null}
                            selectedRef={selectedEntry?.entryRef ?? null}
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
                  <div className="file-manager-state" role="status">
                    正在读取本机位置…
                  </div>
                ) : drivesQuery.isError || !drives.length ? (
                  <div className="file-manager-state file-manager-state--error" role="alert">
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
