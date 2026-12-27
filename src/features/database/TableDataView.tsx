import { useEffect, useEffectEvent, useRef, useState } from "react";
import ConfigProvider from "antd/es/config-provider";
import Pagination from "antd/es/pagination";
import { useVirtualizer } from "@tanstack/react-virtual";
import { AlertCircle, ChevronLeft, ChevronRight, Columns3, Copy, ClipboardPaste, FileX2, ListFilter, LoaderCircle, Minus, Plus, Play, Search, RefreshCw, Save, Trash2, Undo2 } from "lucide-react";
import { toast } from "sonner";

import { SearchField } from "../../components/ui/SearchField";
import { Popover, PopoverAnchor, PopoverContent, ContextMenu, ContextMenuTrigger, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubTrigger, ContextMenuSubContent, DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import type { DatabaseEditValue, DatabaseTableColumn, DatabaseValue } from "../../lib/ipc/bindings";
import { editableValue, TableDrafts, tableRowIdentity, type TableRowIdentity, type TableRowDraft, type TableRowPlacement } from "./table-drafts";
import { startTableRefresh } from "./table-refresh";
import { databaseValueText, isNullDatabaseValue, type CellPreview, type QueryResult } from "./query-results";

type Cell = { modified: boolean; mode: "inline" | "floating"; rowKey: string; identity: TableRowIdentity | string | null; column: DatabaseTableColumn; initial: DatabaseEditValue | null; value: string; kind: "scalar" | "null" | "default"; writable: boolean; loading: boolean; note: string };
type ContextCell = { identity: TableRowIdentity | string | null; column: DatabaseTableColumn; original: DatabaseValue | undefined; rowKey: string };
type Props = {
  active: boolean; onAutoRefresh: () => Promise<boolean>; onCommit?: (() => void) | undefined; onRollback?: (() => void) | undefined;
  id: string; result: QueryResult | undefined; drafts: TableDrafts; offset: number; pageSize: number; disabled: boolean; canNewQuery: boolean; onNewQuery: () => void;
  onChange: () => void; onRefresh: (offset?: number, pageSize?: number) => void; onSave: () => void; onCancel: () => void;
  onEditing: (editing: boolean) => void;
  onPreview: (identity: TableRowIdentity, column: string) => Promise<CellPreview | null>;
  onClearPreview: () => void;
};
const bytes = new TextEncoder();
const editText = (value: DatabaseEditValue) => value.type === "scalar" ? value.value : value.type === "null" ? "NULL" : value.type === "default" ? "DEFAULT" : `Base64: ${value.base64}`;

// Composes the shared Table/Popover/Select primitives; rows and draft cells stay
// under the existing page budgets, and only visible rows mount in the DOM.
export function TableDataView({ active, onAutoRefresh, onCommit, onRollback, id, result, drafts, offset, pageSize, disabled, canNewQuery, onNewQuery, onChange, onRefresh, onSave, onCancel, onEditing, onPreview, onClearPreview }: Props) {
  const [searchOpen, setSearchOpen] = useState(false);
  const [search, setSearch] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
  const searchButton = useRef<HTMLButtonElement>(null);
  const [refreshSeconds, setRefreshSeconds] = useState("0");
  const definition = result?.table;
  const set = result?.sets[0];
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());
  const [columnWidths, setColumnWidths] = useState<Record<string, number>>({});
  const columnHeaders = useRef(new Map<string, HTMLDivElement>());
  const [checkedRows, setCheckedRows] = useState<ReadonlySet<string>>(new Set());
  const [contextCell, setContextCell] = useState<ContextCell | null>(null);
  const resultGeneration = useRef(result?.generation); resultGeneration.current = result?.generation;
  const [selectedRow, setSelectedRow] = useState<string | null>(null);
  const [cell, setCell] = useState<Cell | null>(null);
  const generation = useRef(0);
  const cellAnchor = useRef<{ getBoundingClientRect: () => DOMRect } | null>(null);
  const promoting = useRef(false);
  const mounted = useRef(true);
  const scroll = useRef<HTMLDivElement>(null);
  const scrollOffset = useRef(0);
  const revealAppendedRow = useRef(false);
  const dirty = drafts.isDirty(id);
  const uncertain = drafts.isUncertain(id);
  const editable = !!definition?.editable && !disabled && !uncertain && !!set?.complete;
  const refreshAutomatically = useEffectEvent(async () => {
    if (disabled || dirty || checkedRows.size || uncertain || cell || result?.busy || document.visibilityState !== "visible") return true;
    const completed = await onAutoRefresh();
    if (!completed) setRefreshSeconds("0");
    return completed;
  });
  useEffect(() => {
    if (!active) return;
    return startTableRefresh(Number(refreshSeconds), refreshAutomatically, (error) => { setRefreshSeconds("0"); toast.error(error instanceof Error ? error.message : "自动刷新失败"); });
  }, [active, refreshSeconds, id]);
  type DisplayRow = { key: string; added: TableRowDraft | undefined; row: DatabaseValue[] | undefined; identity: TableRowIdentity | string | null };
  const rows: DisplayRow[] = (active ? set?.rows ?? [] : []).map((row, index) => {
    const identity = definition ? tableRowIdentity(definition, row) : null;
    return { key: identity?.id ?? `server:${offset + index}`, row, identity, added: undefined };
  });
  for (const added of active ? drafts.inserted(id) : []) {
    const anchor = added.placement ? rows.findIndex((row) => row.key === added.placement?.anchorId) : -1;
    const position = anchor < 0 ? rows.length : anchor + (added.placement?.side === "below" ? 1 : 0);
    rows.splice(position, 0, { key: added.id, added, row: undefined, identity: added.id });
  }
  const searchTerm = search.trim().toLocaleLowerCase();
  const displayedRows = searchTerm ? rows.filter((row) => definition?.columns.some((column, index) => {
    const draft = row.identity ? drafts.row(id, typeof row.identity === "string" ? row.identity : row.identity.id)?.values.get(column.name) : undefined;
    return (draft ? editText(draft) : row.row?.[index] ? databaseValueText(row.row[index]) : "").toLocaleLowerCase().includes(searchTerm);
  })) : rows;
  const rowCount = displayedRows.length;
  const checked = rows.filter((row) => checkedRows.has(row.key));
  const allChecked = displayedRows.length > 0 && displayedRows.every((row) => checkedRows.has(row.key));
  function checkRow(key: string, checked: boolean) {
    setCheckedRows((current) => { const next = new Set(current); if (checked) next.add(key); else next.delete(key); return next; });
  }
  function deleteChecked() {
    if (!definition || !editable || !checked.length || checked.some((row) => !row.identity)) return;
    change(() => {
      drafts.deleteRows(id, definition, checked.flatMap((row) => row.identity ? [row.identity] : []));
      setCheckedRows(new Set());
    });
  }
  useEffect(() => { setCheckedRows(new Set()); setContextCell(null); }, [id, offset, pageSize, definition?.schemaHash, result?.generation]);
  useEffect(() => {
    if (!revealAppendedRow.current || !scroll.current) return;
    revealAppendedRow.current = false;
    scroll.current.scrollTop = scroll.current.scrollHeight;
  }, [rowCount]);
  const virtual = useVirtualizer({ enabled: active, initialOffset: () => scrollOffset.current, count: rowCount, getItemKey: (index) => displayedRows[index]?.key ?? index, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 6 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0;
  const bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  const columns = definition?.columns.filter((column) => !hidden.has(column.name)) ?? [];
  const columnKey = JSON.stringify(columns.map((column) => column.name));
  const width = (name: string) => columnWidths[name] ?? 200;
  const tableWidth = columns.reduce((total, column) => total + width(column.name), 40);
  useEffect(() => { setHidden(new Set()); setColumnWidths({}); }, [definition?.schemaHash]);
  useEffect(() => { if (scroll.current) scroll.current.scrollTop = 0; setSelectedRow(null); }, [offset, pageSize]);
  useEffect(() => {
    if (!active) return;
    // Native horizontal resizing keeps header and data columns in the same Table.
    const observer = new ResizeObserver((entries) => {
      setColumnWidths((previous) => {
        let next = previous;
        for (const entry of entries) {
          const name = entry.target.getAttribute("data-column");
          if (entry.contentRect.width <= 0) continue;
          const measured = Math.max(80, Math.min(1200, Math.round(entry.contentRect.width)));
          if (name !== null && measured !== (previous[name] ?? 200)) {
            if (next === previous) next = { ...previous };
            next[name] = measured;
          }
        }
        return next;
      });
    });
    for (const header of columnHeaders.current.values()) observer.observe(header);
    return () => observer.disconnect();
  }, [columnKey, active]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; generation.current += 1; onEditing(false); }; }, []);
  function change(action: () => void) {
    try { action(); onChange(); } catch (error) { toast.warning(error instanceof Error ? error.message : "无法修改此行。"); }
  }
  function closeCell() { generation.current += 1; setCell(null); onEditing(false); onClearPreview(); }
  async function openCell(identity: TableRowIdentity | string | null, column: DatabaseTableColumn, original: DatabaseValue | undefined, rowKey: string, mode: Cell["mode"], anchor: HTMLElement) {
    if (disabled || !definition) return;
    if (cell?.rowKey === rowKey && cell.column.name === column.name) {
      if (mode === "floating") { promoting.current = true; setCell({ ...cell, mode }); }
      return;
    }
    promoting.current = false;
    const rect = anchor.getBoundingClientRect();
    cellAnchor.current = { getBoundingClientRect: () => rect };
    const originalValue = original ? editableValue(original) : null;
    const draft = identity ? drafts.row(id, typeof identity === "string" ? identity : identity.id)?.values.get(column.name) : undefined;
    const initial = draft ?? originalValue;
    const canLoad = !!identity && typeof identity !== "string" && !draft && !!original && (original.type === "text" || original.type === "json") && original.truncated;
    const writable = editable && !!identity && column.editable && (typeof identity === "string" || originalValue !== null);
    const kind = initial?.type === "null" ? "null" : initial?.type === "default" || !original && !draft ? "default" : "scalar";
    if (mode === "inline" && !writable && !canLoad) return;
    const next: Cell = { modified: false, mode, rowKey, identity, column, initial: originalValue, kind, value: initial?.type === "scalar" ? initial.value : original ? databaseValueText(original) : "", writable, loading: canLoad, note: column.generated ? "生成列只读。" : !column.editable ? "此字段类型仅支持只读预览。" : "NULL、空字符串和 DEFAULT 是不同的值。应用只修改草稿，保存后才写入数据库。" };
    const token = ++generation.current;
    setCell(next); onEditing(false);
    if (canLoad && identity && typeof identity !== "string") {
      const preview = await onPreview(identity, column.name);
      if (!mounted.current || generation.current !== token) return;
      if (!preview?.complete) { setCell((current) => current ? { ...current, loading: false, writable: false, note: "完整预览加载失败，保留只读内容。请核对连接或刷新。" } : null); return; }
      const initial: DatabaseEditValue | null = preview.truncated ? null : preview.isNull ? { type: "null" } : { type: "scalar", value: preview.value ?? "" };
      setCell((current) => current ? { ...current, initial, kind: preview.isNull ? "null" : "scalar", value: preview.value ?? "", loading: false, writable: !!definition.editable && !uncertain && column.editable && !preview.truncated && Number(preview.totalBytes) <= 256 * 1024, note: preview.truncated ? `完整值 ${preview.totalBytes} 字节；预览已截断至 1 MiB，只读。` : Number(preview.totalBytes) > 256 * 1024 ? "完整值超过 256 KiB 编辑预算，只读。" : next.note } : null);
    }
  }
  function applyCell() {
    if (!definition || !cell?.identity || !cell.writable || cell.loading || disabled) return false;
    try {
      const value: DatabaseEditValue = cell.kind === "scalar" ? { type: "scalar", value: cell.value } : { type: cell.kind };
      if (value.type === "scalar" && bytes.encode(value.value).length > 256 * 1024) throw new Error("单个编辑值最多 256 KiB。");
      if (typeof cell.identity === "string" && value.type === "default") drafts.reset(id, definition, cell.identity, cell.column.name);
      else drafts.set(id, definition, cell.identity, cell.column.name, value, cell.initial);
      onChange(); closeCell();
      return true;
    } catch (error) { toast.warning(error instanceof Error ? error.message : "无法应用修改。"); }
    return false;
  }
  function insertRow(placement?: TableRowPlacement) {
    if (!definition || !editable) return;
    change(() => {
      setSearch("");
      const key = drafts.insert(id, definition, placement);
      setSelectedRow(key);
      if (!placement) revealAppendedRow.current = true;
    });
  }
  async function copyCell(field = false) {
    if (!contextCell) return;
    const draft = contextCell.identity ? drafts.row(id, typeof contextCell.identity === "string" ? contextCell.identity : contextCell.identity.id)?.values.get(contextCell.column.name) : undefined;
    if (!field && !draft && contextCell.original && "truncated" in contextCell.original && contextCell.original.truncated) { toast.warning("此单元格内容已截断，请先打开完整预览后复制。"); return; }
    try { await navigator.clipboard.writeText(field ? contextCell.column.name : draft ? editText(draft) : contextCell.original ? databaseValueText(contextCell.original) : ""); }
    catch { toast.error("无法写入剪贴板"); }
  }
  async function setContextValue(paste: boolean) {
    const target = contextCell;
    if (!target?.identity || !definition || !editable || !target.column.editable) return;
    const phase = resultGeneration.current;
    try {
      const value = paste ? await navigator.clipboard.readText() : "";
      if (!mounted.current || resultGeneration.current !== phase) return;
      drafts.set(id, definition, target.identity, target.column.name, { type: "scalar", value }, target.original ? editableValue(target.original) : null);
      onChange();
    } catch (error) { toast.warning(error instanceof Error ? error.message : "无法读取剪贴板或修改此单元格。"); }
  }
  const currentPage = Math.floor(offset / pageSize) + 1;
  const knownRows = Math.max(0, Number(definition?.totalRows ?? 0));
  useEffect(() => {
    if (result?.busy || !set?.complete || definition?.totalRows == null) return;
    const lastOffset = Math.max(0, Math.ceil(knownRows / pageSize) - 1) * pageSize;
    if (offset > lastOffset) onRefresh(lastOffset, pageSize);
  }, [definition?.totalRows, result?.busy, set?.complete, offset, pageSize]);
  const notice = uncertain ? "上次提交结果未确认，请刷新核对，勿重复保存。" : definition && !definition.editable ? `只读：${definition.readOnlyReason ?? "此表不支持编辑"}` : null;
  return <div className="database-results database-table-data" aria-busy={result?.busy ?? false}>
    <div className="database-table-data__toolbar" role="toolbar" aria-label="表数据操作">
      {canNewQuery && <button type="button" className="toolbar-button database-table-data__new-query" aria-label="新建查询" title="新建查询" onClick={onNewQuery}><Play size={16} />新建查询</button>}
      <span className="database-table-data__toolbar-spacer" />
      <div className="database-table-data__search" data-open={searchOpen}>
        {searchOpen && <SearchField
          inputRef={searchInput}
          autoFocus
          aria-label="搜索当前已加载页"
          placeholder="搜索当前已加载页" maxLength={256}
          value={search}
          onValueChange={value => { setSearch(value); if (scroll.current) scroll.current.scrollTop = 0; }}
          onKeyDown={(event) => { if (event.key === "Escape") { setSearch(""); setSearchOpen(false); searchButton.current?.focus(); } }}
          clearLabel="清空表数据搜索"
          onClear={() => setSearch("")}
        />}
        <button ref={searchButton} type="button" className="toolbar-button" aria-label="搜索表数据" title="搜索当前已加载页" aria-expanded={searchOpen} onClick={() => { setSearchOpen(!searchOpen); if (searchOpen) setSearch(""); }}><Search size={16} /></button>
      </div>
      <button type="button" className="toolbar-button" aria-label="新增行" title="新增行" disabled={!editable} onClick={() => insertRow()}><Plus size={15} /></button>
      <button type="button" className="toolbar-button" aria-label="删除选中行" title={`删除选中行（${checked.length}）`} disabled={!editable || !checked.length || checked.some((row) => !row.identity)} onClick={deleteChecked}><Minus size={15} /></button>
      <button type="button" className="toolbar-button" aria-label="保存" title="保存" disabled={!editable || !dirty && !cell?.modified} onMouseDown={(event) => { if (cell?.mode === "inline") event.preventDefault(); }} onClick={() => { if (cell?.mode === "inline" && !applyCell()) return; onSave(); }}><Save size={15} /></button>
      <button type="button" className="toolbar-button" aria-label="取消修改" title="取消修改" disabled={disabled || !dirty && !cell?.modified} onClick={() => { closeCell(); onCancel(); }}><Undo2 size={15} /></button>
      <DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="toolbar-button" aria-label="列" title="列" disabled={!definition}><Columns3 size={15} /></button></DropdownMenuTrigger><DropdownMenuContent aria-label="显示列" className="database-object-menu">{definition?.columns.map((column) => <DropdownMenuCheckboxItem key={column.name} checked={!hidden.has(column.name)} disabled={columns.length === 1 && !hidden.has(column.name)} onSelect={(event) => event.preventDefault()} onCheckedChange={(checked) => setHidden((previous) => { const next = new Set(previous); if (checked) next.delete(column.name); else next.add(column.name); return next; })}>{column.name}</DropdownMenuCheckboxItem>)}</DropdownMenuContent></DropdownMenu>
      <button type="button" className="toolbar-button database-table-data__refresh" aria-label="刷新" title="刷新" aria-busy={result?.busy ?? false} aria-disabled={disabled || result?.busy || undefined} onClick={() => { if (!disabled && !result?.busy) onRefresh(); }}><RefreshCw className={result?.busy ? "is-spinning" : undefined} size={15} /></button>
      {notice && <span className="database-table-data__notice" role="status" title={notice} aria-label={notice}><AlertCircle size={16} /></span>}
      {onCommit && <button type="button" className="button button--primary" disabled={disabled} onClick={onCommit}>提交</button>}
      {onRollback && <button type="button" className="button button--secondary" disabled={disabled} onClick={onRollback}>回滚</button>}
      <Select value={refreshSeconds} onValueChange={setRefreshSeconds}><SelectTrigger size="sm" aria-label="自动刷新间隔"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="0">自动刷新：关闭</SelectItem>{[5, 10, 30, 60].map((seconds) => <SelectItem key={seconds} value={String(seconds)}>每 {seconds} 秒刷新</SelectItem>)}</SelectContent></Select>
    </div>
    <div ref={scroll} onScroll={event => { if (active) scrollOffset.current = event.currentTarget.scrollTop; }} className="database-results__scroll" data-empty={rowCount === 0 || undefined}><Table stickyHeader style={{ width: columns.length ? tableWidth : "100%", tableLayout: "fixed" }}><colgroup><col style={{ width: 40 }} />{columns.map((column) => <col key={column.name} style={{ width: width(column.name) }} />)}</colgroup><TableHeader><TableRow><TableHead className="database-table-data__check"><input type="checkbox" aria-label="选择当前筛选全部数据行" checked={allChecked} disabled={disabled || !rowCount} ref={(element) => { if (element) element.indeterminate = checked.length > 0 && !allChecked; }} onChange={(event) => setCheckedRows((current) => { const next = new Set(current); for (const row of displayedRows) { if (event.target.checked) next.add(row.key); else next.delete(row.key); } return next; })} /></TableHead>{columns.map((column) => <TableHead className="database-table-data__column" key={column.name}><div className="database-table-data__column-size" data-column={column.name} ref={(element) => { if (element) columnHeaders.current.set(column.name, element); else columnHeaders.current.delete(column.name); }} style={{ width: width(column.name) }} tabIndex={0} aria-label={`${column.name} 列宽`} title="拖动右下角或使用左右方向键调整列宽" onKeyDown={(event) => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      event.preventDefault(); const delta = (event.key === "ArrowRight" ? 1 : -1) * (event.shiftKey ? 40 : 10);
      setColumnWidths((previous) => ({ ...previous, [column.name]: Math.max(80, Math.min(1200, (previous[column.name] ?? 200) + delta)) }));
    }}><div>{column.name}<small>{column.nativeType}{column.generated ? " · 生成列" : ""}</small></div></div></TableHead>)}</TableRow></TableHeader><TableBody>
      {top > 0 && <TableRow aria-hidden="true"><TableCell colSpan={Math.max(1, columns.length + 1)} style={{ height: top, padding: 0 }} /></TableRow>}
      {items.map(({ index }) => {
        const entry = displayedRows[index];
        if (!entry) return null;
        const sourceIndex = rows.indexOf(entry);
        const { identity, row, key } = entry;
        const draft = identity ? drafts.row(id, typeof identity === "string" ? identity : identity.id) : undefined;
        return <ContextMenu key={key}><ContextMenuTrigger asChild><TableRow data-state={checkedRows.has(key) || selectedRow === key ? "selected" : undefined} data-deleted={draft?.deleted || undefined} data-changed={!!draft || undefined} onClick={() => setSelectedRow(key)} onContextMenu={() => setSelectedRow(key)}>
          <TableCell className="database-table-data__check" onClick={(event) => event.stopPropagation()} onContextMenu={() => setContextCell(null)}><input type="checkbox" aria-label={`选择第 ${offset + sourceIndex + 1} 行`} checked={checkedRows.has(key)} disabled={disabled} onChange={(event) => checkRow(key, event.target.checked)} /></TableCell>
          {columns.map((column) => {
            const columnIndex = definition?.columns.indexOf(column) ?? -1;
            const original = row?.[columnIndex];
            const value = draft?.values.get(column.name);
            const text = value ? editText(value) : original ? databaseValueText(original) : "";
            const active = cell?.mode === "inline" && cell.rowKey === key && cell.column.name === column.name;
            return <TableCell key={column.name} onContextMenu={() => setContextCell({ identity, column, original, rowKey: key })} onDoubleClick={(event) => { if (!disabled && !draft?.deleted) void openCell(identity, column, original, key, "floating", event.currentTarget); }}>{active ? <input autoFocus data-null={cell.kind === "null" || cell.kind === "scalar" && /^(json|jsonb)$/i.test(column.dataType) && cell.value.trim() === "null" || undefined} className="database-table-data__input" aria-label={`第 ${offset + sourceIndex + 1} 行 ${column.name}，单元格编辑`} readOnly={!cell.writable || cell.loading} maxLength={256 * 1024} onFocus={(event) => { if (cell.kind !== "scalar") event.currentTarget.select(); }} value={cell.kind === "scalar" ? cell.value : cell.kind === "null" ? "NULL" : ""}
              onChange={(event) => { setCell({ ...cell, modified: true, kind: "scalar", value: event.target.value }); onEditing(true); }}
              onBlur={() => { if (promoting.current) { promoting.current = false; return; } if (!cell.loading) { if (cell.writable) applyCell(); else closeCell(); } }}
              onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); closeCell(); } else if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); if (cell.writable && !cell.loading) applyCell(); } else if (event.key === "F2") { event.preventDefault(); void openCell(identity, column, original, key, "floating", event.currentTarget); } }} /> : <button className="database-results__cell" data-null={(value ? value.type === "null" || value.type === "scalar" && /^(json|jsonb)$/i.test(column.dataType) && value.value.trim() === "null" : isNullDatabaseValue(original)) || undefined} data-changed={!!value || undefined} disabled={disabled || draft?.deleted} aria-label={`第 ${offset + sourceIndex + 1} 行 ${column.name}，单击编辑，双击浮动编辑或预览`}
              onClick={(event) => { void openCell(identity, column, original, key, "inline", event.currentTarget); }}
              onKeyDown={(event) => { if (event.key === "Enter" || event.key === "F2") { event.preventDefault(); void openCell(identity, column, original, key, event.key === "F2" ? "floating" : "inline", event.currentTarget); } }}>{text.slice(0, 300)}{text.length > 300 ? "…" : ""}</button>}</TableCell>;
          })}
        </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu">
          {contextCell?.rowKey === key && <>
            <ContextMenuItem onSelect={() => { void copyCell(); }}><Copy size={14} />复制内容</ContextMenuItem>
            <ContextMenuItem onSelect={() => { void copyCell(true); }}><ListFilter size={14} />复制字段</ContextMenuItem>
            <ContextMenuItem disabled={!editable || !identity || !contextCell.column.editable || !!draft?.deleted} onSelect={() => { void setContextValue(false); }}>设置为空白字符串</ContextMenuItem>
            <ContextMenuItem disabled={!editable || !identity || !contextCell.column.editable || !!draft?.deleted} onSelect={() => { void setContextValue(true); }}><ClipboardPaste size={14} />粘贴</ContextMenuItem>
            <ContextMenuSeparator />
          </>}
          {checked.length > 0 && <ContextMenuItem variant="destructive" disabled={!editable || checked.some((row) => !row.identity)} onSelect={deleteChecked}><Trash2 size={14} />删除选中 {checked.length} 行</ContextMenuItem>}
          <ContextMenuSub><ContextMenuSubTrigger disabled={!editable}><Plus size={14} />插入行</ContextMenuSubTrigger><ContextMenuSubContent className="database-object-menu"><ContextMenuItem onSelect={() => insertRow({ anchorId: key, side: "above" })}>上方</ContextMenuItem><ContextMenuItem onSelect={() => insertRow({ anchorId: key, side: "below" })}>下方</ContextMenuItem></ContextMenuSubContent></ContextMenuSub>
          <ContextMenuItem variant={draft?.deleted ? "default" : "destructive"} disabled={!editable || !identity} onSelect={() => { if (definition && identity) change(() => drafts.toggleDelete(id, definition, identity)); }}>{draft?.deleted ? <Undo2 size={14} /> : <Trash2 size={14} />}{draft?.deleted ? "恢复行" : "删除行"}</ContextMenuItem>
        </ContextMenuContent></ContextMenu>;
      })}
      {bottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={Math.max(1, columns.length + 1)} style={{ height: bottom, padding: 0 }} /></TableRow>}
      {rowCount === 0 && <TableRow><TableCell colSpan={Math.max(1, columns.length + 1)}>{result?.busy ? <span className="loading-state database-table-data__loading" role="status"><LoaderCircle className="is-spinning" size={18} aria-hidden="true" />正在打开表…</span> : <div className="empty-panel database-table-data__empty" role="status"><FileX2 size={40} strokeWidth={1.5} aria-hidden="true" /><strong>{searchTerm ? "没有匹配的数据" : "暂无数据"}</strong><span>{searchTerm ? "仅搜索当前已加载页，请调整关键词或翻页后搜索" : "当前数据表没有数据行"}</span></div>}</TableCell></TableRow>}
    </TableBody></Table></div>
    <div className="database-table-data__paging">
      <span className="database-table-data__selection" role="status">{checked.length > 0 ? `已选 ${checked.length} 行` : ""}{searchOpen ? `${checked.length ? " · " : ""}当前已加载页：${rowCount} / ${rows.length} 行` : ""}</span>
      <span className="database-muted">每页行数</span>
      <Select value={String(pageSize)} disabled={disabled || !definition} onValueChange={(value) => onRefresh(0, Number(value))}><SelectTrigger size="sm" aria-label="每页行数" title="每页行数"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{[20, 50, 100, 200].map((size) => <SelectItem key={size} value={String(size)}>{size}</SelectItem>)}</SelectContent></Select>
      <ConfigProvider theme={{ token: { colorText: "var(--foreground)", colorTextDisabled: "var(--muted-foreground)", colorBgContainer: "var(--background)", colorBgTextHover: "var(--muted)", colorBorder: "var(--border)", controlHeightSM: 28 }, components: { Pagination: { itemSizeSM: 28, itemActiveBg: "var(--primary)", itemBg: "var(--background)" } } }}><Pagination size="small" current={currentPage} pageSize={pageSize} total={knownRows} disabled={disabled || !definition} showSizeChanger={false} showTitle={false} showLessItems showTotal={(total) => `共 ${total} 行 · ${Math.max(1, Math.ceil(total / pageSize))} 页`} onChange={(page) => onRefresh((page - 1) * pageSize)} itemRender={(_, type, original) => type === "prev" ? <ChevronLeft size={15} aria-label="上一页" /> : type === "next" ? <ChevronRight size={15} aria-label="下一页" /> : original} /></ConfigProvider>
    </div>
    <Popover open={cell?.mode === "floating"} onOpenChange={(open) => { if (!open) closeCell(); }}><PopoverAnchor virtualRef={cellAnchor} /><PopoverContent className="dialog-content database-scroll-surface database-value-dialog database-cell-popover" side="bottom" align="start" collisionPadding={12} sticky="always" aria-labelledby={`${id}-cell-title`} aria-describedby={`${id}-cell-description`} onCloseAutoFocus={(event) => event.preventDefault()}><h3 id={`${id}-cell-title`} className="dialog-title">{cell?.writable ? "编辑单元格" : "只读值预览"} · {cell?.column.name}</h3><p id={`${id}-cell-description`} className="dialog-description">{cell?.loading ? "正在加载完整值…" : cell?.note}</p>
      {cell?.writable && <Select value={cell.kind} onValueChange={(kind) => { if (kind === "scalar" || kind === "null" || kind === "default") { setCell({ ...cell, modified: true, kind }); onEditing(true); } }}><SelectTrigger aria-label="单元格值类型"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="scalar">值（允许空字符串）</SelectItem>{cell.column.nullable && <SelectItem value="null">NULL</SelectItem>}{cell.column.hasDefault || typeof cell.identity === "string" ? <SelectItem value="default">DEFAULT / 省略新增字段</SelectItem> : null}</SelectContent></Select>}
      <textarea aria-label="单元格内容" readOnly={!cell?.writable || cell.kind !== "scalar" || cell.loading} maxLength={cell?.writable ? 256 * 1024 : undefined} value={cell?.kind === "null" ? "NULL" : cell?.kind === "default" ? "" : cell?.value ?? ""} onChange={(event) => { if (cell) { setCell({ ...cell, modified: true, value: event.target.value }); onEditing(true); } }} />
      <div className="dialog-actions"><button className="button button--secondary" disabled={cell?.loading} onClick={closeCell}>{cell?.writable ? "取消" : "关闭"}</button>{cell?.writable && <button className="button button--primary" disabled={cell.loading || disabled} onClick={applyCell}>应用修改</button>}</div>
    </PopoverContent></Popover>
  </div>;
}
