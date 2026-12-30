import { queryOptions, useMutation, useQueries, useQuery, type UseQueryResult } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowDown, ArrowUp, Download, Eye, FolderOpen, HardDrive, LoaderCircle, PanelLeft, RefreshCw,
  Server, Settings, SquarePen, Upload,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type DragEvent, type ReactNode } from "react";
import { toast } from "sonner";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../../components/ui/DropdownMenu";
import { PathBreadcrumb, PathBreadcrumbs } from "../../components/ui/PathBreadcrumbs";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../components/ui/Resizable";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/Table";
import { TreeExpander, TreeIcon, TreeLabel, TreeNode, TreeNodeTrigger, TreeProvider } from "../../components/ui/Tree";
import { commands, type DirectoryEntry, type DirectoryListing, type DirectoryLocation, type FileDrive } from "../../lib/ipc/bindings";
import { allowNativeDrop, finishNativeDrag, leaveNativeDrop, previewNativeDrag, takeNativeDrop } from "../../lib/native-drag";
import type { RemoteDirectories } from "./remote-directories";
import { FileTypeIcon } from "./FileTypeIcon";
import { formatFileSize, isHiddenDirectoryEntry, sortDirectoryEntries, type FileSortKey, type SortDirection } from "./file-browser-model";
import { commandData, errorMessage } from "./ipc";
import {
  defaultTransferDrive, folderLocation, transferBreadcrumbs, transferEntry, type TransferEntry, type TransferSide,
} from "./transfer-browser-model";
import "./transfer-browser.css";

type TransferBrowserProps = {
  visible?: boolean;
  directories: RemoteDirectories | undefined;
  sessionId: string | null;
  host: string;
  activeCount: number;
  revision: number;
  onOpenCenter: () => void;
  onTransfer: (entry: TransferEntry) => void;
};

const dragType = "application/x-aier-terminal-transfer";
const queryPolicy = { retry: false, gcTime: 0, staleTime: Infinity, refetchOnWindowFocus: false, refetchOnReconnect: false } as const;
const rowHeight = 32;

async function openLocation(id: string, side: TransferSide): Promise<DirectoryLocation> {
  const scope = await commandData(side === "local"
    ? commands.openFileManagerScope({ driveId: id })
    : commands.openRemoteDirectoryScope({ sessionId: id }));
  return { directoryRef: scope.initialRef, displayPath: scope.displayPath };
}

const noChanges = () => () => {};
const initialRevision = () => 0;

function useDirectory(side: TransferSide, owner: string | null, revision: number, visible: boolean, directories?: RemoteDirectories) {
  const remoteRevision = useSyncExternalStore(directories?.subscribe ?? noChanges, directories?.revision ?? initialRevision);
  const [navigation, setNavigation] = useState<{ owner: string; current: DirectoryLocation; root: DirectoryLocation }>();
  const [generation, refresh] = useState(0);
  const initial = useQuery({
    ...queryPolicy,
    queryKey: ["transfer-scope", side, owner],
    queryFn: () => openLocation(owner!, side),
    enabled: visible && !!owner,
  });
  const active = navigation?.owner === owner ? navigation : undefined;
  const current = active?.current ?? initial.data;
  const root = active?.root ?? current;
  const directory = (directoryRef: string) => queryOptions({
    ...queryPolicy,
    queryKey: ["transfer-directory", side, owner, directories ? remoteRevision : revision, generation, directoryRef],
    queryFn: () => side === "local"
      ? commandData(commands.listDirectoryEntries({ directoryRef }))
      : directories!.read(directoryRef),
    placeholderData: () => directories?.snapshot(directoryRef),
    enabled: visible && !!owner && !!directoryRef,
    staleTime: 0,
    refetchOnMount: false,
  });
  const listing = useQuery({
    ...directory(current?.directoryRef ?? ""),
    refetchOnMount: side === "remote",
    placeholderData: (data, previous) => {
      if (directories) return directories.snapshot(current?.directoryRef ?? "");
      return previous?.queryKey[2] === owner && previous.queryKey.at(-1) === current?.directoryRef
        ? data : undefined;
    },
  });

  function go(location: DirectoryLocation, resetRoot = false) {
    if (!owner) return;
    const within = root && transferBreadcrumbs(location.displayPath).some(crumb => crumb.path === root.displayPath);
    setNavigation({ owner, current: location, root: !resetRoot && within ? root : location });
  }

  const resolve = useMutation({
    mutationFn: async ({ path, drive }: { path?: string; drive?: FileDrive }) => {
      const base = drive ? await openLocation(drive.id, "local") : current;
      if (!base || !path) return { owner, location: base };
      const directoryRef = base.directoryRef;
      const location = await commandData(side === "local"
        ? commands.resolveDirectoryPath({ directoryRef, path })
        : commands.resolveRemoteDirectoryPath({ sessionId: owner!, directoryRef, path }));
      return { owner, location };
    },
    onSuccess: result => { if (result.owner === owner && result.location) go(result.location, true); },
    onError: error => toast.error(errorMessage(error)),
    retry: false,
  });

  return {
    side, current, root, directory, resolve, go,
    listing: listing.data,
    error: active ? listing.error : initial.error ?? listing.error,
    busy: initial.isFetching || listing.isFetching || resolve.isPending,
    reload: () => {
      if (!current) void initial.refetch();
      else refresh(value => value + 1);
    },
  };
}

