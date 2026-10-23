import { useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Cable, Pencil, Plug, Plus, TerminalSquare, Trash2 } from "lucide-react";
import { ContextMenu, ContextMenuTrigger, ContextMenuContent, ContextMenuItem, Table, TableHeader, TableHead, TableBody, TableRow, TableCell } from "../../components/ui";
import type { DatabaseConnectionView } from "../../lib/ipc/bindings";
import { databaseEngines } from "./database-engines";

type Props = {
  connections: DatabaseConnectionView[]; selectedId: string | null; pending: boolean;
  onSelect: (connection: DatabaseConnectionView) => void; onCreate: () => void;
  onConnect: (connection: DatabaseConnectionView) => void; onEdit: (connection: DatabaseConnectionView) => void;
  onDelete: (connection: DatabaseConnectionView) => void; onCommandLine: (connection: DatabaseConnectionView) => void;
};
function dateText(value: string | null) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString("zh-CN", { hour12: false });
}
export function ConnectionOverview({ connections, selectedId, pending, onSelect, onCreate, onConnect, onEdit, onDelete, onCommandLine }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: connections.length, getItemKey: (index) => connections[index]?.id ?? index, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 5 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0, bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  return <section className="database-connections-overview" aria-label="我的连接">
    <div className="database-connections-overview__heading"><strong>我的连接</strong><button className="icon-button" aria-label="新建连接" title="新建连接" disabled={pending} onClick={onCreate}><Plus size={16} /></button></div>
    <div className="database-results__scroll" ref={scroll}><Table><TableHeader><TableRow>{["连接", "连接类型", "延迟", "创建日期", "更新日期", "备注"].map((name) => <TableHead key={name}>{name}</TableHead>)}</TableRow></TableHeader><TableBody>
      {top > 0 && <TableRow aria-hidden="true"><TableCell colSpan={6} style={{ height: top, padding: 0 }} /></TableRow>}
      {items.map(({ index }) => { const connection = connections[index]; if (!connection) return null; const engine = databaseEngines[connection.config.engine]; return <ContextMenu key={connection.id}><ContextMenuTrigger asChild><TableRow data-state={selectedId === connection.id ? "selected" : undefined} onClick={() => onSelect(connection)} onDoubleClick={() => { if (!pending && connection.state === "disconnected") onConnect(connection); }}>
        <TableCell><button className="database-connections-overview__name" onClick={() => onSelect(connection)}><img src={engine.icon} width={18} height={18} alt="" aria-hidden="true" /><span>{connection.config.name}</span></button></TableCell>
        <TableCell>{engine.label}</TableCell><TableCell title={connection.config.engine === "sqlite" ? "本地文件，无网络延迟" : "最近连接建立时的测量值"}>{connection.state === "connected" && typeof connection.latencyMs === "number" ? `${connection.latencyMs} ms` : "—"}</TableCell><TableCell>{dateText(connection.createdAt)}</TableCell><TableCell>{dateText(connection.updatedAt)}</TableCell><TableCell title={connection.config.note}>{connection.config.note || "—"}</TableCell>
      </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu"><ContextMenuItem disabled={pending || connection.state !== "disconnected" && connection.state !== "failed"} onSelect={() => onConnect(connection)}><Plug size={14} />连接</ContextMenuItem><ContextMenuItem disabled={pending} onSelect={() => onCommandLine(connection)}><TerminalSquare size={14} />命令行界面</ContextMenuItem><ContextMenuItem disabled={pending} onSelect={() => onEdit(connection)}><Pencil size={14} />编辑连接</ContextMenuItem><ContextMenuItem disabled={pending} variant="destructive" onSelect={() => onDelete(connection)}><Trash2 size={14} />删除连接</ContextMenuItem></ContextMenuContent></ContextMenu>; })}
      {bottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={6} style={{ height: bottom, padding: 0 }} /></TableRow>}
    </TableBody></Table>{connections.length === 0 && <div className="database-table-data__empty" role="status"><Cable size={40} strokeWidth={1.5} aria-hidden="true" /><strong>暂无连接</strong><span>新建连接后将在这里显示</span></div>}</div>
  </section>;
}
