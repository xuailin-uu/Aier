import { useEffect, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Columns3, Plus, RefreshCw, Save, Trash2, Undo2 } from "lucide-react";
import { toast } from "sonner";
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import type { DatabaseEditValue, DatabaseTableColumn, DatabaseValue } from "../../lib/ipc/bindings";
import { editableValue, TableDrafts, tableRowIdentity, type TableRowIdentity } from "./table-drafts";
import { databaseValueText, type CellPreview, type QueryResult } from "./query-results";

type Cell = { identity: TableRowIdentity | string | null; column: DatabaseTableColumn; initial: DatabaseEditValue | null; value: string; kind: "scalar" | "null" | "default"; writable: boolean; loading: boolean; note: string };
type Props = {
  id: string; result: QueryResult | undefined; drafts: TableDrafts; offset: number; disabled: boolean;
  onChange: () => void; onRefresh: (offset?: number) => void; onSave: () => void; onCancel: () => void;
  onEditing: (editing: boolean) => void;
  onPreview: (identity: TableRowIdentity, column: string) => Promise<CellPreview | null>;
  onClearPreview: () => void;
};
const bytes = new TextEncoder();
const editText = (value: DatabaseEditValue) => value.type === "scalar" ? value.value : value.type === "null" ? "NULL" : value.type === "default" ? "DEFAULT" : `Base64: ${value.base64}`;

