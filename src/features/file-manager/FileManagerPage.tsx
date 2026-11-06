import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import {
  ChevronLeft,
  ChevronDown,
  CircleAlert,
  Filter,
  FolderSearch2,
  Grid2X2,
  List,
  LoaderCircle,
  Search,
  SquareStack,
  X,
} from "lucide-react";
import { useLocation } from "react-router-dom";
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
  ToggleGroup,
  ToggleGroupItem,
  showSaveSuccessToast,
} from "../../components/ui";
import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import type {
  DirectoryEntry,
  DirectoryListing,
  DirectoryScope,
  EverythingFileType,
  FileOperationEvent,
  FileSearchResponse,
  FileSearchResult,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { everythingStatusQueryKey, observeEverythingStatus } from "./everything-status";
import { DeleteEntryDialog, TextEntryDialog } from "./FileManagerDialogs";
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
  sortFileEntries,
  type FileSortOption,
  type FileViewPreference,
} from "./model";
import "./file-manager.css";

type DirectoryLocation = { directoryRef: string; displayPath: string };
type ClipboardState = { entry: DirectoryEntry; mode: "copy" | "cut" } | null;
type ActivePane = "left" | "middle";
type PaneSelections = Record<ActivePane, string | null>;
type StatusBarTargets = { left: HTMLElement; right: HTMLElement } | null;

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
  const location = useLocation();
  const pageRef = useRef<HTMLElement>(null);
  const { request: requestProtectedAction, wouldBlock } = useWorkspaceProtection();
  const protect = useCallback((action: () => void | Promise<void>) => {
    void requestProtectedAction(["/files/explorer"], action);
  }, [requestProtectedAction]);
  const mutationPendingRef = useRef(false);
  const [mutationPending, setMutationPending] = useState(false);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const initializedDriveRef = useRef<string | null>(null);
  const pendingSearchNavigationRef = useRef<FileSearchResult | null>(null);
  const navigationSequenceRef = useRef(0);
  useEffect(() => () => { navigationSequenceRef.current += 1; }, []);
  const [selectedDriveId, setSelectedDriveId] = useState<string | null>(null);
  const [leftLocation, setLeftLocation] = useState<DirectoryLocation | null>(null);
  const [middleLocation, setMiddleLocation] = useState<DirectoryLocation | null>(null);
  const [selectedEntry, setSelectedEntry] = useState<DirectoryEntry | null>(null);
  const [selectedRefs, setSelectedRefs] = useState<PaneSelections>({ left: null, middle: null });
  const [activePane, setActivePane] = useState<ActivePane>("left");
  const [viewPreference, setViewPreference] = useState<FileViewPreference>("auto");
  const [leftSort, setLeftSort] = useState<FileSortOption>("nameAsc");
  const [middleSort, setMiddleSort] = useState<FileSortOption>("nameAsc");
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [renameEntry, setRenameEntry] = useState<DirectoryEntry | null>(null);
  const [deleteEntry, setDeleteEntry] = useState<DirectoryEntry | null>(null);
  const [createParentRef, setCreateParentRef] = useState<string | null>(null);
  const [searchScope, setSearchScope] = useState("all");
  const [searchDraft, setSearchDraft] = useState("");
  const [searchRegex, setSearchRegex] = useState(false);
  const [searchMatchCase, setSearchMatchCase] = useState(false);
  const [searchFileType, setSearchFileType] = useState<EverythingFileType | null>(null);
  const [searchResponse, setSearchResponse] = useState<FileSearchResponse | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [statusBarTargets, setStatusBarTargets] = useState<StatusBarTargets>(null);
  const searchRequestSequenceRef = useRef(0);
  const queryClient = useQueryClient();

  useEffect(() => {
    if (location.pathname !== "/files/explorer") {
      setStatusBarTargets(null);
      return;
    }
    const left = document.getElementById("bottom-status-bar-left-slot");
    const right = document.getElementById("bottom-status-bar-right-slot");
    setStatusBarTargets(left && right ? { left, right } : null);
  }, [location.pathname]);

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
  const scopeQuery = useQuery({
    queryKey: ["file-manager-scope", selectedDriveId],
    queryFn: () => fileCommandData(commands.openFileManagerScope({ driveId: selectedDriveId! })),
    enabled: Boolean(selectedDriveId),
    retry: false,
  });
  const leftQuery = useDirectoryListing(leftLocation);
  const middleQuery = useDirectoryListing(middleLocation);

  useEffect(() => {
    if (!selectedDriveId && drivesQuery.data?.[0]) {
      setSelectedDriveId(drivesQuery.data[0].id);
    }
  }, [drivesQuery.data, selectedDriveId]);

  const navigateToSearchResult = useCallback(async (
    result: FileSearchResult,
    scope: DirectoryScope,
  ) => {
    const sequence = ++navigationSequenceRef.current;
    try {
      const location = await fileCommandData(commands.resolveDirectoryPath({
        directoryRef: scope.initialRef,
        path: result.isDirectory ? result.displayPath : result.parentPath,
      }));
      if (sequence !== navigationSequenceRef.current) return;
      protect(() => {
        setLeftLocation(location);
        setMiddleLocation(null);
        setSelectedEntry(null);
        setSelectedRefs({ left: null, middle: null });
        setActivePane("left");
        searchRequestSequenceRef.current += 1;
        setSearchDraft("");
        setSearchResponse(null);
        setSearchError(null);
      });
    } catch (error) {
      toast.error(fileErrorMessage(error));
    }
  }, [protect]);

  useEffect(() => {
    const scope = scopeQuery.data;
    if (!scope || !selectedDriveId || initializedDriveRef.current === selectedDriveId) return;
    initializedDriveRef.current = selectedDriveId;
    const pending = pendingSearchNavigationRef.current;
    if (pending?.driveId === selectedDriveId) {
      pendingSearchNavigationRef.current = null;
      void navigateToSearchResult(pending, scope);
    } else {
      setLeftLocation(scopeLocation(scope));
      setMiddleLocation(null);
      setSelectedEntry(null);
      setSelectedRefs({ left: null, middle: null });
    }
  }, [navigateToSearchResult, scopeQuery.data, selectedDriveId]);

  const leftEntries = useMemo(
    () => sortFileEntries(leftQuery.data?.entries ?? [], leftSort),
    [leftQuery.data?.entries, leftSort],
  );
  const middleEntries = useMemo(
    () => sortFileEntries(middleQuery.data?.entries ?? [], middleSort),
    [middleQuery.data?.entries, middleSort],
  );
  const selectedDrive = drivesQuery.data?.find((drive) => drive.id === selectedDriveId);
  const everythingStatus = everythingQuery.data;
  const everythingReady = everythingStatus?.canSearch === true;
  const searchIndexLabel = everythingReady
    ? `Everything${everythingStatus?.version ? ` ${everythingStatus.version}` : ""} 服务已就绪`
    : everythingStatus?.message ?? "正在检测 Everything…";
  const activeDirectoryRef = activePane === "middle" && middleLocation
    ? middleLocation.directoryRef
    : leftLocation?.directoryRef;
  const statusBarPortals = statusBarTargets ? (
    <>
      {createPortal(
        <div
          className="file-everything-status"
          data-ready={everythingReady ? "true" : undefined}
        >
          {everythingStatus?.availability === "checking" || everythingStatus?.availability === "starting" || everythingStatus?.availability === "databaseLoading"
            ? <LoaderCircle className="is-spinning" size={13} aria-hidden="true" />
            : everythingReady
              ? <span className="file-everything-status__dot" aria-hidden="true" />
              : <CircleAlert size={13} aria-hidden="true" />}
          <span role="status" aria-live="polite">{searchIndexLabel}</span>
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
              >重新检测</button>
              <button
                className="button button--primary file-status-action"
                type="button"
                onClick={() => {
                  void fileCommandData(commands.openEverythingDownloadPage())
                    .catch((error) => toast.error(fileErrorMessage(error)));
                }}
              >安装服务</button>
            </>
          )}
        </div>,
        statusBarTargets.left,
        "file-manager-everything-status",
      )}
      {createPortal(
        <ToggleGroup type="single" value={viewPreference} onValueChange={value => { if (value === "auto" || value === "grid" || value === "list") setViewPreference(value); }} className="file-view-switch" aria-label="显示方式">
          <ToggleGroupItem value="auto" title="自动" aria-label="自动显示">
            <SquareStack size={14} /><span>自动</span>
          </ToggleGroupItem>
          <ToggleGroupItem value="grid" title="大图标（超过 200 项时使用虚拟列表）" aria-label="大图标">
            <Grid2X2 size={14} /><span>大图标</span>
          </ToggleGroupItem>
          <ToggleGroupItem value="list" title="列表" aria-label="列表">
            <List size={14} /><span>列表</span>
          </ToggleGroupItem>
        </ToggleGroup>,
        statusBarTargets.right,
        "file-manager-view-switch",
      )}
    </>
  ) : null;

  const refreshDirectories = useCallback(async () => {
    await Promise.all([leftQuery.refetch(), middleLocation ? middleQuery.refetch() : Promise.resolve()]);
  }, [leftQuery.refetch, middleLocation, middleQuery.refetch]);

  const selectEntry = useCallback((entry: DirectoryEntry, pane: ActivePane) => {
    if (entry.entryRef === selectedEntry?.entryRef) { setActivePane(pane); return true; }
    const blocked = wouldBlock(["/files/explorer"]);
    protect(() => {
      navigationSequenceRef.current += 1;
      setActivePane(pane);
      setSelectedEntry(entry);
      setSelectedRefs((current) => pane === "left"
        ? { left: entry.entryRef, middle: null }
        : { ...current, middle: entry.entryRef });
      if (pane === "left") {
        setMiddleLocation(entry.isDirectory
          ? { directoryRef: entry.entryRef, displayPath: entry.displayPath }
          : null);
      }
    });
    return !blocked;
  }, [protect, selectedEntry?.entryRef, wouldBlock]);

  const openEntry = useCallback((entry: DirectoryEntry, pane: ActivePane) => {
    if (!entry.isDirectory) { selectEntry(entry, pane); return; }
    protect(() => {
      navigationSequenceRef.current += 1;
      setActivePane(pane);
      setSelectedEntry(entry);
      setLeftLocation({ directoryRef: entry.entryRef, displayPath: entry.displayPath });
      setMiddleLocation(null);
      setSelectedRefs({ left: null, middle: null });
      setActivePane("left");
    });
  }, [protect, selectEntry]);

  const goToParent = () => {
    const parent = leftQuery.data?.parent;
    if (!parent) return;
    protect(() => {
      navigationSequenceRef.current += 1;
      searchRequestSequenceRef.current += 1;
      setSearchDraft("");
      setSearchResponse(null);
      setSearchError(null);
      setLeftLocation(parent);
      setMiddleLocation(null);
      setSelectedEntry(null);
      setSelectedRefs({ left: null, middle: null });
    });
  };

  const navigateToPath = async (path: string) => {
    if (!leftLocation) return;
    const sequence = ++navigationSequenceRef.current;
    try {
      const location = await fileCommandData(commands.resolveDirectoryPath({
        directoryRef: leftLocation.directoryRef,
        path,
      }));
      if (sequence !== navigationSequenceRef.current) return;
      // Resolve first, then check the live buffer. Edits made while path
      // resolution is in flight still need explicit discard confirmation.
      protect(() => {
        setLeftLocation(location);
        setMiddleLocation(null);
        setSelectedEntry(null);
        setSelectedRefs({ left: null, middle: null });
        searchRequestSequenceRef.current += 1;
        setSearchDraft("");
        setSearchResponse(null);
        setSearchError(null);
      });
    } catch (error) {
      toast.error(fileErrorMessage(error));
    }
  };

  const copyEntry = (entry: DirectoryEntry) => setClipboard({ entry, mode: "copy" });
  const cutEntry = (entry: DirectoryEntry) => setClipboard({ entry, mode: "cut" });

  const pasteInto = useCallback(async (directoryRef: string) => {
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
        if (middleLocation?.directoryRef === clipboard.entry.entryRef) setMiddleLocation(null);
        if (selectedEntry?.entryRef === clipboard.entry.entryRef) setSelectedEntry(null);
        setClipboard(null);
      }
      await refreshDirectories();
      toast.success(clipboard.mode === "copy" ? "已复制项目" : "已移动项目");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    }
  }, [clipboard, middleLocation?.directoryRef, refreshDirectories, selectedEntry?.entryRef]);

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
      const updated = await fileCommandData(commands.renameEntry({
        entryRef: renameEntry.entryRef,
        newName,
      }));
      if (middleLocation?.directoryRef === renameEntry.entryRef && updated.isDirectory) {
        setMiddleLocation({ directoryRef: updated.entryRef, displayPath: updated.displayPath });
      }
      setRenameEntry(null);
      setSelectedEntry(updated);
      setSelectedRefs((current) => ({
        left: current.left === renameEntry.entryRef ? updated.entryRef : current.left,
        middle: current.middle === renameEntry.entryRef ? updated.entryRef : current.middle,
      }));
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
      await fileCommandData(commands.trashEntries({ entryRefs: [deleteEntry.entryRef] }));
      if (middleLocation?.directoryRef === deleteEntry.entryRef) setMiddleLocation(null);
      setDeleteEntry(null);
      setSelectedEntry(null);
      setSelectedRefs((current) => ({
        left: current.left === deleteEntry.entryRef ? null : current.left,
        middle: current.middle === deleteEntry.entryRef ? null : current.middle,
      }));
      await refreshDirectories();
      toast.success("已移到回收站");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
      mutationPendingRef.current = false;
      setMutationPending(false);
    }
  };

  const confirmCreateFolder = async (name: string) => {
    if (!createParentRef || mutationPendingRef.current) return;
    mutationPendingRef.current = true;
    setMutationPending(true);
    try {
      await fileCommandData(commands.createDirectory({ parentRef: createParentRef, name }));
      setCreateParentRef(null);
      await refreshDirectories();
      showSaveSuccessToast("已创建文件夹");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
      mutationPendingRef.current = false;
      setMutationPending(false);
    }
  };

  const submitSearch = useCallback(async (event?: FormEvent, offset = 0, append = false) => {
    event?.preventDefault();
    const query = searchDraft.trim();
    if (!everythingReady) {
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
      const response = await fileCommandData(commands.searchEverythingFiles({
        query,
        driveIds: searchScope === "all" ? [] : [searchScope],
        regex: searchRegex,
        matchCase: searchMatchCase,
        fileType: searchFileType,
        limit: 256,
        offset,
      }));
      // A slower page must never replace a newer query/page.  This also makes
      // repeated "加载更多" clicks safe while the previous request is in
      // flight.
      if (!acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) return;
      setSearchResponse((previous) => append && previous
        ? {
            ...response,
            offset: previous.offset,
            items: [...previous.items, ...response.items],
          }
        : response);
    } catch (error) {
      if (!acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) return;
      if (!append) setSearchResponse(null);
      setSearchError(fileErrorMessage(error));
    } finally {
      if (acceptsEverythingResponse(requestSequence, searchRequestSequenceRef.current)) {
        setSearchLoading(false);
      }
    }
  }, [
    everythingReady,
    everythingStatus?.message,
    searchDraft,
    searchFileType,
    searchMatchCase,
    searchRegex,
    searchScope,
  ]);

  useEffect(() => {
    if (!everythingReady || !searchDraft.trim()) return;
    searchRequestSequenceRef.current += 1;
    setSearchResponse(null);
    setSearchError(null);
    setSearchLoading(false);
    const timer = window.setTimeout(() => {
      void submitSearch();
    }, EVERYTHING_SEARCH_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [everythingReady, searchDraft, searchFileType, searchMatchCase, searchRegex, searchScope, submitSearch]);

  const chooseSearchResult = (result: FileSearchResult) => {
    if (result.driveId === selectedDriveId && scopeQuery.data) {
      void navigateToSearchResult(result, scopeQuery.data);
      return;
    }
    protect(() => {
      navigationSequenceRef.current += 1;
      searchRequestSequenceRef.current += 1;
      setSearchDraft("");
      setSearchResponse(null);
      setSearchError(null);
      setSelectedEntry(null);
      pendingSearchNavigationRef.current = result;
      initializedDriveRef.current = null;
      setSelectedDriveId(result.driveId);
    });
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      // Cached workspace pages stay mounted. Only the focused, visible pane owns
      // these shortcuts; editor and portalled dialog/menu keystrokes stay local.
      if (event.defaultPrevented || !target || !pageRef.current?.contains(target) || target.closest('[role="dialog"], [role="alertdialog"], [role="menu"], .cm-editor')) return;
      if (target?.matches("input, textarea, select") || target?.isContentEditable) return;
      if (event.ctrlKey && event.key.toLowerCase() === "k") {
        event.preventDefault();
        searchInputRef.current?.focus();
        return;
      }
      if (!selectedEntry) return;
      if (event.key === "F2") {
        event.preventDefault();
        protect(() => setRenameEntry(selectedEntry));
      } else if (event.key === "Delete") {
        event.preventDefault();
        protect(() => setDeleteEntry(selectedEntry));
      } else if (event.ctrlKey && event.key.toLowerCase() === "c") {
        event.preventDefault();
        copyEntry(selectedEntry);
      } else if (event.ctrlKey && event.key.toLowerCase() === "x") {
        event.preventDefault();
        cutEntry(selectedEntry);
      } else if (event.ctrlKey && event.key.toLowerCase() === "v" && activeDirectoryRef) {
        event.preventDefault();
        void pasteInto(activeDirectoryRef);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeDirectoryRef, pasteInto, protect, selectedEntry]);

  if (drivesQuery.isPending) {
    return <>{statusBarPortals}<div className="file-manager-state">正在加载本机磁盘…</div></>;
  }
  if (drivesQuery.isError || drivesQuery.data.length === 0) {
    return (
      <>
        {statusBarPortals}
        <div className="file-manager-state file-manager-state--error" role="alert">
          <FolderSearch2 size={30} />
          <strong>无法读取本机磁盘</strong>
          <span>{drivesQuery.isError ? fileErrorMessage(drivesQuery.error) : "未发现可用盘符"}</span>
          <button className="button button--secondary" type="button" disabled={drivesQuery.isFetching} onClick={() => void drivesQuery.refetch()}>重新读取磁盘</button>
        </div>
      </>
    );
  }

  return (
    <>
      {statusBarPortals}
      <main className="file-manager-page split-pane-page" ref={pageRef}>
      <section className="file-manager-search" aria-label="快速文件检索">
        <form className="file-manager-search__form" onSubmit={submitSearch}>
          <Search size={16} aria-hidden="true" />
          <input
            ref={searchInputRef}
            value={searchDraft}
            placeholder={everythingReady ? "Everything 文件检索（Ctrl+K）" : "等待 Everything 就绪"}
            aria-label="文件名"
            disabled={!everythingReady}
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
          <Select value={searchScope} onValueChange={setSearchScope}>
            <SelectTrigger size="sm" className="file-search-drive-select" aria-label="搜索盘符">
              <SelectValue>{searchScope === "all" ? "全部盘符" : drivesQuery.data.find((drive) => drive.id === searchScope)?.label}</SelectValue>
            </SelectTrigger>
            <SelectContent className="file-manager-scroll-surface">
              <SelectItem value="all">全部盘符</SelectItem>
              {drivesQuery.data.map((drive) => (
                <SelectItem value={drive.id} key={drive.id}>{drive.label}</SelectItem>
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
                {(Number(searchRegex) + Number(searchMatchCase) + Number(Boolean(searchFileType))) > 0 && (
                  <small>{Number(searchRegex) + Number(searchMatchCase) + Number(Boolean(searchFileType))}</small>
                )}
                <ChevronDown size={13} aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent className="file-search-filter-menu file-manager-scroll-surface" align="end" sideOffset={6}>
              <DropdownMenuCheckboxItem
                checked={searchRegex}
                onCheckedChange={(checked) => {
                  const nextRegex = checked === true;
                  setSearchRegex(nextRegex);
                  if (nextRegex) setSearchFileType(null);
                }}
                onSelect={(event) => event.preventDefault()}
              >正则表达式</DropdownMenuCheckboxItem>
              <DropdownMenuCheckboxItem
                checked={searchMatchCase}
                onCheckedChange={(checked) => setSearchMatchCase(checked === true)}
                onSelect={(event) => event.preventDefault()}
              >匹配大小写</DropdownMenuCheckboxItem>
              <DropdownMenuSeparator />
              <DropdownMenuLabel>常见文件类型</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={searchFileType ?? "all"}
                onValueChange={(value) => {
                  const nextFileType = value === "all" ? null : value as EverythingFileType;
                  setSearchFileType(nextFileType);
                  if (nextFileType) setSearchRegex(false);
                }}
              >
                <DropdownMenuRadioItem value="all">全部类型</DropdownMenuRadioItem>
                {FILE_TYPE_OPTIONS.map((option) => (
                  <DropdownMenuRadioItem key={option.value} value={option.value}>{option.label}</DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
          <button className="button button--primary file-search-submit" type="submit" disabled={!everythingReady}>搜索</button>
        </form>
      </section>

      <section className="file-manager-toolbar" aria-label="文件浏览工具栏">
        <button className="icon-button" type="button" aria-label="上一级目录" title="上一级目录" disabled={!leftQuery.data?.parent} onClick={goToParent}>
          <ChevronLeft size={16} />
        </button>
        <PathBreadcrumbs className="file-path-breadcrumbs" aria-label="当前目录路径">
          {pathBreadcrumbs(leftLocation?.displayPath ?? selectedDrive?.label ?? "").map((breadcrumb, index, breadcrumbs) => (
            <PathBreadcrumb className="file-path-breadcrumb" key={breadcrumb.path} separator={index > 0}>
              {index === 0 && selectedDriveId ? (
                <Select
                  value={selectedDriveId}
                  onValueChange={(driveId) => {
                    if (driveId === selectedDriveId) return;
                    protect(() => {
                      navigationSequenceRef.current += 1;
                      initializedDriveRef.current = null;
                      setSelectedDriveId(driveId);
                      setMiddleLocation(null);
                      setSelectedEntry(null);
                      setSelectedRefs({ left: null, middle: null });
                    });
                  }}
                >
                  <SelectTrigger
                    size="sm"
                    className="file-drive-breadcrumb"
                    aria-label="切换盘符"
                    aria-current={breadcrumbs.length === 1 ? "page" : undefined}
                  >
                    <SelectValue>{breadcrumb.label}</SelectValue>
                  </SelectTrigger>
                  <SelectContent className="file-manager-scroll-surface">
                    {drivesQuery.data.map((drive) => (
                      <SelectItem value={drive.id} key={drive.id}>{drive.label}</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              ) : (
                <button
                  type="button"
                  aria-current={index === breadcrumbs.length - 1 ? "page" : undefined}
                  onClick={() => void navigateToPath(breadcrumb.path)}
                >{breadcrumb.label}</button>
              )}
            </PathBreadcrumb>
          ))}
        </PathBreadcrumbs>
      </section>

      {!searchDraft.trim() && scopeQuery.isError ? (
        <div className="file-manager-state file-manager-state--error" role="alert"><strong>无法打开磁盘</strong><span>{fileErrorMessage(scopeQuery.error)}</span><button className="button button--secondary" type="button" disabled={scopeQuery.isFetching} onClick={() => void scopeQuery.refetch()}>重试</button></div>
      ) : (
        <ResizablePanelGroup orientation="horizontal" className="file-manager-columns">
          <ResizablePanel id="file-manager-current" defaultSize="30%" minSize="20%" maxSize="45%">
            {searchDraft.trim() ? (
              <section className="file-entry-pane file-entry-pane--search" aria-label="当前目录文件检索结果">
                <header className="file-entry-pane__header">
                  <div>
                    <strong>搜索结果</strong>
                    <span title={searchDraft.trim()}>文件检索 · {searchDraft.trim()}</span>
                  </div>
                </header>
                <FileSearchResults
                  response={searchResponse}
                  loading={searchLoading}
                  error={searchError}
                  onRetry={() => void submitSearch(undefined, searchResponse?.items.length ? nextEverythingOffset(searchResponse) : 0, Boolean(searchResponse?.items.length))}
                  onClear={() => { setSearchDraft(""); setSearchError(null); setSearchResponse(null); searchInputRef.current?.focus(); }}
                  onSelect={chooseSearchResult}
                  onLoadMore={() => {
                    if (!searchResponse || !canLoadMoreEverything(searchResponse, searchLoading)) return;
                    void submitSearch(undefined, nextEverythingOffset(searchResponse), true);
                  }}
                />
              </section>
            ) : (
              <FileEntryPane
                title="当前目录"
                entries={leftEntries}
                view={resolveFileView(viewPreference, leftEntries.length)}
                sort={leftSort}
                loading={scopeQuery.isPending || leftQuery.isPending}
                error={leftQuery.isError ? fileErrorMessage(leftQuery.error) : null}
                selectedRef={selectedRefs.left}
                clipboardAvailable={Boolean(clipboard)}
                currentDirectoryRef={leftLocation?.directoryRef ?? ""}
                onSelect={(entry) => selectEntry(entry, "left")}
                onOpen={(entry) => openEntry(entry, "left")}
                onCopy={copyEntry}
                onCut={cutEntry}
                onPaste={(ref) => void pasteInto(ref)}
                onRename={entry => protect(() => setRenameEntry(entry))}
                onDelete={entry => protect(() => setDeleteEntry(entry))}
                onReveal={(entry) => void revealEntry(entry)}
                onCreateFolder={() => leftLocation && setCreateParentRef(leftLocation.directoryRef)}
                onRefresh={() => void leftQuery.refetch()}
                onSortChange={setLeftSort}
              />
            )}
          </ResizablePanel>
          <ResizableHandle aria-label="调整当前目录宽度" />
          <ResizablePanel id="file-manager-next" defaultSize="30%" minSize="20%" maxSize="45%">
            {middleLocation ? (
              <FileEntryPane
                title="下一级目录"
                entries={middleEntries}
                view={resolveFileView(viewPreference, middleEntries.length)}
                sort={middleSort}
                loading={middleQuery.isPending}
                error={middleQuery.isError ? fileErrorMessage(middleQuery.error) : null}
                selectedRef={selectedRefs.middle}
                clipboardAvailable={Boolean(clipboard)}
                currentDirectoryRef={middleLocation.directoryRef}
                onSelect={(entry) => selectEntry(entry, "middle")}
                onOpen={(entry) => openEntry(entry, "middle")}
                onCopy={copyEntry}
                onCut={cutEntry}
                onPaste={(ref) => void pasteInto(ref)}
                onRename={entry => protect(() => setRenameEntry(entry))}
                onDelete={entry => protect(() => setDeleteEntry(entry))}
                onReveal={(entry) => void revealEntry(entry)}
                onCreateFolder={() => setCreateParentRef(middleLocation.directoryRef)}
                onRefresh={() => void middleQuery.refetch()}
                onSortChange={setMiddleSort}
              />
            ) : (
              <section className="file-entry-pane file-entry-pane--waiting">
                <FolderSearch2 size={24} aria-hidden="true" />
                <strong>选择一个文件夹</strong>
                <span>左侧单击文件夹后，这里显示下一级目录。</span>
              </section>
            )}
          </ResizablePanel>
          <ResizableHandle aria-label="调整文件预览宽度" />
          <ResizablePanel id="file-manager-preview" defaultSize="40%" minSize="30%">
            <FilePreviewPane
              entry={selectedEntry}
              onEntrySaved={(entryRef, response) => {
                setSelectedEntry((current) => current?.entryRef === entryRef
                  ? {
                      ...current,
                      modifiedAt: response.modifiedAt,
                      sizeBytes: response.sizeBytes,
                    }
                  : current);
                void refreshDirectories();
              }}
            />
          </ResizablePanel>
        </ResizablePanelGroup>
      )}

      <TextEntryDialog
        open={Boolean(renameEntry)}
        title="重命名"
        label="新名称"
        initialValue={renameEntry?.name ?? ""}
        pending={mutationPending}
        onOpenChange={(open) => { if (!open) setRenameEntry(null); }}
        onConfirm={(value) => void confirmRename(value)}
      />
      <TextEntryDialog
        open={Boolean(createParentRef)}
        title="新建文件夹"
        label="文件夹名称"
        confirmLabel="创建"
        pending={mutationPending}
        onOpenChange={(open) => { if (!open) setCreateParentRef(null); }}
        onConfirm={(value) => void confirmCreateFolder(value)}
      />
      <DeleteEntryDialog
        open={Boolean(deleteEntry)}
        entryName={deleteEntry?.name ?? ""}
        pending={mutationPending}
        onOpenChange={(open) => { if (!open) setDeleteEntry(null); }}
        onConfirm={confirmDelete}
      />
      </main>
    </>
  );
}

function useDirectoryListing(location: DirectoryLocation | null) {
  return useQuery<DirectoryListing>({
    queryKey: ["file-manager-directory", location?.directoryRef],
    queryFn: () => fileCommandData(commands.listDirectoryEntries({
      directoryRef: location!.directoryRef,
    })),
    enabled: Boolean(location),
    retry: false,
    // A directory may contain tens of thousands of entries; inactive listings must be released.
    gcTime: 0,
  });
}

function scopeLocation(scope: DirectoryScope): DirectoryLocation {
  return { directoryRef: scope.initialRef, displayPath: scope.displayPath };
}
