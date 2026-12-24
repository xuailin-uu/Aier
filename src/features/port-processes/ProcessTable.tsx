import { type CSSProperties, Fragment, useMemo, useRef, useState } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { AppWindow, ArrowDown, ArrowUp, ChevronRight, Copy, FolderOpen, SquareX } from "lucide-react";
import { toast } from "sonner";
import {
  ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger,
  Table, TableBody, TableCell, TableHead, TableHeader, TableRow,
} from "../../components/ui";
import { commands, type PortProcessSnapshot, type ProcessUsage } from "../../lib/ipc/bindings";
import { commandData, portProcessErrorMessage } from "./ipc";
import { bytes, columns, heat, type ProcessItem, type ProcessSort, type SortKey } from "./process-view";

type ProcessTableProps = Readonly<{
  fields: SortKey[];
  widths: Partial<Record<SortKey, number>>;
  onResize: (key: SortKey, width: number) => void;
  snapshot: PortProcessSnapshot;
  items: ProcessItem[];
  trafficRate: number | null;
  sort: ProcessSort;
  onSort: (sort: ProcessSort) => void;
  onExpand: (id: string) => void;
  expanded: ReadonlySet<string>;
  onDetails: (item: ProcessItem) => void;
  onStop: (item: ProcessItem) => void;
  menu: string | null;
  onMenu: (id: string | null) => void;
  busy: boolean;
}>;

const hints: Partial<Record<SortKey, string>> = {
  name: "双击或按 Enter 查看端口、连接与进程详情",
  cpuPercent: "按逻辑处理器数量归一化，表头仅统计有采样的进程",
  memoryBytes: "表头为 Windows 内存使用率，行内为工作集",
  readBytesPerSecond: "Windows 进程读取字节速率，含文件、网络及设备，不等于物理磁盘吞吐量",
  writeBytesPerSecond: "Windows 进程写入字节速率，含文件、网络及设备，不等于物理磁盘吞吐量",
  ioBytesPerSecond: "进程读取、写入和其他 I/O 字节速率之和",
  gpuPercent: "按进程最繁忙的 GPU 引擎统计，表头取最大值",
  networkBytesPerSecond: "表头为网卡总收发速率，行内仅统计 Windows 已提供扩展数据的稳定 TCP 连接",
  port: "监听和绑定的本地 TCP / UDP 端口",
  establishedTcp: "已建立的 TCP 连接数，双击进程查看连接地址",
};

function formatUsage(key: keyof ProcessUsage, value: number | null) {
  if (value === null) return "—";
  if (key === "cpuPercent" || key === "gpuPercent") return value.toFixed(1) + "%";
  if (key === "establishedTcp") return String(value);
  return bytes(value, key !== "memoryBytes");
}

function totals(snapshot: PortProcessSnapshot, trafficRate: number | null) {
  const rows = [...new Map(snapshot.rows.map(row => [row.processFingerprint, row])).values()];
  const values = new Map<SortKey, string>();
  for (const [key] of columns) {
    if (key === "name" || key === "pid" || key === "source" || key === "port") continue;
    if (key === "networkBytesPerSecond") {
      values.set(key, bytes(trafficRate, true));
      continue;
    }
    if (key === "memoryBytes" && snapshot.memoryLoadPercent !== null) {
      values.set(key, Math.round(snapshot.memoryLoadPercent) + "%");
      continue;
    }
    const samples = rows.flatMap(row => row.usage[key] ?? []);
    const value = samples.length === 0 ? null : key === "gpuPercent" ? Math.max(...samples) : samples.reduce((a,b) => a+b, 0);
    values.set(key, formatUsage(key, value));
  }
  return { count: rows.length, values };
}

async function reveal(item: ProcessItem) {
  const { rowId, processFingerprint } = item.row;
  try { await commandData(commands.openProcessLocation({ rowId, processFingerprint })); }
  catch (error) { toast.error("无法打开文件位置", { description: portProcessErrorMessage(error) }); }
}

async function copyName(name: string) {
  try { await navigator.clipboard.writeText(name); toast.success("名称已复制"); }
  catch { toast.error("未能复制名称，请检查剪贴板权限"); }
}

