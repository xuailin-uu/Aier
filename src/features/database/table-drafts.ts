import type { DatabaseColumnEdit, DatabaseEditValue, DatabaseRowChange, DatabaseTableDefinition, DatabaseValue } from "../../lib/ipc/bindings";

type Original = Pick<Extract<DatabaseRowChange, { type: "update" }>, "originalKey" | "originalHash">;
export type TableRowIdentity = Original & { id: string };
export type TableRowPlacement = { anchorId: string; side: "above" | "below" };
export type TableRowDraft = { placement?: TableRowPlacement; id: string; original: Original | null; values: ReadonlyMap<string, DatabaseEditValue>; deleted: boolean };
type Draft = { schemaHash: string; rows: Map<string, TableRowDraft>; uncertain: boolean };
const encoder = new TextEncoder();
const VALUE_LIMIT = 256 * 1024;
const CHANGE_LIMIT = 1024 * 1024;
const MEMORY_LIMIT = 4 * 1024 * 1024;

export function editableValue(value: DatabaseValue): DatabaseEditValue | null {
  switch (value.type) {
    case "null": return { type: "null" };
    case "integer": case "decimal": case "float": case "temporal": return { type: "scalar", value: value.value };
    case "text": case "json": return value.truncated ? null : { type: "scalar", value: value.value };
    case "binary": return value.truncated ? null : { type: "binary", base64: value.base64 };
    case "unsupported": return null;
  }
}
export function tableRowIdentity(definition: DatabaseTableDefinition, row: DatabaseValue[]): TableRowIdentity | null {
  if (!definition.editable || row.length !== definition.columns.length + 1) return null;
  const hash = row.at(-1);
  if (hash?.type !== "text" || hash.truncated || !/^[\da-f]{64}$/i.test(hash.value)) return null;
  const originalKey: DatabaseColumnEdit[] = [];
  for (const name of definition.keyColumns) {
    const index = definition.columns.findIndex((column) => column.name === name);
    const cell = row[index];
    if (!cell) return null;
    const value = editableValue(cell);
    if (!value || value.type === "null" || value.type === "default") return null;
    originalKey.push({ column: name, value });
  }
  return { id: `row:${JSON.stringify(originalKey)}`, originalKey, originalHash: hash.value };
}
function same(left: DatabaseEditValue, right: DatabaseEditValue | null) {
  if (!right || left.type !== right.type) return false;
  if (left.type === "scalar" && right.type === "scalar") return left.value === right.value;
  if (left.type === "binary" && right.type === "binary") return left.base64 === right.base64;
  return true;
}

