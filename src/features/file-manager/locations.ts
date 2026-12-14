import { queryOptions } from "@tanstack/react-query";
import { commands, type FileDrive } from "../../lib/ipc/bindings";
import { fileCommandData } from "./ipc";
import { formatFileSize } from "./model";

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

export const directoryListing = (directoryRef: string) =>
  queryOptions({
    queryKey: ["file-manager-directory", directoryRef],
    queryFn: () => fileCommandData(commands.listDirectoryEntries({ directoryRef })),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
