import type { CloudDocumentMeta, CloudSelectionRule } from "../../lib/ipc/bindings";

export type TreeSelectionRule = CloudSelectionRule & { name: string; ancestors: string[] };
export type TreeSelection = ReadonlyMap<string, TreeSelectionRule>;

export function selectionState(id: string, ancestors: readonly string[], rules: TreeSelection): boolean | "indeterminate" {
  const inherited = [id, ...[...ancestors].reverse()].map(key => rules.get(key)).find(rule => rule !== undefined)?.selected ?? false;
  // Descendant rules have already been normalized when their parent was toggled.
  const descendants = [...rules.values()].filter(rule => rule.ancestors.includes(id));
  if (descendants.some(rule => rule.selected !== inherited)) return "indeterminate";
  return inherited;
}

export function toggleSelection(meta: CloudDocumentMeta, ancestors: string[], rules: TreeSelection): TreeSelection {
  const selected = selectionState(meta.id, ancestors, rules) !== true;
  const next = new Map([...rules].filter(([id, rule]) => id !== meta.id && !rule.ancestors.includes(meta.id)));
  const parentSelected = [...ancestors].reverse().map(id => next.get(id)).find(rule => rule !== undefined)?.selected ?? false;
  if (selected !== parentSelected) next.set(meta.id, { id: meta.id, name: meta.name, expectedRevision: meta.revision, ancestors, selected });
  if (next.size > 200) throw new Error("最多保留 200 项选择规则，请缩小选择范围");
  return next;
}