type Pane = ReturnType<typeof useDirectory>;
type Drag = { token: string; side: TransferSide; entry: DirectoryEntry; sessionId: string | null };

export function TransferBrowser({ host, sessionId, directories, revision, activeCount, onTransfer, onOpenCenter, visible = true }: TransferBrowserProps) {
  const drag = useRef<Drag | null>(null);
  const drives = useQuery({
    ...queryPolicy,
    queryKey: ["transfer-local-drives"],
    enabled: visible,
    queryFn: async () => {
      const locations = (await commandData(commands.listFileDrives())).filter(drive => drive.kind !== "wsl");
      if (!defaultTransferDrive(locations)) throw new Error("未找到本机磁盘");
      return locations;
    },
  });
  const local = useDirectory("local", defaultTransferDrive(drives.data ?? [])?.id ?? null, revision, visible);
  const remote = useDirectory("remote", sessionId, revision, visible, directories);

  function renderPane(pane: Pane, target: Pane, title: string, extra?: ReactNode) {
    const { side } = pane;
    const isLocal = side === "local";
    const ready = visible && !!sessionId && !pane.error && !target.error && !!pane.listing && !!target.listing && !pane.busy && !target.busy;
    function submit(entry: DirectoryEntry) {
      if (!target.current || !ready) return;
      const request = transferEntry(side, entry, target.side, target.current);
      if (request) onTransfer(request);
    }
    function dragStart(event: DragEvent<HTMLElement>, entry: DirectoryEntry) {
      if (entry.isSymlink || !ready) {
        event.preventDefault();
        return;
      }
      const token = crypto.randomUUID();
      drag.current = { token, entry, side, sessionId };
      event.dataTransfer.setData(dragType, token);
      event.dataTransfer.effectAllowed = "copy";
      previewNativeDrag(event, entry.name);
    }
    function dropTarget(folder: DirectoryLocation) {
      return {
        onDragLeave: leaveNativeDrop,
        onDragOver(event: DragEvent<HTMLElement>) {
          const source = drag.current;
          if (!source || source.side === side || source.sessionId !== sessionId || !ready) return;
          if (allowNativeDrop(event, dragType, "copy")) event.stopPropagation();
        },
        onDrop(event: DragEvent<HTMLElement>) {
          if (!takeNativeDrop(event, dragType)) return;
          event.stopPropagation();
          const source = drag.current;
          drag.current = null;
          if (!source || !ready || source.sessionId !== sessionId || event.dataTransfer.getData(dragType) !== source.token) return;
          const request = transferEntry(source.side, source.entry, side, folder);
          if (request) onTransfer(request);
        },
      };
    }
    return <FilePane key={isLocal ? "local" : "ssh-" + sessionId} pane={pane} title={title}
      drives={isLocal ? drives.data ?? [] : []} connected={isLocal || !!sessionId}
      error={isLocal ? drives.error ?? pane.error : pane.error}
      reload={() => isLocal && !drives.data ? void drives.refetch() : pane.reload()}
      ready={ready} submit={submit} dropTarget={dropTarget} dragStart={dragStart}
    >{extra}</FilePane>;
  }

  return <ResizablePanelGroup className="transfer-browser" orientation="horizontal" onDragEnd={event => {
    drag.current = null;
    finishNativeDrag(event);
  }}>
    <ResizablePanel defaultSize="50%" minSize="14rem">
      {renderPane(local, remote, "本机",
        <button type="button" className="icon-button transfer-browser__center" title="传输中心" aria-label="传输中心" onClick={onOpenCenter}>
          <Settings size={16} />
          {activeCount > 0 && <span>{activeCount}</span>}
        </button>)}
    </ResizablePanel>
    <ResizableHandle aria-label="调整本机与服务器分栏宽度" />
    <ResizablePanel minSize="14rem">
      {renderPane(remote, local, host || "服务器")}
    </ResizablePanel>
  </ResizablePanelGroup>;
}

