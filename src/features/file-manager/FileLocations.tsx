import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient, useQueries, useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Collapsible, Progress } from "radix-ui";
import {
  ChevronDown,
  ChevronRight,
  CircleArrowDown,
  FileText,
  Folder,
  HardDrive,
  House,
  Image,
  Monitor,
  MonitorSmartphone,
  Pin,
  PinOff,
  RotateCw,
  SquarePlay,
  SquareTerminal,
  Trash2,
  UserRound,
} from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "../../components/ui";
import type { DirectoryEntry, FileDrive } from "../../lib/ipc/bindings";
import { fileErrorMessage } from "./ipc";
import { continueDirectory, directoryListing, diskSpace, driveScope, type Favorite, type Section } from "./locations";

type Navigation = {
  drives: FileDrive[];
  favorites: Favorite[];
  showHidden: boolean;
  favoriteStatus?: string | undefined;
  section: Section;
  currentPath: string | undefined;
  onSection: (section: Exclude<Section, "directory">) => void;
  onOpen: (driveId: string, path?: string) => void;
  onRemove: (path: string) => void;
};

const favoriteIcons = {
  desktop: Monitor,
  downloads: CircleArrowDown,
  documents: FileText,
  pictures: Image,
  videos: SquarePlay,
};

function Favorites({ favorites, favoriteStatus, currentPath, onOpen, onRemove }: Navigation) {
  return (
    <div className="fm-favorites">
      {favoriteStatus && (
        <span className="fm-favorite-status" role="status">
          {favoriteStatus}
        </span>
      )}
      {favorites.map((favorite) => {
        const kind = favorite.standard ? favorite.driveId : "folder";
        const Icon = Object.hasOwn(favoriteIcons, kind) ? favoriteIcons[kind as keyof typeof favoriteIcons] : Folder;
        const button = (
          <button
            className="fm-favorite split-pane-list-item"
            key={favorite.path}
            type="button"
            data-icon={kind}
            title={favorite.path}
            aria-current={currentPath === favorite.path ? "page" : undefined}
            onClick={() => onOpen(favorite.driveId, favorite.standard ? undefined : favorite.path)}
          >
            <Icon aria-hidden="true" />
            <span>{favorite.label}</span>
          </button>
        );
        return (
          <ContextMenu key={favorite.path}>
            <ContextMenuTrigger asChild>{button}</ContextMenuTrigger>
            <ContextMenuContent className="file-manager-scroll-surface">
              <ContextMenuItem onSelect={() => onRemove(favorite.path)}>
                <PinOff size={14} />
                取消收藏
              </ContextMenuItem>
            </ContextMenuContent>
          </ContextMenu>
        );
      })}
    </div>
  );
}

function LocationLabel({ drive }: { drive: FileDrive }) {
  const Icon = drive.kind === "profile" ? UserRound : drive.kind === "wsl" ? SquareTerminal : HardDrive;
  const space = diskSpace(drive);
  return (
    <>
      <Icon className="fm-location-icon" data-kind={drive.kind} aria-hidden="true" />
      <span className="fm-location-label">
        <span className="fm-location-title">
          <span>{drive.label}</span>
          {space && <small>{space.free}</small>}
        </span>
        {space && (
          <Progress.Root className="fm-space" aria-label={drive.label + " 已用空间"} value={Math.round(space.used)}>
            <Progress.Indicator style={{ width: space.used + "%" }} />
          </Progress.Root>
        )}
        <span className="fm-location-detail">
          {space?.summary ??
            (drive.kind === "wsl"
              ? "WSL · " + drive.displayPath
              : drive.kind === "disk"
                ? "容量暂不可用"
                : drive.displayPath)}
        </span>
      </span>
    </>
  );
}

export function FileLocationOverview(props: Navigation) {
  const { drives, section, onOpen } = props;
  const user = drives.find((d) => d.kind === "profile");
  return (
    <div className="fm-overview">
      {section !== "computer" && (
        <section aria-label="收藏夹">
          <h2>收藏夹</h2>
          <Favorites {...props} />
          {!props.favoriteStatus && !props.favorites.length && <p>右键点击文件夹即可添加收藏。</p>}
        </section>
      )}
      {section === "computer" && user && (
        <section aria-label="用户文件夹">
          <h2>用户文件夹</h2>
          <div className="fm-drives">
            <button className="fm-drive" title={user.displayPath} onClick={() => onOpen(user.id)}>
              <LocationLabel drive={user} />
            </button>
          </div>
        </section>
      )}
      {section !== "favorites" && (
        <section aria-label="驱动器">
          <h2>驱动器</h2>
          <div className="fm-drives">
            {drives
              .filter((d) => d.kind === "disk" || d.kind === "wsl")
              .map((drive) => (
                <button className="fm-drive" key={drive.id} title={drive.displayPath} onClick={() => onOpen(drive.id)}>
                  <LocationLabel drive={drive} />
                </button>
              ))}
          </div>
        </section>
      )}
    </div>
  );
}

