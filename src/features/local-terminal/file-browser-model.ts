import type { DirectoryEntry, FileProviderKind } from "../../lib/ipc/bindings";

export type FileSortKey = "name" | "modifiedAt" | "sizeBytes";
export type SortDirection = "ascending" | "descending";

export function sortDirectoryEntries(
  entries: DirectoryEntry[],
  key: FileSortKey,
  direction: SortDirection,
): DirectoryEntry[] {
  const factor = direction === "ascending" ? 1 : -1;
  return entries.slice().sort((left, right) => {
    const directoryOrder = Number(right.isDirectory) - Number(left.isDirectory);
    if (directoryOrder !== 0) return directoryOrder;
    let result: number;
    switch (key) {
      case "name":
        result = left.name.localeCompare(right.name, undefined, {
          numeric: true,
          sensitivity: "base",
        });
        break;
      case "modifiedAt":
        result = (left.modifiedAt ?? "").localeCompare(right.modifiedAt ?? "");
        break;
      case "sizeBytes":
        result = (left.sizeBytes ?? 0) - (right.sizeBytes ?? 0);
        break;
    }
    return result === 0
      ? left.name.localeCompare(right.name, undefined, { numeric: true, sensitivity: "base" })
      : result * factor;
  });
}

export function summarizeDirectory(entries: DirectoryEntry[]) {
  return entries.reduce(
    (summary, entry) => {
      if (entry.isDirectory) summary.directoryCount += 1;
      else {
        summary.fileCount += 1;
        summary.totalBytes += Math.max(0, entry.sizeBytes ?? 0);
      }
      return summary;
    },
    { fileCount: 0, directoryCount: 0, totalBytes: 0 },
  );
}

export function isHiddenDirectoryEntry(entry: DirectoryEntry): boolean {
  return entry.isHidden || entry.name.startsWith(".");
}

export function formatUnixPermissions(entry: DirectoryEntry): string {
  if (entry.permissions === null) return "—";
  const permissions = entry.permissions;
  const type = entry.isSymlink ? "l" : entry.isDirectory ? "d" : "-";
  const triplet = (
    read: number,
    write: number,
    execute: number,
    special: number,
    specialExecute: string,
    specialNoExecute: string,
  ) => `${permissions & read ? "r" : "-"}${permissions & write ? "w" : "-"}${
    permissions & special
      ? permissions & execute ? specialExecute : specialNoExecute
      : permissions & execute ? "x" : "-"
  }`;
  return `${type}${triplet(0o400, 0o200, 0o100, 0o4000, "s", "S")}${
    triplet(0o040, 0o020, 0o010, 0o2000, "s", "S")
  }${triplet(0o004, 0o002, 0o001, 0o1000, "t", "T")}`;
}

export function formatUserGroup(entry: DirectoryEntry): string {
  if (entry.userId === null && entry.groupId === null) return "—";
  return `${entry.userId ?? "—"}:${entry.groupId ?? "—"}`;
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return bytes === 0 ? "0B" : "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** index;
  const digits = index === 0 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits).replace(/\.0+$/, "")}${units[index]}`;
}

export function displayBrowserPath(path: string, provider: FileProviderKind): string {
  if (provider !== "wsl") return path;
  const normalized = path.replace(/\\/g, "/");
  const lower = normalized.toLocaleLowerCase();
  if (!lower.startsWith("//wsl.localhost/") && !lower.startsWith("//wsl$/")) return path;
  const parts = normalized.split("/").filter(Boolean);
  return `/${parts.slice(2).join("/")}`;
}