// Composes the shared Table/Dialog/Select primitives; rows and draft cells stay
// under the existing page budgets, and only visible rows mount in the DOM.
export function TableDataView({ id, result, drafts, offset, disabled, onChange, onRefresh, onSave, onCancel, onEditing, onPreview, onClearPreview }: Props) {
  const definition = result?.table;
  const set = result?.sets[0];
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());
  const [cell, setCell] = useState<Cell | null>(null);
  const generation = useRef(0);
  const mounted = useRef(true);
  const scroll = useRef<HTMLDivElement>(null);
  const dirty = drafts.isDirty(id);
  const uncertain = drafts.isUncertain(id);
  const editable = !!definition?.editable && !disabled && !uncertain && !!set?.complete;
  const inserted = drafts.inserted(id);
  const rowCount = inserted.length + (set?.rows.length ?? 0);
  const virtual = useVirtualizer({ count: rowCount, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 6 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0;
  const bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  const columns = definition?.columns.filter((column) => !hidden.has(column.name)) ?? [];
  useEffect(() => { setHidden(new Set()); }, [definition?.schemaHash]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; generation.current += 1; onEditing(false); }; }, []);
  function change(action: () => void) {
    try { action(); onChange(); } catch (error) { toast.warning(error instanceof Error ? error.message : "无法修改此行。"); }
  }
  function closeCell() { generation.current += 1; setCell(null); onEditing(false); onClearPreview(); }
  async function openCell(identity: TableRowIdentity | string | null, column: DatabaseTableColumn, original: DatabaseValue | undefined) {
    if (disabled || !definition) return;
    const originalValue = original ? editableValue(original) : null;
    const draft = identity ? drafts.row(id, typeof identity === "string" ? identity : identity.id)?.values.get(column.name) : undefined;
    const initial = draft ?? originalValue;
    const canLoad = !!identity && typeof identity !== "string" && !draft && !!original && (original.type === "text" || original.type === "json") && original.truncated;
    const writable = editable && !!identity && column.editable && (typeof identity === "string" || originalValue !== null);
    const kind = initial?.type === "null" ? "null" : initial?.type === "default" || !original && !draft ? "default" : "scalar";
    const next: Cell = { identity, column, initial: originalValue, kind, value: initial?.type === "scalar" ? initial.value : original ? databaseValueText(original) : "", writable, loading: canLoad, note: column.generated ? "生成列只读。" : !column.editable ? "此字段类型仅支持只读预览。" : "NULL、空字符串和 DEFAULT 是不同的值。应用只修改草稿，保存后才写入数据库。" };
    const token = ++generation.current;
    setCell(next); onEditing(false);
    if (canLoad && identity && typeof identity !== "string") {
      const preview = await onPreview(identity, column.name);
      if (!mounted.current || generation.current !== token) return;
      if (!preview?.complete) { setCell({ ...next, loading: false, writable: false, note: "完整预览加载失败，保留只读内容。请核对连接或刷新。" }); return; }
      const initial: DatabaseEditValue | null = preview.truncated ? null : preview.isNull ? { type: "null" } : { type: "scalar", value: preview.value ?? "" };
      setCell({ ...next, initial, kind: preview.isNull ? "null" : "scalar", value: preview.value ?? "", loading: false, writable: !!definition.editable && !uncertain && column.editable && !preview.truncated && Number(preview.totalBytes) <= 256 * 1024, note: preview.truncated ? `完整值 ${preview.totalBytes} 字节；预览已截断至 1 MiB，只读。` : Number(preview.totalBytes) > 256 * 1024 ? "完整值超过 256 KiB 编辑预算，只读。" : next.note });
    }
  }
  return <div className="database-results database-table-data">
    <div className="database-page__toolbar database-table-data__toolbar">
      <button className="button button--primary" disabled={!editable} onClick={() => { if (definition) change(() => { drafts.insert(id, definition); if (scroll.current) scroll.current.scrollTop = 0; }); }}><Plus size={14} />新增行</button>
      <button className="button button--primary" disabled={!editable || !dirty} onClick={onSave}><Save size={14} />保存修改</button>
      <button className="button button--secondary" disabled={disabled || !dirty} onClick={onCancel}><Undo2 size={14} />取消修改</button>
      <button className="button button--secondary" disabled={disabled} onClick={() => onRefresh()}><RefreshCw size={14} />刷新表</button>
      <DropdownMenu><DropdownMenuTrigger asChild><button className="button button--secondary" disabled={!definition}><Columns3 size={14} />显示列</button></DropdownMenuTrigger><DropdownMenuContent aria-label="显示列">{definition?.columns.map((column) => <DropdownMenuCheckboxItem key={column.name} checked={!hidden.has(column.name)} disabled={columns.length === 1 && !hidden.has(column.name)} onSelect={(event) => event.preventDefault()} onCheckedChange={(checked) => setHidden((previous) => { const next = new Set(previous); if (checked) next.delete(column.name); else next.add(column.name); return next; })}>{column.name}</DropdownMenuCheckboxItem>)}</DropdownMenuContent></DropdownMenu>
      <span className="database-muted" role="status">{drafts.count(id)} 行未保存{uncertain ? " · 上次提交结果未确认，请刷新核对，勿重放" : ""}</span>
    </div>
    <p className="database-results__message" role={result?.summary?.error ? "alert" : "status"}>{result?.message ?? "正在打开表…"}{definition && !definition.editable ? ` · 只读：${definition.readOnlyReason}` : ""}</p>
    <div className="database-table-data__paging"><button className="button button--secondary" disabled={disabled || offset === 0} onClick={() => onRefresh(Math.max(0, offset - 200))}>上一页</button><span>第 {Math.floor(offset / 200) + 1} 页 · {set?.rows.length ?? 0} 行</span><button className="button button--secondary" disabled={disabled || offset >= 100000 || (set?.rows.length ?? 0) < 200} onClick={() => onRefresh(offset + 200)}>下一页</button></div>
    <div ref={scroll} className="database-results__scroll"><Table style={{ width: Math.max(columns.length * 200 + 90, 400) }}><TableHeader><TableRow><TableHead className="database-table-data__action">行操作</TableHead>{columns.map((column) => <TableHead key={column.name}>{column.name}<small>{column.nativeType}{column.generated ? " · 生成列" : ""}</small></TableHead>)}</TableRow></TableHeader><TableBody>
      {top > 0 && <TableRow aria-hidden="true"><TableCell colSpan={columns.length + 1} style={{ height: top, padding: 0 }} /></TableRow>}
      {items.map(({ index }) => {
        const added = inserted[index];
        const row = added ? undefined : set?.rows[index - inserted.length];
        const identity = added?.id ?? (definition && row ? tableRowIdentity(definition, row) : null);
        const draft = identity ? drafts.row(id, typeof identity === "string" ? identity : identity.id) : undefined;
        return <TableRow key={typeof identity === "string" ? identity : identity?.id ?? index} data-deleted={draft?.deleted || undefined} data-changed={!!draft || undefined}>
          <TableCell className="database-table-data__action"><button className={`button ${draft?.deleted ? "button--secondary" : "database-page__delete"}`} aria-label={`${draft?.deleted ? "恢复" : "删除"}第 ${index + 1} 行`} disabled={!editable || !identity} onClick={() => { if (definition && identity) change(() => drafts.toggleDelete(id, definition, identity)); }}>{draft?.deleted ? <Undo2 size={14} /> : <Trash2 size={14} />}</button></TableCell>
          {columns.map((column) => {
            const columnIndex = definition?.columns.indexOf(column) ?? -1;
            const original = row?.[columnIndex];
            const value = draft?.values.get(column.name);
            const text = value ? editText(value) : original ? databaseValueText(original) : column.generated ? "生成值" : "DEFAULT";
            return <TableCell key={column.name}><button className="database-results__cell" data-null={(value?.type === "null" || !value && original?.type === "null") || undefined} data-changed={!!value || undefined} disabled={disabled || draft?.deleted} aria-label={`第 ${index + 1} 行 ${column.name}，编辑或预览`} onClick={() => { void openCell(identity, column, original); }}>{text.slice(0, 300)}{text.length > 300 ? "…" : ""}</button></TableCell>;
          })}
        </TableRow>;
      })}
      {bottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={columns.length + 1} style={{ height: bottom, padding: 0 }} /></TableRow>}
      {rowCount === 0 && <TableRow><TableCell colSpan={columns.length + 1}>没有结果行。</TableCell></TableRow>}
    </TableBody></Table></div>
    <Dialog.Root open={cell !== null} onOpenChange={(open) => { if (!open && !cell?.loading) closeCell(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content database-value-dialog"><Dialog.Title className="dialog-title">{cell?.writable ? "编辑单元格" : "只读值预览"} · {cell?.column.name}</Dialog.Title><Dialog.Description className="dialog-description">{cell?.loading ? "正在加载完整值…" : cell?.note}</Dialog.Description>
      {cell?.writable && <Select value={cell.kind} onValueChange={(kind) => { if (kind === "scalar" || kind === "null" || kind === "default") { setCell({ ...cell, kind }); onEditing(true); } }}><SelectTrigger aria-label="单元格值类型"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="scalar">值（允许空字符串）</SelectItem>{cell.column.nullable && <SelectItem value="null">NULL</SelectItem>}{cell.column.hasDefault || typeof cell.identity === "string" ? <SelectItem value="default">DEFAULT / 省略新增字段</SelectItem> : null}</SelectContent></Select>}
      <textarea aria-label="单元格内容" readOnly={!cell?.writable || cell.kind !== "scalar" || cell.loading} maxLength={cell?.writable ? 256 * 1024 : undefined} value={cell?.kind === "null" ? "NULL" : cell?.kind === "default" ? "DEFAULT" : cell?.value ?? ""} onChange={(event) => { if (cell) { setCell({ ...cell, value: event.target.value }); onEditing(true); } }} />
      <div className="dialog-actions"><button className="button button--secondary" disabled={cell?.loading} onClick={closeCell}>{cell?.writable ? "取消" : "关闭"}</button>{cell?.writable && <button className="button button--primary" onClick={() => {
        if (!definition || !cell.identity) return;
        try {
          const value: DatabaseEditValue = cell.kind === "scalar" ? { type: "scalar", value: cell.value } : { type: cell.kind };
          if (value.type === "scalar" && bytes.encode(value.value).length > 256 * 1024) throw new Error("单个编辑值最多 256 KiB。");
          if (typeof cell.identity === "string" && value.type === "default") drafts.reset(id, definition, cell.identity, cell.column.name);
          else drafts.set(id, definition, cell.identity, cell.column.name, value, cell.initial);
          onChange(); closeCell();
        } catch (error) { toast.warning(error instanceof Error ? error.message : "无法应用修改。"); }
      }}>应用修改</button>}</div>
    </Dialog.Content></Dialog.Portal></Dialog.Root>
  </div>;
}