type BranchProps = Pick<Navigation, "currentPath" | "onOpen" | "showHidden"> & { drive: FileDrive };
type TreeRow = { depth: number; entry: DirectoryEntry; ref:string; ordinal:number } | { depth: number; message: string; retry?: () => void };

function FolderTree(props: BranchProps) {
  const { drive } = props;
  const scope = useQuery(driveScope(drive.id));
  const [expanded, setExpanded] = useState<string[]>([]);
  const root = scope.data?.initialRef;
  const refs = root ? [root, ...expanded] : [];
  const queries = useQueries({
    queries: refs.map((ref) => ({
      ...directoryListing(ref, "nameAsc", props.showHidden, true),
      select: props.showHidden ? allFolders : folderEntries,
    })),
  });
  const rows: TreeRow[] = [];
  const append = (ref: string, depth: number) => {
    const listing = queries[refs.indexOf(ref)];
    if (!listing) return;
    if (listing.isError) rows.push({ depth, message: fileErrorMessage(listing.error), retry: () => void listing.refetch() });
    else if (listing.isPending) rows.push({ depth, message: "正在读取…" });
    else if (!listing.data.length) rows.push({ depth, message: "没有子文件夹" });
    else
      for (const [i, entry] of listing.data.entries()) {
        rows.push({ entry, depth, ref, ordinal:i+1 });
        if (expanded.includes(entry.entryRef)) append(entry.entryRef, depth + 1);
      }
  };
  if (scope.isError) rows.push({ depth: 1, message: fileErrorMessage(scope.error), retry: () => void scope.refetch() });
  else if (root) append(root, 1);
  else rows.push({ depth: 1, message: "正在读取…" });

  const toggle = (entry: DirectoryEntry, index: number) => {
    if (!expanded.includes(entry.entryRef)) {
      setExpanded([...expanded, entry.entryRef]);
      return;
    }
    const closed = new Set([entry.entryRef]);
    const depth = rows[index]?.depth ?? 0;
    for (let next = index + 1; next < rows.length; next++) {
      const child = rows[next];
      if (!child || child.depth <= depth) break;
      if ("entry" in child) closed.add(child.entry.entryRef);
    }
    setExpanded(expanded.filter((id) => !closed.has(id)));
  };
  return <VirtualFolders {...props} rows={rows} expanded={expanded} toggle={toggle} />;
}

