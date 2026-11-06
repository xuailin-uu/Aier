import type { EnvironmentSource, EnvironmentVariableRow, EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { splitPathEntries } from "./model";

export type PathEntry = { id: string; value: string };
export type PathDraft = { source: EnvironmentSource; original: EnvironmentVariableRow | null; initial: string[]; entries: PathEntry[] };
export const pathSourceKey = (source: Pick<EnvironmentSource, "scope" | "distribution">) => `${source.scope}:${source.distribution ?? "windows"}`;
export const pathDraftDirty = (draft: PathDraft) => draft.entries.length !== draft.initial.length || draft.entries.some((entry, index) => entry.value !== draft.initial[index]);

// Refresh clean sources only. A dirty source keeps its original optimistic-lock value.
export function reconcilePathDrafts(snapshot: EnvironmentVariableSnapshot, previous: PathDraft[]): PathDraft[] {
  return snapshot.sources.filter(source => source.scope === "windowsUser" || source.scope === "windowsSystem").map(source => {
    const current = previous.find(draft => pathSourceKey(draft.source) === pathSourceKey(source));
    if (current && pathDraftDirty(current)) return current;
    const original = snapshot.rows.find(row => row.isPath && pathSourceKey(row) === pathSourceKey(source)) ?? null;
    if (current && current.original?.value === original?.value && current.source.editable === source.editable && current.source.state === source.state) return current;
    const initial = splitPathEntries(original?.value ?? "", source.scope);
    return { source, original, initial, entries: initial.map(value => ({ id: crypto.randomUUID(), value })) };
  });
}

export function reorderPathEntries(entries: PathEntry[], activeId: string, overId: string): PathEntry[] {
  const from = entries.findIndex(entry => entry.id === activeId);
  const to = entries.findIndex(entry => entry.id === overId);
  if (from < 0 || to < 0 || from === to) return entries;
  const next = [...entries];
  const [entry] = next.splice(from, 1);
  if (entry) next.splice(to, 0, entry);
  return next;
}