type FilePaneProps = {
  pane: Pane;
  title: string;
  drives: FileDrive[];
  connected: boolean;
  error: Error | null;
  reload: () => void;
  ready: boolean;
  submit: (entry: DirectoryEntry) => void;
  dropTarget: (folder: DirectoryLocation) => React.HTMLAttributes<HTMLElement>;
  dragStart: (event: DragEvent<HTMLElement>, entry: DirectoryEntry) => void;
  children: ReactNode;
};

function FilePane({ pane, title, connected, error, reload, ready, submit, children, ...props }: FilePaneProps) {
  const local = pane.side === "local";
  const [tree, setTree] = useState(local);
  const [hidden, setHidden] = useState(false);
  const [selectedRef, select] = useState<string>();
  const { current, listing, root, busy } = pane;
  const entries = useMemo(() => listing?.entries.filter(entry => hidden || !isHiddenDirectoryEntry(entry)) ?? [], [hidden, listing]);
  const selected = entries.find(entry => entry.entryRef === selectedRef);
  const action = local ? "上传" : "下载";
  return (
    <section className="transfer-pane" aria-label={local ? "本机" : "服务器"} {...(current && props.dropTarget(current))}>
      <header>
        <strong title={title}>{title}</strong>
        <button type="button" className="icon-button" title={`${action}所选项到对侧当前目录`} aria-label={action}
          disabled={!ready || !selected || selected.isSymlink} onClick={() => selected && submit(selected)}>
          {local ? <Upload size={16} /> : <Download size={16} />}
        </button>
        <button type="button" className="icon-button" title="显示目录树" aria-label="显示目录树" aria-pressed={tree}
          disabled={!connected} onClick={() => setTree(!tree)}><PanelLeft size={16} /></button>
        <button type="button" className="icon-button" title="刷新" aria-label="刷新" disabled={!connected || busy}
          onClick={reload}><RefreshCw size={16} className={busy ? "is-spinning" : ""} /></button>
        <button type="button" className="icon-button" title="显示隐藏文件" aria-label="显示隐藏文件" aria-pressed={hidden}
          disabled={!connected} onClick={() => setHidden(!hidden)}><Eye size={16} /></button>
        {children}
      </header>
      {connected ? <>
        <PathBar key={current?.directoryRef} pane={pane} drives={props.drives} />
        <div className="transfer-pane__body">
          {tree && root && <FolderTree key={`tree:${root.directoryRef}`} pane={pane} root={root} hidden={hidden} dropTarget={props.dropTarget} />}
          {error ? <div className="empty-panel empty-panel--fill" role="alert">
            <span>{error.message}</span><button type="button" className="button" onClick={reload}>重新读取</button>
          </div> : !listing || !current ? <div className="loading-state" role="status"><LoaderCircle className="is-spinning" size={16} />读取目录中</div>
          : <FileList key={`list:${current.directoryRef}`} entries={entries} parent={listing.parent}
            selectedRef={selectedRef} select={select} go={pane.go} local={local} ready={ready} submit={submit}
            dragStart={props.dragStart} dropTarget={props.dropTarget} />}
        </div>
      </> : <div className="empty-panel empty-panel--fill">
        <Server size={24} /><strong>未连接服务器</strong><span>请先打开或切换到 SSH 终端</span>
      </div>}
    </section>
  );
}

function revealLastCrumb(node: HTMLElement | null) {
  if (node) node.scrollLeft = node.scrollWidth;
}

