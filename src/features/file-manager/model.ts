import type { DirectoryEntry, FileSearchResponse } from "../../lib/ipc/bindings";

export type FileViewPreference = "auto" | "grid" | "list";
export type EffectiveFileView = "grid" | "list";
export type PathBreadcrumb = { label: string; path: string };

export const LARGE_ICON_ENTRY_LIMIT = 12;
export const FORCED_GRID_ENTRY_LIMIT = 200;
export const EVERYTHING_SEARCH_DEBOUNCE_MS = 150;
export const MAX_EVERYTHING_RESULT_ITEMS = 10_240;

export function resolveFileView(
  preference: FileViewPreference,
  entryCount: number,
): EffectiveFileView {
  if (preference === "list") return "list";
  if (preference === "grid") {
    return entryCount <= FORCED_GRID_ENTRY_LIMIT ? "grid" : "list";
  }
  return entryCount <= LARGE_ICON_ENTRY_LIMIT ? "grid" : "list";
}

export function sortFileEntries(entries: DirectoryEntry[]): DirectoryEntry[] {
  return [...entries].sort((left, right) => {
    if (left.isDirectory !== right.isDirectory) return left.isDirectory ? -1 : 1;
    return left.name.localeCompare(right.name, "zh-CN", {
      numeric: true,
      sensitivity: "base",
    });
  });
}

export function fileExtension(name: string): string {
  const index = name.lastIndexOf(".");
  return index > 0 ? name.slice(index + 1).toLowerCase() : "";
}

export function formatFileSize(sizeBytes: number | null): string {
  if (sizeBytes === null) return "—";
  if (sizeBytes < 1_024) return `${sizeBytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = sizeBytes / 1_024;
  let unit = units[0];
  for (let index = 1; index < units.length && value >= 1_024; index += 1) {
    value /= 1_024;
    unit = units[index];
  }
  return `${value >= 10 ? value.toFixed(0) : value.toFixed(1)} ${unit}`;
}

export function formatModifiedAt(value: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.valueOf())) return "—";
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function pathBreadcrumbs(displayPath: string): PathBreadcrumb[] {
  const normalized = displayPath.trim().replaceAll("/", "\\");
  if (!normalized) return [];

  const driveMatch = /^([a-zA-Z]:)(?:\\|$)/.exec(normalized);
  if (driveMatch) {
    const drive = driveMatch[1];
    if (!drive) return [];
    const breadcrumbs: PathBreadcrumb[] = [{ label: drive, path: `${drive}\\` }];
    let currentPath = `${drive}\\`;
    for (const segment of normalized.slice(driveMatch[0].length).split("\\").filter(Boolean)) {
      currentPath = `${currentPath}${currentPath.endsWith("\\") ? "" : "\\"}${segment}`;
      breadcrumbs.push({ label: segment, path: currentPath });
    }
    return breadcrumbs;
  }

  if (normalized.startsWith("\\\\")) {
    const segments = normalized.slice(2).split("\\").filter(Boolean);
    if (segments.length < 2) return [{ label: normalized, path: normalized }];
    let currentPath = `\\\\${segments[0]}\\${segments[1]}`;
    const breadcrumbs: PathBreadcrumb[] = [{ label: currentPath, path: currentPath }];
    for (const segment of segments.slice(2)) {
      currentPath = `${currentPath}\\${segment}`;
      breadcrumbs.push({ label: segment, path: currentPath });
    }
    return breadcrumbs;
  }

  return [{ label: normalized, path: normalized }];
}

export function acceptsEverythingResponse(
  responseSequence: number,
  currentSequence: number,
): boolean {
  return responseSequence === currentSequence;
}

export function nextEverythingOffset(response: FileSearchResponse): number {
  return response.offset + response.items.length;
}

export function canLoadMoreEverything(response: FileSearchResponse, loading: boolean): boolean {
  return !loading && response.hasMore && response.items.length < MAX_EVERYTHING_RESULT_ITEMS;
}
