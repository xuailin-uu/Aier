import { toast } from "sonner";
import { queryOptions, type QueryClient } from "@tanstack/react-query";
import { commands, type FileDrive } from "../../lib/ipc/bindings";
import { fileCommandData, fileErrorMessage, FileManagerCommandError } from "./ipc";
import { formatFileSize, type FileSortOption } from "./model";

export type Section = "home" | "favorites" | "recycle" | "computer" | "directory";
export type Favorite = { driveId: string; path: string; label: string; standard: boolean };

export const sectionTitles = {
  home: "主页",
  favorites: "收藏夹",
  recycle: "回收站",
  computer: "此电脑",
  directory: "当前目录",
} satisfies Record<Section, string>;

// Explorer may use either WSL alias. Preserve case below the distribution root.
export function folderKey(path: string) {
  const key = path.replace(/\\+$/, "").replace(/^\\\\wsl\$\\/i, "\\\\wsl.localhost\\");
  return key.startsWith("\\\\") ? key : key.toLowerCase();
}

export function favoriteLocations(drives: FileDrive[], pins: readonly string[]): Favorite[] {
  const locations: Favorite[] = [];
  const seen = new Set<string>();
  for (const pin of pins) {
    const key = folderKey(pin);
    if (seen.has(key)) continue;
    const standard = drives.find((d) => d.kind === "favorite" && folderKey(d.displayPath) === key);
    const drive =
      standard ??
      drives.find((d) => {
        if (d.kind !== "disk" && d.kind !== "wsl") return false;
        const root = folderKey(d.displayPath);
        return key === root || key.startsWith(root + "\\");
      });
    // Only a registered local volume or WSL distribution can provide a scope.
    if (!drive) continue;
    seen.add(key);
    const path = drive.kind === "wsl" ? key : pin;
    locations.push({
      driveId: drive.id,
      path,
      standard: !!standard,
      label: standard?.label ?? path.split(/[\\/]/).filter(Boolean).at(-1) ?? path,
    });
  }
  return locations;
}

export function diskSpace(drive: FileDrive) {
  if (drive.kind !== "disk") return null;
  const { freeBytes, totalBytes } = drive;
  if (freeBytes == null || totalBytes == null || totalBytes <= 0 || freeBytes < 0 || freeBytes > totalBytes) return null;
  return {
    free: formatFileSize(freeBytes),
    summary: formatFileSize(freeBytes) + " 可用，共 " + formatFileSize(totalBytes),
    used: 100 * (1 - freeBytes / totalBytes),
  };
}

export const driveScope = (driveId: string) =>
  queryOptions({
    queryKey: ["file-manager-scope", driveId],
    queryFn: () => fileCommandData(commands.openFileManagerScope({ driveId })),
    staleTime: 30_000,
    retry: false,
  });

export function directoryListing(directoryRef: string, sort: FileSortOption = "nameAsc", showHidden = false, foldersOnly = false) {
  const read = (cursor: string | null) =>
    fileCommandData(commands.listDirectoryPage({ directoryRef, sort, showHidden, foldersOnly, limit: 500, cursor }));
  return queryOptions({
    queryKey: ["file-manager-directory", directoryRef, sort, showHidden, foldersOnly] as const,
    queryFn: () => read(null),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
}

export function shouldContinue(visibleEnd: number, loaded: number, limit = 500) {
  return loaded > 0 && visibleEnd >= loaded - Math.floor(limit / 5);
}

// Every page object belongs to one query generation. An invalidation or an
// unmount must never let a late continuation repopulate the old query.
const pending = new WeakSet<object>();
export function continueDirectory(client: QueryClient, ref: string, sort: FileSortOption,
  showHidden: boolean, foldersOnly: boolean, visibleEnd: number) {
  const { queryKey } = directoryListing(ref, sort, showHidden, foldersOnly);
  const current = client.getQueryData(queryKey);
  if (!current?.nextCursor || pending.has(current) || !shouldContinue(visibleEnd, current.entries.length)) return;
  const cursor = current.nextCursor;
  pending.add(current);
  const active = () => client.getQueryData(queryKey) === current
    && !!client.getQueryCache().find({ queryKey, exact: true })?.getObserversCount();
  void fileCommandData(commands.listDirectoryPage({ directoryRef: ref, sort, showHidden, foldersOnly, cursor, limit: 500 }))
    .then(page => {
      if (!active()) return;
      client.setQueryData(queryKey, { ...page, entries: [...current.entries, ...page.entries] });
    }).catch(error => {
      if (!active()) return;
      const stale = error instanceof FileManagerCommandError && error.detail.code === "file.page_stale";
      toast.warning(fileErrorMessage(error), { action: { label: stale ? "刷新" : "重试", onClick: () => {
        if (!active()) return;
        if (stale) void client.invalidateQueries({queryKey, exact: true});
        else {
          pending.delete(current);
          continueDirectory(client, ref, sort, showHidden, foldersOnly, visibleEnd);
        }
      } } });
    });
}