// Keep scroll updates local so they never rebuild the flattened directory tree.
function VirtualFolders({
  drive,
  showHidden,
  currentPath,
  onOpen,
  rows,
  expanded,
  toggle,
}: BranchProps & {
  rows: TreeRow[];
  expanded: string[];
  toggle: (entry: DirectoryEntry, index: number) => void;
}) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroll.current,
    estimateSize: () => 36,
    overscan: 6,
  });
  const client = useQueryClient();
  const start = virtual.range?.startIndex ?? 0;
  const end = virtual.range?.endIndex ?? -1;
  useEffect(() => {
    for (let i = start; i <= end; i++) {
      const row = rows[i];
      if (row && "entry" in row) continueDirectory(client, row.ref, "nameAsc", showHidden, true, row.ordinal);
    }
  }, [client, start, end, rows, showHidden]);
  return (
    <div className="fm-tree" ref={scroll} aria-label={drive.label + " 子文件夹"}>
      <div style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map((item) => {
          const row = rows[item.index];
          if (!row) return null;
          const entry = "entry" in row ? row.entry : null;
          const open = entry && expanded.includes(entry.entryRef);
          return (
            <div
              key={entry?.entryRef ?? item.key}
              className="fm-tree-slot"
              style={{
                transform: "translateY(" + item.start + "px)",
                paddingInlineStart: "calc(var(--feature-sidebar-tree-indent) * " + Math.min(row.depth, 5) + ")",
              }}
            >
              {"message" in row ? (
                <div className="fm-tree-message" title={row.message}>
                  <span>{row.message}</span>
                  {row.retry && (
                    <button className="icon-button" title="重试" aria-label="重试" onClick={row.retry}>
                      <RotateCw size={14} />
                    </button>
                  )}
                </div>
              ) : (
                entry && (
                  <div
                    className="fm-branch split-pane-list-item"
                    data-state={entry.displayPath === currentPath ? "selected" : undefined}
                  >
                    <button
                      className="fm-expand split-pane-list-action"
                      aria-label={(open ? "收起" : "展开") + entry.name}
                      aria-expanded={!!open}
                      disabled={!open && expanded.length >= 16}
                      title={!open && expanded.length >= 16 ? "请先收起其他目录，或直接点击名称打开" : undefined}
                      onClick={() => toggle(entry, item.index)}
                    >
                      {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                    </button>
                    <button
                      className="fm-open split-pane-list-action"
                      title={entry.displayPath}
                      onClick={() => onOpen(drive.id, entry.displayPath)}
                    >
                      <Folder size={17} />
                      <span>{entry.name}</span>
                    </button>
                  </div>
                )
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function allFolders(listing: { entries: DirectoryEntry[] }) {
  return listing.entries.filter((entry) => entry.isDirectory && !entry.isSymlink);
}

function folderEntries(listing: { entries: DirectoryEntry[] }) {
  return listing.entries.filter((entry) => entry.isDirectory && !entry.isSymlink && !entry.isHidden);
}

function DriveBranch(props: BranchProps) {
  const { drive, currentPath, onOpen } = props;
  const [expanded, setExpanded] = useState(false);
  return (
    <Collapsible.Root open={expanded} onOpenChange={setExpanded}>
      <div
        className="fm-branch split-pane-list-item"
        data-state={currentPath === drive.displayPath ? "selected" : undefined}
      >
        <Collapsible.Trigger
          className="fm-expand split-pane-list-action"
          aria-label={(expanded ? "收起" : "展开") + drive.label}
        >
          {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        </Collapsible.Trigger>
        <button
          className="fm-open split-pane-list-action"
          title={[drive.displayPath, diskSpace(drive)?.summary].filter(Boolean).join(" · ")}
          onClick={() => onOpen(drive.id)}
        >
          <LocationLabel drive={drive} />
        </button>
      </div>
      <Collapsible.Content>{expanded && <FolderTree {...props} />}</Collapsible.Content>
    </Collapsible.Root>
  );
}

export function FileSidebar(props: Navigation & { children?: ReactNode }) {
  const { section, drives, currentPath, onSection, onOpen } = props;
  const roots = useMemo(
    () => [...drives.filter((d) => d.kind === "profile"), ...drives.filter((d) => d.kind === "disk" || d.kind === "wsl")],
    [drives],
  );
  return (
    <nav className="fm-sidebar" aria-label="文件管理导航">
      <button
        className="feature-sidebar-menu split-pane-list-item"
        aria-current={section === "home" ? "page" : undefined}
        onClick={() => onSection("home")}
      >
        <House />
        主页
      </button>
      <Collapsible.Root defaultOpen>
        <div className="fm-branch split-pane-list-item" data-state={section === "favorites" ? "selected" : undefined}>
          <button className="fm-open feature-sidebar-menu split-pane-list-action" onClick={() => onSection("favorites")}>
            <Pin />
            收藏夹
          </button>
          <Collapsible.Trigger className="fm-expand split-pane-list-action" aria-label="展开或收起收藏夹">
            <ChevronDown size={14} />
          </Collapsible.Trigger>
        </div>
        <Collapsible.Content>
          <Favorites {...props} />
        </Collapsible.Content>
      </Collapsible.Root>
      <button
        className="feature-sidebar-menu split-pane-list-item"
        aria-current={section === "recycle" ? "page" : undefined}
        onClick={() => onSection("recycle")}
      >
        <Trash2 />
        回收站
      </button>
      <div className="fm-divider" />
      <button
        className="feature-sidebar-menu split-pane-list-item"
        aria-current={section === "computer" ? "page" : undefined}
        onClick={() => onSection("computer")}
      >
        <MonitorSmartphone />
        此电脑
      </button>
      {roots.map((drive) => (
        <DriveBranch showHidden={props.showHidden} key={drive.id} drive={drive} currentPath={currentPath} onOpen={onOpen} />
      ))}
      {props.children}
    </nav>
  );
}