// Page-owned UI drafts only. Original data stays in the bounded result cache;
// each changed row retains its key/hash and modified values, never a row copy.
export class TableDrafts {
  private readonly entries = new Map<string, Draft>();
  isDirty(id: string) { const value = this.entries.get(id); return !!value && (value.rows.size > 0 || value.uncertain); }
  isUncertain(id: string) { return this.entries.get(id)?.uncertain ?? false; }
  count(id?: string) { return id === undefined ? [...this.entries.values()].reduce((size, value) => size + value.rows.size, 0) : this.entries.get(id)?.rows.size ?? 0; }
  schemaHash(id: string) { return this.entries.get(id)?.schemaHash ?? null; }
  row(id: string, rowId: string) { return this.entries.get(id)?.rows.get(rowId); }
  inserted(id: string) { return [...(this.entries.get(id)?.rows.values() ?? [])].filter((row) => row.original === null); }
  clear(id?: string) { if (id === undefined) this.entries.clear(); else this.entries.delete(id); }
  markUncertain(id: string) { const value = this.entries.get(id); if (value) this.entries.set(id, { ...value, uncertain: true }); }
  changes(id: string): DatabaseRowChange[] {
    return [...(this.entries.get(id)?.rows.values() ?? [])].map((row) => {
      const values = [...row.values].map(([column, value]) => ({ column, value }));
      return row.original === null ? { type: "insert", values } : row.deleted ? { type: "delete", ...row.original } : { type: "update", ...row.original, values };
    });
  }
  insert(id: string, definition: DatabaseTableDefinition, placement?: TableRowPlacement) {
    const rowId = `new:${crypto.randomUUID()}`;
    this.mutate(id, definition, (draft) => { draft.rows.set(rowId, { id: rowId, original: null, values: new Map(), deleted: false, ...(placement ? { placement } : {}) }); });
    return rowId;
  }
  set(id: string, definition: DatabaseTableDefinition, identity: TableRowIdentity | string, columnName: string, value: DatabaseEditValue, initial: DatabaseEditValue | null) {
    const column = definition.columns.find((item) => item.name === columnName);
    if (!column?.editable) throw new Error("该字段只读。");
    if (value.type === "binary" || (value.type === "null" && !column.nullable) || (value.type === "default" && !column.hasDefault)) throw new Error("此字段不接受所选值类型。");
    if (value.type === "scalar" && (value.value.length > VALUE_LIMIT || encoder.encode(value.value).length > VALUE_LIMIT)) throw new Error("单个编辑值最多 256 KiB。");
    this.mutate(id, definition, (draft) => {
      const rowId = typeof identity === "string" ? identity : identity.id;
      const prior = draft.rows.get(rowId);
      if (typeof identity === "string" && !prior) throw new Error("新增行已不存在。");
      if (typeof identity !== "string" && prior?.original && prior.original.originalHash !== identity.originalHash) throw new Error("原始行已刷新，请先取消旧修改后重试。");
      const values = new Map(prior?.values);
      if (typeof identity !== "string" && same(value, initial)) values.delete(columnName); else values.set(columnName, value);
      if (values.size === 0 && typeof identity !== "string" && !prior?.deleted) draft.rows.delete(rowId);
      else draft.rows.set(rowId, { ...prior, id: rowId, original: typeof identity === "string" ? null : { originalKey: identity.originalKey, originalHash: identity.originalHash }, values, deleted: prior?.deleted ?? false });
    });
  }
  reset(id: string, definition: DatabaseTableDefinition, rowId: string, column: string) {
    this.mutate(id, definition, (draft) => {
      const row = draft.rows.get(rowId); if (!row) return;
      const values = new Map(row.values); values.delete(column);
      if (values.size === 0 && row.original !== null && !row.deleted) draft.rows.delete(rowId); else draft.rows.set(rowId, { ...row, values });
    });
  }
  toggleDelete(id: string, definition: DatabaseTableDefinition, identity: TableRowIdentity | string) {
    this.mutate(id, definition, (draft) => {
      const rowId = typeof identity === "string" ? identity : identity.id;
      const prior = draft.rows.get(rowId);
      if (typeof identity === "string") { draft.rows.delete(rowId); return; }
      if (prior?.original && prior.original.originalHash !== identity.originalHash) throw new Error("目标行已变化，请取消旧修改后重试。");
      if (prior?.deleted && prior.values.size === 0) draft.rows.delete(rowId);
      else draft.rows.set(rowId, { id: rowId, original: { originalKey: identity.originalKey, originalHash: identity.originalHash }, values: prior?.values ?? new Map(), deleted: !prior?.deleted });
    });
  }
  deleteRows(id: string, definition: DatabaseTableDefinition, identities: readonly (TableRowIdentity | string)[]) {
    this.mutate(id, definition, (draft) => {
      for (const identity of identities) {
        const rowId = typeof identity === "string" ? identity : identity.id;
        const prior = draft.rows.get(rowId);
        if (typeof identity === "string") { draft.rows.delete(rowId); continue; }
        if (prior?.original && prior.original.originalHash !== identity.originalHash) throw new Error("目标行已变化，请取消旧修改后重试。");
        draft.rows.set(rowId, { id: rowId, original: { originalKey: identity.originalKey, originalHash: identity.originalHash }, values: prior?.values ?? new Map(), deleted: true });
      }
    });
  }
  private mutate(id: string, definition: DatabaseTableDefinition, change: (draft: Draft) => void) {
    if (!definition.editable) throw new Error(definition.readOnlyReason ?? "此表只读。");
    const previous = this.entries.get(id);
    if (previous?.uncertain) throw new Error("上次保存结果未确认，请先刷新核对。");
    if (previous && previous.schemaHash !== definition.schemaHash) throw new Error("表定义已变化，请先取消旧修改。");
    const next = { schemaHash: definition.schemaHash, rows: new Map(previous?.rows), uncertain: false };
    change(next); this.entries.set(id, next);
    try {
      if (this.count() > 100) throw new Error("本页面最多保留合计 100 行未保存修改。");
      const retained = [...this.entries].map(([key, entry]) => [key, { ...entry, rows: [...entry.rows.values()].map((row) => ({ ...row, values: [...row.values] })) }]);
      const json = JSON.stringify(retained);
      const objects = [...this.entries.values()].reduce((size, entry) => size + [...entry.rows.values()].reduce((count, row) => count + 512 + row.values.size * 128, 0), 0);
      if (json.length * 2 + objects > MEMORY_LIMIT) throw new Error("未保存修改达到页面 4 MiB 内存预算，请先保存或取消部分修改。");
      let encoded = 0;
      for (const [key, entry] of this.entries) {
        encoded += encoder.encode(JSON.stringify({ schemaHash: entry.schemaHash, changes: this.changes(key) })).length;
        for (const row of entry.rows.values()) if (row.deleted) encoded += encoder.encode(JSON.stringify([...row.values])).length;
      }
      if (encoded > CHANGE_LIMIT - 8192) throw new Error("未保存变更集接近 1 MiB 上限，请先保存或取消部分修改。");
      if (next.rows.size === 0) this.entries.delete(id);
    } catch (error) { if (previous) this.entries.set(id, previous); else this.entries.delete(id); throw error; }
  }
}
