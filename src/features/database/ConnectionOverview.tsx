import { useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Cable, Database, Search, X, MoreHorizontal, Pencil, Plug, Plus, RefreshCw, TerminalSquare, Trash2 } from "lucide-react";
import { ContextMenu, ContextMenuTrigger, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, Select, SelectTrigger, SelectValue, SelectContent, SelectItem, Table, TableHeader, TableHead, TableBody, TableRow, TableCell } from "../../components/ui";
import type { DatabaseConnectionView } from "../../lib/ipc/bindings";
import { databaseEngines } from "./database-engines";

type Props = {
  connections: DatabaseConnectionView[]; selectedId: string | null; pending: boolean;
  onSelect: (connection: DatabaseConnectionView) => void; onCreate: () => void; onRefresh: () => void;
  onConnect: (connection: DatabaseConnectionView) => void; onEdit: (connection: DatabaseConnectionView) => void;
  onDelete: (connection: DatabaseConnectionView) => void; onCommandLine: (connection: DatabaseConnectionView) => void;
};
function dateText(value: string | null) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString("zh-CN", { hour12: false });
}
export function ConnectionOverview({ connections, selectedId, pending, onSelect, onCreate, onRefresh, onConnect, onEdit, onDelete, onCommandLine }: Props) {
  const [engineFilter, setEngineFilter] = useState("all");
  const [search, setSearch] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const searchButton = useRef<HTMLButtonElement>(null);
  const filtered = useMemo(() => {
    const needle = search.trim().toLocaleLowerCase();
    return connections.filter(({ config }) => (engineFilter === "all" || config.engine === engineFilter)
      && (!needle || [config.name, config.host, config.username, config.note, databaseEngines[config.engine].label].some((text) => text.toLocaleLowerCase().includes(needle))));
  }, [connections, engineFilter, search]);
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: filtered.length, getItemKey: (index) => filtered[index]?.id ?? index, getScrollElement: () => scroll.current, estimateSize: () => 52, overscan: 6 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0, bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  function resetScroll() { if (scroll.current) scroll.current.scrollTop = 0; }
  function actions(connection: DatabaseConnectionView, dropdown: boolean) {
    const Item = dropdown ? DropdownMenuItem : ContextMenuItem;
    const Separator = dropdown ? DropdownMenuSeparator : ContextMenuSeparator;
    return <><Item disabled={pending || connection.state !== "disconnected" && connection.state !== "failed"} onSelect={() => onConnect(connection)}><Plug size={16} />连接</Item><Item disabled={pending} onSelect={() => onCommandLine(connection)}><TerminalSquare size={16} />命令行界面</Item><Item disabled={pending} onSelect={() => onEdit(connection)}><Pencil size={16} />编辑连接</Item><Separator /><Item disabled={pending} variant="destructive" onSelect={() => onDelete(connection)}><Trash2 size={16} />删除连接</Item></>;
  }
  return <section className="database-connections-overview" aria-label="我的连接">
    <header className="database-connections-overview__heading"><h1>我的连接</h1>
      <div className="database-connections-overview__toolbar">
        <button type="button" className="button button--primary" disabled={pending} onClick={onCreate}><Plus size={16} />新建连接</button>
        <div className="database-connections-overview__filters">
          {searchOpen && <label className="search-field database-connections-overview__search"><Search size={16} aria-hidden="true" /><input autoFocus type="search" aria-label="搜索我的连接" placeholder="搜索连接或备注" value={search} maxLength={256} onChange={(event) => { setSearch(event.target.value); resetScroll(); }} onKeyDown={(event) => { if (event.key === "Escape") { setSearchOpen(false); setSearch(""); resetScroll(); searchButton.current?.focus(); } }} /></label>}
          <button ref={searchButton} type="button" className="icon-button" aria-label={searchOpen ? "关闭连接搜索" : "搜索连接"} title={searchOpen ? "关闭搜索" : "搜索连接"} aria-expanded={searchOpen} onClick={() => { setSearchOpen(!searchOpen); if (searchOpen) { setSearch(""); resetScroll(); } }}>{searchOpen ? <X size={16} /> : <Search size={16} />}</button>
          <button type="button" className="icon-button" aria-label="刷新我的连接" title="刷新" disabled={pending} onClick={onRefresh}><RefreshCw size={16} /></button>
          <Select value={engineFilter} onValueChange={(value) => { setEngineFilter(value); resetScroll(); }}><SelectTrigger aria-label="筛选连接类型"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="all"><span className="database-connection-type"><Database size={18} />全部类型</span></SelectItem>{Object.entries(databaseEngines).map(([value, engine]) => <SelectItem key={value} value={value}><span className="database-connection-type"><img src={engine.icon} width={18} height={18} alt="" />{engine.label}</span></SelectItem>)}</SelectContent></Select>
        </div>
      </div>
    </header>
    <div className="database-connections-overview__table" ref={scroll}><Table><colgroup><col className="database-connections-overview__connection-column" /><col className="database-connections-overview__type-column" /><col className="database-connections-overview__latency-column" /><col className="database-connections-overview__date-column" /><col className="database-connections-overview__date-column" /><col className="database-connections-overview__note-column" /><col className="database-connections-overview__actions-column" /></colgroup><TableHeader><TableRow>{["连接", "连接类型", "延迟", "创建日期", "更新日期", "备注"].map((name) => <TableHead key={name}>{name}</TableHead>)}<TableHead aria-label="操作" /></TableRow></TableHeader><TableBody>
      {top > 0 && <TableRow className="database-connections-overview__spacer" aria-hidden="true"><TableCell colSpan={7} style={{ height: top, padding: 0 }} /></TableRow>}
      {items.map(({ index }) => { const connection = filtered[index]; if (!connection) return null; const engine = databaseEngines[connection.config.engine]; return <ContextMenu key={connection.id}><ContextMenuTrigger asChild><TableRow className="database-connections-overview__row" data-index={index} ref={virtual.measureElement} style={{ height: 52 }} tabIndex={pending ? -1 : 0} data-state={selectedId === connection.id ? "selected" : undefined} onClick={() => { if (!pending) onSelect(connection); }} onDoubleClick={(event) => { if (!(event.target instanceof Element && event.target.closest("button")) && !pending && (connection.state === "disconnected" || connection.state === "failed")) onConnect(connection); }} onKeyDown={(event) => { if (event.target !== event.currentTarget || pending) return; if (event.key === "Enter" || event.key === " ") { event.preventDefault(); onSelect(connection); } }}>
        <TableCell><button type="button" className="database-connections-overview__name" title={connection.config.name} disabled={pending} onClick={() => onSelect(connection)}><img src={engine.icon} width={18} height={18} alt="" aria-hidden="true" /><span>{connection.config.name}</span></button></TableCell>
        <TableCell>{engine.label}</TableCell><TableCell title={connection.config.engine === "sqlite" ? "本地文件，无网络延迟" : "最近连接建立时的测量值"}>{connection.state === "connected" && typeof connection.latencyMs === "number" ? `${connection.latencyMs} ms` : "—"}</TableCell><TableCell title={dateText(connection.createdAt)}>{dateText(connection.createdAt)}</TableCell><TableCell title={dateText(connection.updatedAt)}>{dateText(connection.updatedAt)}</TableCell><TableCell title={connection.config.note}>{connection.config.note || "—"}</TableCell>
        <TableCell onClick={(event) => event.stopPropagation()}><DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="icon-button" aria-label={`${connection.config.name} 更多`} title="更多" disabled={pending}><MoreHorizontal size={16} /></button></DropdownMenuTrigger><DropdownMenuContent className="database-object-menu" align="end">{actions(connection, true)}</DropdownMenuContent></DropdownMenu></TableCell>
      </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu">{actions(connection, false)}</ContextMenuContent></ContextMenu>; })}
      {bottom > 0 && <TableRow className="database-connections-overview__spacer" aria-hidden="true"><TableCell colSpan={7} style={{ height: bottom, padding: 0 }} /></TableRow>}
    </TableBody></Table>{filtered.length === 0 && <div className="database-table-data__empty" role="status"><Cable size={24} strokeWidth={1.5} aria-hidden="true" /><strong>{connections.length ? "没有匹配的连接" : "暂无连接"}</strong><span>{connections.length ? "请调整搜索或连接类型筛选" : "新建连接后将在这里显示"}</span></div>}</div>
  </section>;
}
