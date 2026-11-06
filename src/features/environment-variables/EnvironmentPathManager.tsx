import { Fragment, useDeferredValue, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { DndContext, KeyboardSensor, PointerSensor, closestCenter, useSensor, useSensors, type DragEndEvent } from "@dnd-kit/core";
import { SortableContext, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { useQueryClient } from "@tanstack/react-query";
import { FolderOpen, GripVertical, ListMinus, LoaderCircle, Plus, Save, Search, X } from "lucide-react";
import { toast } from "sonner";
import { CopyButton, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow, showSaveSuccessToast } from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands, type EnvironmentVariableRow, type EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import { directDirectoryValue, type EnvironmentScopeFilter } from "./model";
import { pathDraftDirty, pathSourceKey, reconcilePathDrafts, reorderPathEntries, type PathDraft, type PathEntry } from "./path-draft";

type Props = {
  snapshot: EnvironmentVariableSnapshot;
  busy: boolean;
  onPendingChange: (pending: boolean) => void;
  onSaved: (snapshot: EnvironmentVariableSnapshot) => void;
  onOpenDirectory: (row: Pick<EnvironmentVariableRow, "scope" | "distribution" | "name">, path: string) => Promise<void>;
  onStatusChange: (status: string) => void;
};

export function EnvironmentPathManager({ snapshot, busy, onPendingChange, onSaved, onOpenDirectory, onStatusChange }: Props) {
  const client = useQueryClient();
  const [drafts, setDrafts] = useState(() => reconcilePathDrafts(snapshot, []));
  const [scope, setScope] = useState<EnvironmentScopeFilter>("all");
  const [search, setSearch] = useState("");
  const query = useDeferredValue(search).trim().toLocaleLowerCase();
  const [editing, setEditing] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef<Promise<void> | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const dirty = drafts.some(pathDraftDirty);
  const completed = useRef(false);
  useEffect(() => { setDrafts(current => reconcilePathDrafts(snapshot, current)); }, [snapshot]);
  useProtectWorkspace("/system/environment", () => !completed.current && (dirty || pending.current) ? {
    description: "PATH 有未保存修改", preserveOnNavigate: true,
    save: async () => { await pending.current; },
    discard: () => { setDrafts(reconcilePathDrafts(snapshot, [])); setEditing(null); setError(null); },
  } : null);
  const rows = useMemo(() => drafts.flatMap(draft => {
    if (scope !== "all" && draft.source.scope !== scope) return [];
    return draft.entries.map((entry, index) => ({ draft, entry, index })).filter(({ entry }) => entry.id === editing || !query || entry.value.toLocaleLowerCase().includes(query));
  }), [drafts, scope, query, editing]);
  const total = drafts.filter(draft => scope === "all" || draft.source.scope === scope).reduce((count, draft) => count + draft.entries.length, 0);
  useEffect(() => { onStatusChange(`显示 ${rows.length} / ${total} 个目录${dirty ? " · 有未保存修改" : ""}`); }, [rows.length, total, dirty, onStatusChange]);
  const virtualized = rows.length > 100;
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 48, getItemKey: index => rows[index]!.entry.id, overscan: 6, enabled: virtualized,
    rangeExtractor: range => { const indices = defaultRangeExtractor(range); const index = rows.findIndex(row => row.entry.id === editing); return index < 0 || indices.includes(index) ? indices : [...indices, index].sort((a, b) => a - b); },
  });
  const items = virtualized ? virtual.getVirtualItems() : rows.map(({ entry }, index) => ({ index, key: entry.id, start: index * 48, end: (index + 1) * 48 }));
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));
  const update = (sourceId: string, change: (entries: PathEntry[]) => PathEntry[]) => { completed.current = false; setDrafts(current => current.map(draft => pathSourceKey(draft.source) === sourceId ? { ...draft, entries: change(draft.entries) } : draft)); };
  const add = (draft: PathDraft) => {
    const entry = { id: crypto.randomUUID(), value: "" };
    setSearch(""); setScope(draft.source.scope === "windowsSystem" ? "windowsSystem" : "windowsUser");
    update(pathSourceKey(draft.source), entries => [...entries, entry]); setEditing(entry.id);
  };
  const reorder = ({ active, over }: DragEndEvent) => {
    if (busy || !over || active.id === over.id) return;
    completed.current = false;
    setDrafts(current => current.map(draft => draft.source.editable ? { ...draft, entries: reorderPathEntries(draft.entries, String(active.id), String(over.id)) } : draft));
  };
  const save = () => {
    if (pending.current || busy || !dirty) return;
    const changed = drafts.filter(pathDraftDirty);
    if (changed.some(draft => draft.entries.some(entry => !entry.value.trim() || entry.value.includes(";")))) {
      setError("目录不能为空或包含分号，请编辑目录或移除空条目后保存。"); return;
    }
    onPendingChange(true); setError(null); setEditing(null);
    pending.current = Promise.resolve().then(async () => {
      await client.cancelQueries({ queryKey: ["environment-variables"] });
      // Each source is independently optimistic-locked. Keep already-saved sources
      // clean when a later source fails; retry must not replay those writes.
      for (const draft of changed) {
        const next = await environmentCommandData(commands.saveEnvironmentVariable({
          scope: draft.source.scope, distribution: draft.source.distribution,
          originalName: draft.original?.name ?? null, expectedValue: draft.original?.value ?? null,
          name: draft.original?.name ?? "Path", value: draft.original?.value ?? "",
          valueKind: draft.original?.valueKind ?? "expandableString", pathEntries: draft.entries.map(entry => entry.value.trim()),
        }));
        setDrafts(current => reconcilePathDrafts(next, current.filter(value => pathSourceKey(value.source) !== pathSourceKey(draft.source))));
        onSaved(next);
      }
      completed.current = true;
      showSaveSuccessToast("已保存 PATH");
    }).catch((caught: unknown) => { setError(environmentErrorMessage(caught)); toast.error("保存 PATH 失败", { description: environmentErrorMessage(caught) }); })
      .finally(() => { pending.current = null; onPendingChange(false); });
  };
  const available = drafts.filter(draft => draft.source.state === "available" && draft.source.editable && draft.original?.editable !== false && draft.entries.length < 512 && (scope === "all" || scope === draft.source.scope));
  return <>
    <div className="environment-variables-toolbar"><div className="environment-toolbar-filter-row">
      <label className="search-field environment-search"><Search size={16} aria-hidden="true" /><span className="sr-only">搜索 PATH 目录</span><input ref={searchInput} type="search" value={search} placeholder="搜索目录" onChange={event => setSearch(event.target.value)} />
        {search && <button type="button" className="icon-button environment-search-clear" aria-label="清除搜索" title="清除搜索" onClick={() => { setSearch(""); searchInput.current?.focus(); }}><X size={14} aria-hidden="true" /></button>}
      </label>
      <Select value={scope} onValueChange={value => { if (value === "all" || value === "windowsUser" || value === "windowsSystem") { setScope(value); setEditing(null); } }}><SelectTrigger className="environment-scope-select" aria-label="PATH 来源"><SelectValue /></SelectTrigger><SelectContent className="environment-scroll-surface"><SelectItem value="all">全部</SelectItem><SelectItem value="windowsUser">用户变量</SelectItem><SelectItem value="windowsSystem">系统变量</SelectItem></SelectContent></Select>
      <div className="environment-toolbar-actions">
        <DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="icon-button environment-toolbar-icon" title="新增 PATH 目录" aria-label="新增 PATH 目录" disabled={busy || !available.length}><Plus size={16} aria-hidden="true" /></button></DropdownMenuTrigger><DropdownMenuContent className="environment-scroll-surface" align="end">{available.map(draft => <DropdownMenuItem key={pathSourceKey(draft.source)} onSelect={() => add(draft)}>新增到{draft.source.scope === "windowsUser" ? "用户 PATH" : "系统 PATH"}</DropdownMenuItem>)}</DropdownMenuContent></DropdownMenu>
        <button type="button" className="icon-button environment-toolbar-icon" title="保存 PATH" aria-label="保存 PATH" disabled={busy || !dirty} onClick={save}>{busy ? <LoaderCircle size={16} className="is-spinning" aria-hidden="true" /> : <Save size={16} aria-hidden="true" />}</button>
      </div>
    </div></div>
    {(snapshot.truncated || snapshot.sources.some(source => source.state === "unavailable")) && <div className="environment-source-notices" role="status">{snapshot.sources.filter(source => source.state === "unavailable").map(source => <span key={pathSourceKey(source)}>{source.label}：{source.message ?? "不可用"}</span>)}{snapshot.truncated && <span>变量数量超过安全上限，当前结果已截断</span>}</div>}
    {error && <p className="environment-path-error" role="alert">{error}</p>}
    <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={reorder} accessibility={{ screenReaderInstructions: { draggable: "按空格开始排序，使用上下方向键移动，再按空格确认，Escape 取消。仅可调整同一来源内的顺序。" } }}>
      <div className="environment-table-region" ref={scroll}>
        <Table className="environment-table environment-path-table" aria-label="PATH 目录" aria-rowcount={rows.length + 1}>
          <colgroup><col className="environment-path-handle-column" /><col className="environment-table__index-column" /><col /><col className="environment-table__source-column" /><col className="environment-path-actions-column" /></colgroup>
          <TableHeader><TableRow><TableHead aria-label="拖动排序" /><TableHead>顺序</TableHead><TableHead>目录</TableHead><TableHead>来源</TableHead><TableHead>操作</TableHead></TableRow></TableHeader>
          <TableBody><SortableContext items={rows.map(row => row.entry.id)} strategy={verticalListSortingStrategy}>
            {items.map((item, position) => { const row = rows[item.index]!; const gap = item.start - (items[position - 1]?.end ?? 0); return <Fragment key={item.key}>
              {virtualized && gap > 0 && <tr className="environment-table__spacer" aria-hidden="true"><td colSpan={5} style={{ height: gap }} /></tr>}
              <PathTableRow {...row} rowIndex={item.index + 2} busy={busy} editing={editing === row.entry.id} onEdit={() => setEditing(row.entry.id)} onFinish={() => setEditing(null)} onChange={value => update(pathSourceKey(row.draft.source), entries => entries.map(entry => entry.id === row.entry.id ? { ...entry, value } : entry))} onRemove={() => { update(pathSourceKey(row.draft.source), entries => entries.filter(entry => entry.id !== row.entry.id)); setEditing(null); }} onOpenDirectory={onOpenDirectory} />
            </Fragment>; })}
            {virtualized && items.length > 0 && virtual.getTotalSize() > items[items.length - 1]!.end && <tr className="environment-table__spacer" aria-hidden="true"><td colSpan={5} style={{ height: virtual.getTotalSize() - items[items.length - 1]!.end }} /></tr>}
          </SortableContext></TableBody>
        </Table>
        {!rows.length && <div className="environment-table-empty">{query ? "没有匹配的目录，可清除搜索或切换来源" : "当前来源没有 PATH 目录，可点击右上角新增"}</div>}
      </div>
    </DndContext>
  </>;
}