const fullHeat: Record<keyof ProcessUsage, number> = {
  cpuPercent: 20, memoryBytes: 2 * 1024 ** 3, readBytesPerSecond: 10 * 1024 ** 2,
  writeBytesPerSecond: 10 * 1024 ** 2, ioBytesPerSecond: 20 * 1024 ** 2,
  gpuPercent: 40, networkBytesPerSecond: 1024 ** 2, establishedTcp: 100,
};

const defaultWidths: Record<SortKey, number> = {
  name: 304, pid: 80, port: 144, cpuPercent: 80, memoryBytes: 110,
  readBytesPerSecond: 110, writeBytesPerSecond: 110, ioBytesPerSecond: 110,
  gpuPercent: 80, networkBytesPerSecond: 110, establishedTcp: 80, source: 112,
};
const labels = new Map<SortKey, string>(columns);

export function ProcessTable({ fields, widths, onResize, snapshot, trafficRate, items, sort, onSort, expanded, onExpand, onDetails, onStop, menu, onMenu, busy }: ProcessTableProps) {
  const scroll = useRef<HTMLDivElement>(null);
  const [selected, select] = useState<string | null>(null);
  const icons = useMemo(() => new Map(snapshot.applicationIcons.map(icon => [icon.key, icon.dataUrl])), [snapshot]);
  const summary = useMemo(() => totals(snapshot, trafficRate), [snapshot, trafficRate]);
  const visible = items.reduce((n, item) => n + (item.child ? 0 : item.members.length), 0);
  const drag = useRef<{ x: number; width: number } | null>(null);
  const widthOf = (key: SortKey) => widths[key] ?? defaultWidths[key];
  const tableWidth = fields.reduce((sum, key) => sum + widthOf(key), 0);
  const virtual = useVirtualizer({
    count: items.length, getScrollElement: () => scroll.current,
    estimateSize: () => 36, getItemKey: index => items[index]!.id, overscan: 8,
    scrollPaddingStart: 60,
    rangeExtractor: range => {
      const indices = defaultRangeExtractor(range);
      const owner = menu === null ? -1 : items.findIndex(item => item.id === menu);
      return owner < 0 || indices.includes(owner) ? indices : [...indices, owner].sort((a, b) => a - b);
    },
  });
  const virtualItems = virtual.getVirtualItems();
  const bottom = virtual.getTotalSize() - (virtualItems.at(-1)?.end ?? 0);
  const spacer = (height: number) => height > 0 &&
    <tr aria-hidden="true" className="process-spacer"><td colSpan={fields.length} style={{ height }} /></tr>;

  return <div ref={scroll} className="process-scroll">
    <Table stickyHeader className="process-table" style={{ width: tableWidth, "--process-name-width": `${widthOf("name")}px` } as CSSProperties} aria-label="进程与连接" aria-rowcount={items.length + 1}>
      <TableHeader><TableRow>
        {fields.map(key => {
          const label = labels.get(key);
          const width = widthOf(key);
          const minimum = key === "name" ? 144 : 60;
          return <TableHead key={key} data-field={key} style={{ width }}
            aria-sort={sort.key === key ? (sort.descending ? "descending" : "ascending") : undefined}>
            <button type="button" title={hints[key] ?? label} onClick={() => {
              onSort({ key, descending: key === sort.key ? !sort.descending : key !== "name" && key !== "source" && key !== "pid" && key !== "port" });
              if (scroll.current) scroll.current.scrollTop = 0;
            }}>
              <strong>{key === "name" ? <>{summary.count} 个进程{summary.count > visible && `（${summary.count - visible} 个隐藏）`}</> : summary.values.get(key)}</strong>
              <span>{label}{key === sort.key && (sort.descending ? <ArrowDown size={13}/> : <ArrowUp size={13}/>)}</span>
            </button>
            <span role="separator" aria-orientation="vertical" tabIndex={0} className="process-resize"
              aria-label={`调整${label}列宽`} aria-valuemin={minimum} aria-valuenow={width}
              title="拖动调整列宽，双击恢复默认"
              onDoubleClick={() => onResize(key, defaultWidths[key])}
              onKeyDown={event => {
                if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
                event.preventDefault();
                onResize(key, Math.max(minimum, width + (event.key === "ArrowRight" ? 8 : -8)));
              }}
              onPointerDown={event => {
                if (event.button !== 0 || !event.isPrimary) return;
                event.currentTarget.setPointerCapture(event.pointerId);
                drag.current = { x: event.clientX, width };
              }}
              onPointerMove={event => {
                if (!drag.current || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
                onResize(key, Math.max(minimum, Math.round(drag.current.width + event.clientX - drag.current.x)));
              }}
              onLostPointerCapture={() => { drag.current = null; }}
            />
          </TableHead>;
        })}
      </TableRow></TableHeader>
      <TableBody>
        {virtualItems.map(({index, start}, position) => {
          const item = items[index]!;
          const { row, members, id } = item;
          const grouped = members.length > 1;
          const icon = row.applicationIconKey && icons.get(row.applicationIconKey);
          const title = row.applicationName || row.processName;
          const name = item.group ? title : row.processName;
          const active = selected === id;
          return <Fragment key={id}>
            {spacer(start - (virtualItems[position - 1]?.end ?? 0))}
            <ContextMenu onOpenChange={open => { if (open) select(id); onMenu(open ? id : null); }}>
              <ContextMenuTrigger asChild>
                <TableRow data-state={active ? "selected" : undefined} aria-selected={active} aria-rowindex={index + 2}
                  data-child={item.child || undefined} tabIndex={0} onClick={() => select(id)}
                  onDoubleClick={() => onDetails(item)} onKeyDown={event => {
                    if (event.target !== event.currentTarget) return;
                    if (event.key === "Enter") onDetails(item);
                    if (event.key === " " && grouped) { event.preventDefault(); onExpand(id); }
                  }}>
                  {fields.map(key => {
                    if (key === "name") return <TableCell key={key} data-field={key} title={[title, row.executablePath ?? row.processName, row.projectPath].filter(Boolean).join("\n")}>
                      <div className="process-name">
                        {grouped ? <button type="button" className="icon-button" aria-label={`${expanded.has(id) ? "折叠" : "展开"}${title}`}
                          aria-expanded={expanded.has(id)} onDoubleClick={event => event.stopPropagation()}
                          onClick={event => { event.stopPropagation(); onExpand(id); }}><ChevronRight size={14}/></button>
                          : <span className="process-indent" />}
                        {icon ? <img src={icon} alt="" draggable={false} /> : <AppWindow size={17} aria-hidden="true" />}
                        <span className="process-title">{title}</span>
                        {grouped && <span className="process-count">{members.length}</span>}
                        {title !== row.processName && <span className="process-exe">{row.processName}</span>}
                      </div>
                    </TableCell>;
                    if (key === "pid") return <TableCell key={key} data-field={key}>{grouped ? "" : row.pid ?? row.containerId?.slice(0, 8) ?? "—"}</TableCell>;
                    if (key === "port") return <TableCell key={key} title={item.ports}>
                      {item.ports ? <button className="process-ports" type="button" onDoubleClick={e => e.stopPropagation()}
                        onClick={() => onDetails(item)}>{item.ports}</button> : "—"}</TableCell>;
                    if (key === "source") return <TableCell key={key} title={row.sourceLabel}>{row.sourceLabel}</TableCell>;
                    const value = item.usage[key];
                    return <TableCell key={key} data-heat={heat(value, fullHeat[key])}
                      data-muted={value === null || value === 0 || undefined}
                      title={value === null ? "暂无有效采样或数据源不支持" : formatUsage(key, value)
                        + (grouped && members.some(member => member.usage[key] === null) ? "（仅统计有数据的进程）" : "")}>
                      {formatUsage(key, value)}
                    </TableCell>;
                  })}
                </TableRow>
              </ContextMenuTrigger>
              <ContextMenuContent className="system-scroll-surface">
                <ContextMenuItem variant="destructive" disabled={busy || members.some(m => !m.actions.forceSupported)}
                  onSelect={() => onStop(item)}><SquareX size={15}/>{item.group ? "结束全部进程" : "结束进程"}</ContextMenuItem>
                <ContextMenuItem disabled={row.sourceKind !== "windows" || !row.executablePath || row.pid === null}
                  onSelect={() => void reveal(item)}><FolderOpen size={15}/>打开文件位置</ContextMenuItem>
                <ContextMenuItem onSelect={() => void copyName(name)}><Copy size={15}/>复制名称“{name}”</ContextMenuItem>
              </ContextMenuContent>
            </ContextMenu>
          </Fragment>;
        })}
        {spacer(bottom)}
      </TableBody>
    </Table>
    {!items.length && <div className="process-state" role="status">没有匹配的进程，请调整搜索或筛选条件</div>}
  </div>;
}
