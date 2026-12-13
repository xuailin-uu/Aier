import type { DirectoryEntry, FileSearchResponse } from "../../lib/ipc/bindings";

export type FileViewPreference = "auto" | "grid" | "list";
export type EffectiveFileView = "grid" | "list";
export type FileSortOption =
  | "nameAsc"
  | "nameDesc"
  | "modifiedDesc"
  | "modifiedAsc"
  | "sizeDesc"
  | "sizeAsc";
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

const names = new Intl.Collator("zh-CN", { numeric: true, sensitivity: "base" });

export function sortFileEntries(
  entries: DirectoryEntry[],
  option: FileSortOption = "nameAsc",
  folderSizes?: ReadonlyMap<string, number>,
): DirectoryEntry[] {
  return [...entries].sort((left, right) => {
    if (left.isDirectory !== right.isDirectory) return left.isDirectory ? -1 : 1;
    const nameOrder = names.compare(left.name, right.name);
    if (option === "nameAsc") return nameOrder;
    if (option === "nameDesc") return -nameOrder;

    if (option === "modifiedDesc" || option === "modifiedAsc") {
      const leftTime = left.modifiedAt ? Date.parse(left.modifiedAt) : 0;
      const rightTime = right.modifiedAt ? Date.parse(right.modifiedAt) : 0;
      const direction = option === "modifiedDesc" ? -1 : 1;
      const timeOrder = (normalizedNumber(leftTime) - normalizedNumber(rightTime)) * direction;
      return timeOrder || nameOrder;
    }

    const direction = option === "sizeDesc" ? -1 : 1;
    const leftSize = folderSizes?.get(left.entryRef) ?? left.sizeBytes;
    const rightSize = folderSizes?.get(right.entryRef) ?? right.sizeBytes;
    if ((leftSize === null) !== (rightSize === null)) return leftSize === null ? 1 : -1;
    const sizeOrder = ((leftSize ?? 0) - (rightSize ?? 0)) * direction;
    return sizeOrder || nameOrder;
  });
}

function normalizedNumber(value: number): number {
  return Number.isFinite(value) ? value : 0;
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

export function formatModifiedAt(value: string | null, now = new Date()): string {
  if (!value) return "—";
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "—";
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const day = date.toDateString();
  const relative = day === now.toDateString() ? "今天" : day === yesterday.toDateString() ? "昨天" : "";
  if (relative) return relative + " " + String(date.getHours()).padStart(2, "0") + ":" + String(date.getMinutes()).padStart(2, "0");
  const year = date.getFullYear() === now.getFullYear() ? "" : date.getFullYear() + "年";
  return year + (date.getMonth() + 1) + "月" + date.getDate() + "日";
}

export function fileTypeLabel(entry: DirectoryEntry, registered?: string | null) {
  if (entry.isSymlink) return "链接";
  if (entry.isDirectory) return "文件夹";
  const dot = entry.name.lastIndexOf(".");
  const extension = dot > 0 ? entry.name.slice(dot + 1) : "";
  return registered || (extension ? extension.toUpperCase() + " 文件" : "文件");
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

export { sandboxedHtmlDocument } from "../../lib/html-preview";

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