function PathTableRow({ draft, entry, index, rowIndex, busy, editing, onEdit, onFinish, onChange, onRemove, onOpenDirectory }: {
  draft: PathDraft; entry: PathEntry; index: number; rowIndex: number; busy: boolean; editing: boolean;
  onEdit: () => void; onFinish: () => void; onChange: (value: string) => void; onRemove: () => void;
  onOpenDirectory: Props["onOpenDirectory"];
}) {
  const disabled = busy || !draft.source.editable || draft.original?.editable === false || draft.source.state !== "available";
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: entry.id, disabled: disabled || editing });
  const style: CSSProperties = { transform: CSS.Transform.toString(transform), transition, position: "relative", zIndex: isDragging ? 2 : undefined };
  const directory = directDirectoryValue(entry.value, draft.source.scope);
  const canOpen = !!directory;
  const initialEdit = useRef(entry.value);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { if (editing) { initialEdit.current = entry.value; input.current?.scrollIntoView({ block: "nearest" }); input.current?.focus(); input.current?.select(); } }, [editing]);
  return <TableRow ref={setNodeRef} style={style} aria-rowindex={rowIndex} data-state={editing || isDragging ? "selected" : undefined} tabIndex={disabled ? undefined : 0}
    onDoubleClick={event => { if (!disabled && !(event.target as HTMLElement).closest("button, input")) onEdit(); }}
    onKeyDown={event => { if (event.key === "Enter" && event.target === event.currentTarget && !disabled) { event.preventDefault(); onEdit(); } }}>
    <TableCell><button type="button" className="icon-button environment-drag-handle" title="拖动调整顺序；键盘按空格后使用方向键" aria-label={`调整目录 ${index + 1} 的顺序`} disabled={disabled || editing} {...attributes} {...listeners}><GripVertical size={16} aria-hidden="true" /></button></TableCell>
    <TableCell className="environment-table__index">{index + 1}</TableCell>
    <TableCell>{editing ? <input ref={input} className="environment-path-input" aria-label={`编辑目录 ${index + 1}`} value={entry.value} disabled={disabled} spellCheck={false} onChange={event => onChange(event.target.value)} onBlur={onFinish} onKeyDown={event => { if (event.key === "Enter") { event.preventDefault(); onFinish(); } if (event.key === "Escape") { event.preventDefault(); onChange(initialEdit.current); onFinish(); } }} /> : <code title={entry.value}>{entry.value || "（空目录，请双击编辑）"}</code>}</TableCell>
    <TableCell><span className="badge environment-source-tag" data-scope={draft.source.scope}>{draft.source.scope === "windowsUser" ? "用户变量" : "系统变量"}</span></TableCell>
    <TableCell><div className="environment-row-actions">
      <button type="button" className="icon-button environment-row-action" title={canOpen ? "打开目录" : "仅支持打开有效的绝对路径"} aria-label={`打开目录 ${index + 1}`} disabled={busy || !canOpen} onClick={() => { if (directory) void onOpenDirectory({ scope: draft.source.scope, distribution: draft.source.distribution, name: draft.original?.name ?? "Path" }, directory); }}><FolderOpen size={16} aria-hidden="true" /></button>
      <CopyButton animated={false} className="environment-row-action environment-copy-icon" text={entry.value} title="复制目录" aria-label={`复制目录 ${index + 1}`} disabled={busy || !entry.value || draft.original?.redacted} />
      <button type="button" className="icon-button environment-row-action" title="从 PATH 移除" aria-label={`从 PATH 移除目录 ${index + 1}`} disabled={disabled} onClick={onRemove}><ListMinus size={16} aria-hidden="true" /></button>
    </div></TableCell>
  </TableRow>;
}
