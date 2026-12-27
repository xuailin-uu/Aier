import { useMemo, useState } from "react";
import { useQueries, type UseQueryResult } from "@tanstack/react-query";
import { entryStamp } from "./handoff";
import type { DirectoryEntry, DirectoryPage, ExplorerHandoff } from "../../lib/ipc/bindings";
import { useFolderSizes } from "./file-details";
import { fileErrorMessage } from "./ipc";
import { directoryListing } from "./locations";
import { sortFileEntries, type FileSortOption } from "./model";

export const MAX_OPEN_FOLDERS = 32;
type Row = { depth: number; parent: string } & (
  | { entry: DirectoryEntry; open: boolean; hiddenParent: boolean }
  | { message: string; failed: boolean }
);

function combineListings(results: UseQueryResult<DirectoryPage>[]) {
  return results.map((query) => ({
    entries: query.data?.entries,
    loading: query.isPending || !!query.data?.nextCursor,
    error: query.isError ? fileErrorMessage(query.error) : null,
  }));
}

export function useDirectoryRows(
  entries: DirectoryEntry[],
  tree: boolean,
  showHidden: boolean,
  sort: FileSortOption,
  revision: number,
  active: boolean,
  position: ExplorerHandoff,
) {
  const [expanded, setExpanded] = useState(() => tree ? position.expanded.map(item => item.entryRef) : []);
  const children = useQueries({
    queries: tree && active ? expanded.map(ref => directoryListing(ref, sort, showHidden)) : [],
    combine: combineListings,
  });
  const branches = useMemo(() => {
    const branches = new Map<string, ReturnType<typeof combineListings>[number]>();
    for (const [index, result] of children.entries()) {
      const ref = expanded[index];
      if (ref) branches.set(ref, { ...result, entries: result.entries?.filter((child) => showHidden || !child.isHidden) });
    }
    return branches;
  }, [children, expanded, showHidden]);

  const folders = useMemo(() => {
    const refs: string[] = [];
    const collect = (items: DirectoryEntry[]) => {
      for (const item of items) {
        if (!item.isDirectory || item.isSymlink) continue;
        refs.push(item.entryRef);
        const children = branches.get(item.entryRef)?.entries;
        if (children) collect(children);
      }
    };
    if (active) collect(entries);
    return refs;
  }, [entries, branches, active]);
  const { sizes, visible } = useFolderSizes(folders, revision);
  const sortingBySize = sort === "sizeAsc" || sort === "sizeDesc";
  const sortSizes = sortingBySize ? sizes : null;
  const rows = useMemo(() => {
    const bytes = new Map<string, number>();
    sortSizes?.forEach((result, ref) => {
      if (result.bytes !== null) bytes.set(ref, result.bytes);
    });
    const rows: Row[] = [];
    const append = (items: DirectoryEntry[], depth: number, parent: string, hiddenParent = false) => {
      for (const entry of sortFileEntries(items, sort, bytes)) {
        const branch = branches.get(entry.entryRef);
        rows.push({ entry, depth, parent, open: !!branch, hiddenParent });
        if (!branch) continue;
        if (branch.entries?.length && !branch.error)
          append(branch.entries, depth + 1, entry.entryRef, hiddenParent || entry.isHidden);
        else
          rows.push({
            depth: depth + 1,
            parent: entry.entryRef,
            failed: !!branch.error,
            message: branch.error ?? (branch.entries ? "此目录为空" : "正在读取…"),
          });
      }
    };
    append(entries, 0, "");
    return rows;
  }, [branches, entries, sort, sortSizes]);

  const toggle = (
    index: number,
    selected: string | null,
    onSelect: (entry: DirectoryEntry, hidden: boolean) => boolean | void,
  ) => {
    const row = rows[index];
    if (!row || !("entry" in row) || !row.entry.isDirectory || row.entry.isSymlink) return;
    const ref = row.entry.entryRef;
    if (!row.open) {
      if (expanded.length < MAX_OPEN_FOLDERS) {
        position.expanded = [...position.expanded, entryStamp(row.entry)];
        setExpanded([...expanded, ref]);
      }
      return;
    }
    const closed = new Set([ref]);
    for (let next = index + 1; next < rows.length; next++) {
      const other = rows[next];
      if (!other || other.depth <= row.depth) break;
      if ("entry" in other) closed.add(other.entry.entryRef);
    }
    if (selected && closed.has(selected) && onSelect(row.entry, row.hiddenParent) === false) return;
    position.expanded = position.expanded.filter(item => !closed.has(item.entryRef));
    setExpanded(expanded.filter((id) => !closed.has(id)));
  };
  return { rows, sizes, visible, toggle, partial: children.some(child => child.loading), atLimit: expanded.length >= MAX_OPEN_FOLDERS };
}
