import { useLayoutEffect } from "react";
import { useWorkspaceActivity, useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useVirtualScrollPosition } from "../../lib/use-virtual-scroll-position";
import type { ExplorerHandoff } from "../../lib/ipc/bindings";
import { shouldContinue } from "./locations";
import { useEffect, useCallback, useMemo, useRef, useState } from "react";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronUp, CircleAlert, RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import {
  ConfirmDialog,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "../../components/ui";
import { commands, type RecycleBinAction, type RecycleBinItem } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { formatFileSize, formatModifiedAt } from "./model";

const columns = [
  ["name", "名称"],
  ["originalLocation", "原位置"],
  ["deletedAt", "删除日期"],
  ["sizeBytes", "大小"],
] as const;
type Column = (typeof columns)[number][0];
type Pending = { items: RecycleBinItem[]; action: RecycleBinAction; all: boolean };
const rowHeight = 44;
const queryKey = ["file-manager-recycle"];

export function RecycleBin({ position }: { position: ExplorerHandoff }) {
  const active = useWorkspaceActivity();
  const [state] = useState(() => position.recycle ?? {
    sort: "deletedAt", descending: true, selectedId: null, offset: 0,
  });
  const client = useQueryClient();
  const [sort, setSort] = useState<{ key: Column; descending: boolean }>({ key: state.sort as Column, descending: state.descending });
  const [selectedId, select] = useState<string | null>(state.selectedId);
  const [dialog, setDialog] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  useWorkspaceLease("/files/explorer", busy, "pending");
  useWorkspaceTabLease("/files/explorer", !busy && !!dialog);
  useLayoutEffect(() => {
    Object.assign(state, { selectedId, sort: sort.key, descending: sort.descending });
    position.recycle = state;
  }, [position, selectedId, sort, state]);
  const locked = useRef(false);
  const scroll = useRef<HTMLDivElement>(null);
  const bin = useInfiniteQuery({
    enabled: active,
    queryKey: [...queryKey, sort],
    initialPageParam: { version: null as string | null, offset: 0 },
    queryFn: ({pageParam}) => fileCommandData(commands.recyclePage(pageParam.version, pageParam.offset, sort.key, sort.descending)),
    getNextPageParam: ([version, total], _, prev) => prev.offset + 500 < total ? { version, offset: prev.offset + 500 } : undefined,
    retry: false, gcTime: 0, refetchOnWindowFocus: false,
  });
  const items = useMemo(() => bin.data?.pages.flatMap(page => page[2]) ?? [], [bin.data]);
  const totalItems = bin.data?.pages[0]?.[1] ?? 0;
  async function confirmAll(action: RecycleBinAction) {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    try {
      const all = await fileCommandData(commands.listRecycleBin());
      if (all.length) setDialog({ action, items: all, all: true });
    } catch (error) { toast.error(fileErrorMessage(error)); }
    finally { locked.current = false; setBusy(false); }
  }
  const selected = useMemo(() => items.find((item) => item.id === selectedId), [items, selectedId]);
  const summary = useMemo(() => {
    const count = items.length + " / " + totalItems + " 个项目";
    if (items.length < totalItems) return count;
    if (!items.some((item) => item.sizeBytes !== null)) return count;
    const total = items.reduce((bytes, row) => bytes + (row.sizeBytes ?? 0), 0);
    const incomplete = items.some((item) => item.sizeBytes === null);
    return count + (incomplete ? "，已知大小 " : "，共 ") + formatFileSize(total);
  }, [items, totalItems]);
  const itemKey = useCallback((index: number) => items[index]?.id ?? index, [items]);
  const virtual = useVirtualizer({
    enabled: active,
    count: items.length,
    getScrollElement: () => scroll.current,
    estimateSize: () => rowHeight,
    getItemKey: itemKey,
    overscan: 8,
  });
  useVirtualScrollPosition(scroll, active && !!items.length, items.length, state.offset, offset => { state.offset = offset; });
  const visible = virtual.getVirtualItems();
  const end = (virtual.range?.endIndex ?? -1) + 1;
  useEffect(() => {
    if (active && bin.hasNextPage && !bin.isFetching && !bin.isError && shouldContinue(end, items.length))
      void bin.fetchNextPage({cancelRefetch:false});
  }, [active, bin, end, items.length]);
  const top = visible[0]?.start ?? 0;
  const bottom = virtual.getTotalSize() - (visible.at(-1)?.end ?? 0);

  async function apply(change: Pending) {
    if (locked.current || !change.items.length) return;
    locked.current = true;
    setBusy(true);
    try {
      await fileCommandData(
        commands.changeRecycleBin({
          ids: change.items.map((item) => item.id),
          action: change.action,
          confirmed: change.all || change.action === "purge",
        }),
      );
      toast.success(change.action === "restore" ? "已还原到原位置" : "已永久删除");
    } catch (error) {
      toast.error(fileErrorMessage(error));
    } finally {
      // Shell operations can complete partially. Always read back the actual bin.
      await Promise.all(
        [queryKey, ["file-manager-directory"], ["file-manager-drives"], ["file-manager-wsl-space"]].map((key) =>
          client.invalidateQueries({ queryKey: key }),
        ),
      );
      select(null);
      setDialog(null);
      locked.current = false;
      setBusy(false);
    }
  }

  const restore = (item: RecycleBinItem) => void apply({ action: "restore", items: [item], all: false });
  const purge = (item: RecycleBinItem) => setDialog({ action: "purge", items: [item], all: false });
  const disabled = busy || bin.isFetching || bin.isError;
  const isPurge = dialog?.action === "purge";
  const subject = dialog?.all ? "回收站中的 " + dialog.items.length + " 个项目" : "“" + dialog?.items[0]?.name + "”";
  return (
    <section className="fm-recycle" aria-label="回收站文件" aria-busy={busy || bin.isFetching}>
      <header className="fm-bin-toolbar">
        <span role="status">
          {busy ? "正在处理…" : bin.isPending ? "正在读取…" : bin.isError ? "读取失败" : summary}
        </span>
        <div>
          <button disabled={disabled || !selected} onClick={() => selected && restore(selected)}>
            <RotateCcw />
            还原
          </button>
          <button className="fm-danger" disabled={disabled || !selected} onClick={() => selected && purge(selected)}>
            <Trash2 />
            永久删除
          </button>
          <span className="fm-divider" />
          <button disabled={disabled || !items.length} onClick={() => void confirmAll("restore")}>
            <RotateCcw />
            全部还原
          </button>
          <button
            className="fm-danger"
            disabled={disabled || !items.length}
            onClick={() => void confirmAll("purge")}
          >
            <Trash2 />
            清空回收站
          </button>
        </div>
      </header>
      {bin.isError ? (
        <div className="empty-panel file-entry-state file-entry-state--error" role="alert">
          <CircleAlert size={24} />
          <strong>无法读取回收站</strong>
          <span>{fileErrorMessage(bin.error)}</span>
          <button className="button button--secondary" onClick={() => void bin.refetch()}>
            重试
          </button>
        </div>
      ) : !bin.isPending && !items.length ? (
        <div className="empty-panel file-entry-state">
          <Trash2 size={24} />
          <strong>回收站为空</strong>
        </div>
      ) : (
        <div className="fm-bin-scroll" ref={scroll}>
          <Table stickyHeader className="fm-bin-table" aria-label="回收站项目">
            <TableHeader>
              <TableRow>
                {columns.map(([key, title]) => (
                  <TableHead
                    key={key}
                    aria-sort={sort.key === key ? (sort.descending ? "descending" : "ascending") : "none"}
                  >
                    <button
                      onClick={() => {
                        setSort({
                          key,
                          descending: key === sort.key ? !sort.descending : key === "deletedAt" || key === "sizeBytes",
                        });
                        if (scroll.current) scroll.current.scrollTop = 0;
                      }}
                    >
                      {title}
                      {sort.key === key && (sort.descending ? <ChevronDown size={14} /> : <ChevronUp size={14} />)}
                    </button>
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {top > 0 && (
                <tr aria-hidden>
                  <td colSpan={4} style={{ height: top }} />
                </tr>
              )}
              {visible.map((v) => {
                const item = items[v.index];
                if (!item) return null;
                return (
                  <ContextMenu key={item.id}>
                    <ContextMenuTrigger asChild onContextMenu={() => select(item.id)}>
                      <TableRow
                        className="split-pane-list-item"
                        tabIndex={0}
                        aria-selected={selectedId === item.id}
                        onClick={() => select(item.id)}
                        onKeyDown={(event) => {
                          if (event.key === " " || event.key === "Enter") {
                            event.preventDefault();
                            select(item.id);
                          }
                          if (event.key === "Delete" && !disabled) {
                            event.preventDefault();
                            purge(item);
                          }
                        }}
                      >
                        <TableCell title={item.name}>
                          <div>
                            <FileManagerIcon entry={item} />
                            <span>{item.name}</span>
                          </div>
                        </TableCell>
                        <TableCell title={item.originalLocation}>{item.originalLocation}</TableCell>
                        <TableCell>{formatModifiedAt(item.deletedAt)}</TableCell>
                        <TableCell>{formatFileSize(item.sizeBytes)}</TableCell>
                      </TableRow>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="file-manager-scroll-surface">
                      <ContextMenuItem disabled={disabled} onSelect={() => restore(item)}>
                        <RotateCcw size={14} />
                        还原
                      </ContextMenuItem>
                      <ContextMenuSeparator />
                      <ContextMenuItem variant="destructive" disabled={disabled} onSelect={() => purge(item)}>
                        <Trash2 size={14} />
                        永久删除
                      </ContextMenuItem>
                    </ContextMenuContent>
                  </ContextMenu>
                );
              })}
              {bottom > 0 && (
                <tr aria-hidden>
                  <td colSpan={4} style={{ height: bottom }} />
                </tr>
              )}
            </TableBody>
          </Table>
        </div>
      )}
      <ConfirmDialog
        open={!!dialog}
        title={isPurge ? (dialog?.all ? "清空回收站" : "永久删除") : "全部还原"}
        description={
          isPurge
            ? "确定要永久删除" + subject + "吗？此操作无法撤销。"
            : "将" + subject + "还原到原位置？同名项目不会被覆盖。"
        }
        confirmLabel={isPurge ? "永久删除" : "全部还原"}
        confirmVariant={isPurge ? "destructive" : "primary"}
        pending={busy}
        onOpenChange={(open) => {
          if (!open) setDialog(null);
        }}
        onConfirm={async () => {
          if (dialog) await apply(dialog);
        }}
      />
    </section>
  );
}