function PathBar({ pane, drives }: Pick<FilePaneProps, "pane" | "drives">) {
  const { current, resolve } = pane;
  const [draft, edit] = useState<string>();
  const path = current?.displayPath ?? "";
  function navigate(value: string) {
    const drive = drives.find(item => item.kind === "disk"
      && value.slice(0, 2).toUpperCase() === item.displayPath.slice(0, 2).toUpperCase()
      && path.slice(0, 2).toUpperCase() !== item.displayPath.slice(0, 2).toUpperCase());
    resolve.mutate(drive ? { path: value, drive } : { path: value });
    edit(undefined);
  }
  return <div className="transfer-pane__path">
    {drives.length > 0 && <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button type="button" className="icon-button" disabled={resolve.isPending} title="打开本机位置" aria-label="打开本机位置"><HardDrive size={16} /></button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        {drives.map(drive => <DropdownMenuItem key={drive.id} title={drive.displayPath}
          onSelect={() => resolve.mutate({ drive })}>
          {drive.kind === "disk" ? <HardDrive size={16} /> : <FolderOpen size={16} />}{drive.label}
        </DropdownMenuItem>)}
      </DropdownMenuContent>
    </DropdownMenu>}
    {draft === undefined ? <>
      <PathBreadcrumbs aria-label="当前路径" title={path} ref={revealLastCrumb}>
        {current && transferBreadcrumbs(path).map((crumb, index) => (
          <PathBreadcrumb key={crumb.path} separator={index > 0}>
            <button type="button" title={crumb.path} aria-current={crumb.path === path ? "page" : undefined}
              disabled={resolve.isPending} onClick={() => crumb.path === path ? edit(path) : navigate(crumb.path)}>
              {crumb.label}
            </button>
          </PathBreadcrumb>
        ))}
      </PathBreadcrumbs>
      <button type="button" className="icon-button" title="编辑路径" aria-label="编辑路径" disabled={!current || resolve.isPending}
        onClick={() => edit(path)}><SquarePen size={15} /></button>
    </> : <form onSubmit={event => { event.preventDefault(); if (draft.trim()) navigate(draft); }}>
      <input aria-label="目录路径" value={draft} autoFocus onFocus={event => event.target.select()}
        onChange={event => edit(event.target.value)} onBlur={() => edit(undefined)}
        onKeyDown={event => { if (event.key === "Escape") edit(undefined); }} />
    </form>}
  </div>;
}

type TreeRow = { location: DirectoryLocation; name: string; depth: number };

function treeQueries(results: UseQueryResult<DirectoryListing>[]) {
  return results.map(({ data, error, isFetching, refetch }) => ({ data, error, isFetching, refetch }));
}

function FolderTree({ pane, root, hidden, dropTarget }: Pick<FilePaneProps, "pane" | "dropTarget"> & {
  root: DirectoryLocation; hidden: boolean;
}) {
  const current = pane.current?.directoryRef;
  const [expanded, setExpanded] = useState(() => new Set([root.directoryRef]));
  useEffect(() => {
    if (current) setExpanded(previous => previous.has(current) ? previous : new Set(previous).add(current));
  }, [current]);
  const refs = useMemo(() => [...expanded], [expanded]);
  const results = useQueries({ queries: refs.map(pane.directory), combine: treeQueries });
  const listings = useMemo(() => new Map(refs.map((ref, index) => [ref, results[index]])), [refs, results]);
  const rows = useMemo(() => {
    const visible: TreeRow[] = [];
    function visit(location: DirectoryLocation, name: string, depth: number) {
      visible.push({ location, name, depth });
      const listing = listings.get(location.directoryRef)?.data;
      if (!listing) return;
      for (const entry of listing.entries) {
        if (entry.isDirectory && !entry.isSymlink && (hidden || !isHiddenDirectoryEntry(entry))) {
          visit(folderLocation(entry), entry.name, depth + 1);
        }
      }
    }
    visit(root, transferBreadcrumbs(root.displayPath).at(-1)?.label ?? root.displayPath, 0);
    return visible;
  }, [root, listings, hidden]);

  function toggle(id: string) {
    const next = new Set(expanded);
    if (next.delete(id)) {
      const start = rows.findIndex(row => row.location.directoryRef === id);
      const parent = rows[start];
      if (parent) {
        for (let i = start + 1; i < rows.length && rows[i]!.depth > parent.depth; i++) next.delete(rows[i]!.location.directoryRef);
      }
    } else next.add(id);
    setExpanded(next);
  }
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => rowHeight,
    getItemKey: index => rows[index]!.location.directoryRef, overscan: 6,
  });
  return <div className="transfer-pane__tree" ref={scroll} aria-label="目录树">
    <TreeProvider expandedIds={expanded} onToggle={toggle} showLines={false} indent={16}
      selectedIds={pane.current ? [pane.current.directoryRef] : []} onSelectionChange={() => undefined}>
      <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
        {virtual.getVirtualItems().map(item => {
          const { location, name, depth } = rows[item.index]!;
          const id = location.directoryRef;
          const result = listings.get(id);
          const open = expanded.has(id);
          const select = () => { if (!open) toggle(id); pane.go(location); };
          return <TreeNode nodeId={id} level={depth} key={item.key} {...dropTarget(location)}
            style={{ position: "absolute", top: item.start, width: "100%" }}>
            <TreeNodeTrigger title={location.displayPath} role="button" tabIndex={0} onClick={select}
              onKeyDown={event => {
                if (event.key === "Enter") select();
                else if (event.key === " ") { event.preventDefault(); toggle(id); }
              }}>
              <TreeExpander hasChildren aria-label={open ? "折叠" : "展开"} onClick={event => {
                event.stopPropagation();
                toggle(id);
              }} />
              {result?.isFetching ? <LoaderCircle className="is-spinning" size={14} /> : <TreeIcon hasChildren />}
              <TreeLabel>{name}</TreeLabel>
              {result?.error && <button type="button" className="icon-button" title={result.error.message} aria-label="重试读取子目录"
                onClick={event => { event.stopPropagation(); void result.refetch(); }}><RefreshCw size={14} /></button>}
            </TreeNodeTrigger>
          </TreeNode>;
        })}
      </div>
    </TreeProvider>
  </div>;
}

