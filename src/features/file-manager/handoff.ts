import { commands, type DirectoryEntry, type ExplorerEntryHandoff, type ExplorerHandoff } from "../../lib/ipc/bindings";
import { fileCommandData } from "./ipc";

export const explorerPath = "/files/explorer";

export function entryStamp(entry: DirectoryEntry): ExplorerEntryHandoff {
  const { entryRef, modifiedAt, createdAt, sizeBytes, isDirectory } = entry;
  return { entryRef, modifiedAt, createdAt: createdAt ?? null, sizeBytes, isDirectory };
}

export function emptyExplorerPosition(): ExplorerHandoff {
  return {
    section: "home", hiddenParent: false, tree: false, showHidden: false, showNext: true, selectedDriveId: null,
    location: null, viewPreference: "auto", sort: "nameAsc", offset: 0, nextOffset: 0, expanded: [],
    searchOpen: false, searchScope: "all", searchDraft: "", searchRegex: false, searchMatchCase: false,
    searchFileType: null, selection: null, clipboard: null, selected: null, column: null,
    searchFolder: null, editor: null, recycle: null,
  };
}

export function needsResolution(value: ExplorerHandoff) {
  return !!(value.selected || value.selection || value.clipboard || value.searchFolder || value.column || value.expanded.length);
}

// Resolve each independent selection atomically. A changed clipboard item
// invalidates the entire transfer and cannot shrink a pending move silently.
export async function resolveExplorer(value: ExplorerHandoff) {
  const errors: unknown[] = [];
  async function resolve(entries: ExplorerEntryHandoff[]) {
    if (!entries.length) return [];
    try {
      return await fileCommandData(commands.resolveViewEntries(entries));
    } catch (error) {
      errors.push(error);
      return [];
    }
  }
  const one = async (item: ExplorerEntryHandoff | null) => item ? (await resolve([item]))[0] ?? null : null;
  const [column, selected, searchFolder, expanded, clips, entries] = await Promise.all([
    one(value.column), one(value.selected), one(value.searchFolder), resolve(value.expanded),
    resolve(value.clipboard?.entries ?? []), resolve(value.selection?.entries ?? []),
  ]);
  const mode = value.clipboard?.mode;
  const clipboard = clips.length && (mode === "copy" || mode === "cut") ? { mode: mode as "copy" | "cut", entries: clips } : null;
  const selection = entries.length && value.selection ? { ...value.selection, entries } : null;
  return { column, selected, searchFolder, expanded, clipboard, selection, errors };
}
