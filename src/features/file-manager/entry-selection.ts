import type { DirectoryEntry } from "../../lib/ipc/bindings";

export type Selection = { entries: DirectoryEntry[]; anchor: string | null };
export type EntryRow = { entry: DirectoryEntry } | { message: string };

export function rangeSelection(
  rows: EntryRow[],
  current: Selection,
  targetIndex: number,
  range: boolean,
  additive: boolean,
): Selection {
  const row = rows[targetIndex];
  if (!row || !("entry" in row)) return current;
  const ref = row.entry.entryRef;
  const start = range ? rows.findIndex((item) => "entry" in item && item.entry.entryRef === current.anchor) : -1;
  const selected = new Set(additive ? current.entries.map((item) => item.entryRef) : []);
  if (start >= 0) {
    for (let i = Math.min(start, targetIndex); i <= Math.max(start, targetIndex); i++) {
      const item = rows[i];
      if (item && "entry" in item) selected.add(item.entry.entryRef);
    }
  } else if (selected.has(ref) && !range) selected.delete(ref);
  else selected.add(ref);
  return {
    entries: rows.flatMap((item) => ("entry" in item && selected.has(item.entry.entryRef) ? [item.entry] : [])),
    anchor: start >= 0 ? current.anchor : ref,
  };
}

// A tree may include both a directory and its descendants. Filesystem operations
// should visit each selected subtree only once, including on case-sensitive WSL.
export function operationRoots(entries: DirectoryEntry[]) {
  const parents = new Set(entries.filter((item) => item.isDirectory).map((item) => item.displayPath));
  return entries.filter(({ displayPath }) => {
    for (let pos = displayPath.lastIndexOf("\\"); pos > 0; pos = displayPath.lastIndexOf("\\", pos - 1)) {
      if (parents.has(displayPath.slice(0, pos))) return false;
    }
    return true;
  });
}

export function slashPath(path: string) {
  return path.replaceAll("\\", "/").replace(/^\/\/(?:wsl\.localhost|wsl\$)\/[^/]+/i, "") || "/";
}

export function copyPathLevels(path: string) {
  const linux = path.startsWith("/") && !path.startsWith("//");
  const normalized = path.replaceAll("\\", "/");
  const wsl = /^\/\/(?:wsl\.localhost|wsl\$)\/[^/]+/i.exec(normalized);
  const slash = slashPath(path);
  const root = slash.match(/^(?:[a-zA-Z]:\/|\/\/[^/]+\/[^/]+\/?|\/)/)?.[0] ?? "";
  const levels = [root];
  let value = root;
  for (const part of slash.slice(root.length).split("/").filter(Boolean)) {
    value += (value && !value.endsWith("/") ? "/" : "") + part;
    levels.push(value);
  }
  const paths = levels.reverse().filter(Boolean);
  if (linux) return paths;
  const native = paths.map((part) => (wsl ? wsl[0] + (part === "/" ? "" : part) : part).replaceAll("/", "\\"));
  return [...new Set([path, ...native, ...paths])];
}