const columns = [["name", "名称"], ["sizeBytes", "大小"], ["modifiedAt", "修改时间"]] as const;
const timestamp = new Intl.DateTimeFormat("zh-CN", {
  year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false,
});

type FileListProps = Pick<FilePaneProps, "ready" | "submit" | "dropTarget" | "dragStart"> & DirectoryListing & {
  local: boolean;
  selectedRef: string | undefined;
  select: (ref: string) => void;
  go: (location: DirectoryLocation) => void;
};

function FileList({ entries, parent, selectedRef, select, go, local, ready, submit, dropTarget, dragStart }: FileListProps) {
  const [order, sort] = useState<{ key: FileSortKey; direction: SortDirection }>({ key: "name", direction: "ascending" });
  const rows = useMemo(() => {
    const sorted = sortDirectoryEntries(entries, order.key, order.direction);
    return parent ? [null, ...sorted] : sorted;
  }, [entries, order, parent]);
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => rowHeight,
    getItemKey: index => rows[index]?.entryRef ?? "..", overscan: 8,
  });
  const visible = virtual.getVirtualItems();
  const after = virtual.getTotalSize() - (visible.at(-1)?.end ?? 0);
  return <div className="transfer-pane__list" ref={scroll}>
    <Table variant="list" aria-label={local ? "本机文件" : "服务器文件"}>
      <colgroup><col /><col /><col /></colgroup>
      <TableHeader><TableRow>
        {columns.map(([key, label]) => <TableHead key={key} aria-sort={key === order.key ? order.direction : "none"}>
          <button type="button" onClick={() => {
            sort({ key, direction: key === order.key && order.direction === "ascending" ? "descending" : "ascending" });
            virtual.scrollToOffset(0);
          }}>
            {label}{key === order.key && (order.direction === "ascending" ? <ArrowUp size={13} /> : <ArrowDown size={13} />)}
          </button>
        </TableHead>)}
      </TableRow></TableHeader>
      <TableBody>
        {!!visible[0]?.start && <TableRow aria-hidden><TableCell colSpan={3} style={{ height: visible[0].start }} /></TableRow>}
        {visible.map(item => {
          const entry = rows[item.index];
          const folder = entry ? entry.isDirectory && !entry.isSymlink ? folderLocation(entry) : null : parent;
          const name = entry?.name ?? "..";
          const date = entry?.modifiedAt ? Date.parse(entry.modifiedAt) : NaN;
          const time = Number.isNaN(date) ? "—" : timestamp.format(date);
          const canSend = !!entry && !entry.isSymlink && ready;
          return <TableRow key={item.key} tabIndex={0} draggable={canSend}
            title={entry?.isSymlink ? "不支持传输符号链接" : entry?.displayPath ?? parent?.displayPath}
            data-state={entry && entry.entryRef === selectedRef ? "selected" : undefined}
            onClick={() => select(entry?.entryRef ?? "")}
            onDoubleClick={() => { if (folder) go(folder); }}
            onKeyDown={event => {
              if (event.key === " ") {
                event.preventDefault();
                select(entry?.entryRef ?? "");
              }
              if (event.key !== "Enter" || event.repeat) return;
              if (folder && !event.ctrlKey) go(folder);
              else if (canSend) submit(entry);
            }}
            onDragStart={event => { if (canSend) dragStart(event, entry); else event.preventDefault(); }}
            {...(folder && dropTarget(folder))}>
            <TableCell><span><FileTypeIcon name={name} isDirectory={!!folder} /><span>{name}</span></span></TableCell>
            <TableCell>{entry ? entry.sizeBytes == null ? "—" : formatFileSize(entry.sizeBytes) : ""}</TableCell>
            <TableCell title={time}>{entry && time}</TableCell>
          </TableRow>;
        })}
        {after > 0 && <TableRow aria-hidden><TableCell colSpan={3} style={{ height: after }} /></TableRow>}
      </TableBody>
    </Table>
    {!entries.length && <div className="transfer-pane__empty">{local ? "拖入服务器文件以下载" : "拖入本机文件以上传"}</div>}
  </div>;
}
