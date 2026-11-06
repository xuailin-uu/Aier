import { Fragment, useRef, useState } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { FolderOpen, MoreHorizontal, Pencil, Trash2 } from "lucide-react";
import {
  CopyButton, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger,
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger,
  Table, TableBody, TableCell, TableHead, TableHeader, TableRow,
} from "../../components/ui";
import type { EnvironmentVariableRow } from "../../lib/ipc/bindings";
import { directDirectoryValue } from "./model";

type Props = {
  rows: EnvironmentVariableRow[];
  busy: boolean;
  searching: boolean;
  onEdit: (row: EnvironmentVariableRow) => void;
  onDelete: (row: EnvironmentVariableRow) => void;
  onOpenDirectory: (row: EnvironmentVariableRow, directory: string) => Promise<void>;
  onActionFocus: (element: HTMLElement) => void;
};

export function EnvironmentVariablesTable({ rows, busy, searching, onEdit, onDelete, onOpenDirectory, onActionFocus }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  const [menuRowId, setMenuRowId] = useState<string | null>(null);
  const virtualized = rows.length > 20;
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroll.current,
    estimateSize: () => 48,
    getItemKey: index => rows[index]!.rowId,
    overscan: 6,
    enabled: virtualized,
    rangeExtractor: range => {
      const indices = defaultRangeExtractor(range);
      const openIndex = menuRowId === null ? -1 : rows.findIndex(row => row.rowId === menuRowId);
      // Keep a menu's owner mounted while the rest of the table scrolls.
      return openIndex < 0 || indices.includes(openIndex) ? indices : [...indices, openIndex].sort((a, b) => a - b);
    },
  });
  const items = virtualized ? virtual.getVirtualItems() : rows.map((row, index) => ({ index, key: row.rowId, start: index * 48, end: (index + 1) * 48 }));
  const setMenuOpen = (id: string, open: boolean) => setMenuRowId(current => open ? id : current === id ? null : current);
  return <div className="environment-table-region" ref={scroll}>
    <Table className="environment-table" aria-label="普通环境变量" aria-rowcount={rows.length + 1}>
      <colgroup><col className="environment-table__index-column" /><col className="environment-table__name-column" /><col /><col className="environment-table__source-column" /><col className="environment-table__actions-column" /></colgroup>
      <TableHeader><TableRow aria-rowindex={1}><TableHead scope="col">序号</TableHead><TableHead scope="col">变量</TableHead><TableHead scope="col">值</TableHead><TableHead scope="col">来源</TableHead><TableHead scope="col">操作</TableHead></TableRow></TableHeader>
      <TableBody>
        {items.map((item, position) => {
          const row = rows[item.index]!;
          const directory = directDirectoryValue(row.value, row.scope);
          const gap = item.start - (items[position - 1]?.end ?? 0);
          const menuProps = { directory, busy, editable: row.editable, onOpenDirectory: () => { if (directory) void onOpenDirectory(row, directory); }, onEdit: () => onEdit(row), onDelete: () => onDelete(row) };
          return <Fragment key={item.key}>
            {virtualized && gap > 0 && <tr className="environment-table__spacer" aria-hidden="true"><td colSpan={5} style={{ height: gap }} /></tr>}
            <ContextMenu onOpenChange={open => setMenuOpen(row.rowId, open)}>
              <ContextMenuTrigger asChild>
                <TableRow aria-rowindex={item.index + 2} data-row-id={row.rowId} data-state={menuRowId === row.rowId ? "selected" : undefined}
                  tabIndex={row.editable && !busy ? 0 : undefined}
                  onDoubleClick={event => { if (!busy && row.editable && !(event.target as HTMLElement).closest("button")) { onActionFocus(event.currentTarget); onEdit(row); } }}
                  onKeyDown={event => { if (event.target === event.currentTarget && event.key === "Enter" && !busy && row.editable) { onActionFocus(event.currentTarget); onEdit(row); } }}
                  onContextMenu={event => { const button = event.currentTarget.querySelector<HTMLButtonElement>(".environment-row-more"); if (button) onActionFocus(button); }}>
                  <TableCell className="environment-table__index">{item.index + 1}</TableCell>
                  <TableCell><strong title={row.name}>{row.name}</strong></TableCell>
                  <TableCell><code title={row.value}>{row.value || <span className="environment-empty-value">（空值）</span>}</code></TableCell>
                  <TableCell><span className="badge environment-source-tag" data-scope={row.scope}>{row.scope === "windowsUser" ? "用户变量" : "系统变量"}</span></TableCell>
                  <TableCell><div className="environment-row-actions">
                    <button className="icon-button environment-row-action" type="button" title="打开目录" aria-label={`打开 ${row.name} 的目录`} disabled={busy || !directory} onClick={() => { if (directory) void onOpenDirectory(row, directory); }}><FolderOpen size={16} aria-hidden="true" /></button>
                    <CopyButton animated={false} className="environment-row-action environment-copy-icon" text={`${row.name}=${row.value}`} title="复制 变量=值" aria-label={`复制 ${row.name}：变量=值`} disabled={busy || row.redacted} />
                    <DropdownMenu onOpenChange={open => setMenuOpen(row.rowId, open)}>
                      <DropdownMenuTrigger asChild>
                        <button className="icon-button environment-row-more" type="button" title={`${row.name}：更多操作（也可右键此行）`} aria-label={`${row.name} 的更多操作`} disabled={busy} onFocus={event => onActionFocus(event.currentTarget)}>
                          <MoreHorizontal size={16} aria-hidden="true" />
                        </button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent className="environment-scroll-surface" align="end" aria-label={`${row.name} 的操作`}><VariableMenuItems kind="dropdown" {...menuProps} /></DropdownMenuContent>
                    </DropdownMenu>
                  </div></TableCell>
                </TableRow>
              </ContextMenuTrigger>
              <ContextMenuContent className="environment-scroll-surface" aria-label={`${row.name} 的操作`}><VariableMenuItems kind="context" {...menuProps} /></ContextMenuContent>
            </ContextMenu>
          </Fragment>;
        })}
        {virtualized && items.length > 0 && virtual.getTotalSize() > items[items.length - 1]!.end && <tr className="environment-table__spacer" aria-hidden="true"><td colSpan={5} style={{ height: virtual.getTotalSize() - items[items.length - 1]!.end }} /></tr>}
      </TableBody>
    </Table>
    {rows.length === 0 && <div className="environment-table-empty">{searching ? "没有匹配的普通环境变量，可清除搜索或切换范围" : "当前范围没有普通环境变量，可新建变量或打开 Path 管理"}</div>}
  </div>;
}

function VariableMenuItems({ kind, directory, busy, editable, onOpenDirectory, onEdit, onDelete }: {
  kind: "context" | "dropdown";
  directory: string | null;
  busy: boolean;
  editable: boolean;
  onOpenDirectory: () => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const Item = kind === "context" ? ContextMenuItem : DropdownMenuItem;
  const Separator = kind === "context" ? ContextMenuSeparator : DropdownMenuSeparator;
  return <>
    {directory && <Item disabled={busy} onSelect={onOpenDirectory}><FolderOpen size={14} aria-hidden="true" />打开目录</Item>}
    <Item disabled={busy || !editable} onSelect={onEdit}><Pencil size={14} aria-hidden="true" />编辑</Item>
    <Separator />
    <Item variant="destructive" disabled={busy || !editable} onSelect={onDelete}><Trash2 size={14} aria-hidden="true" />删除</Item>
  </>;
}
