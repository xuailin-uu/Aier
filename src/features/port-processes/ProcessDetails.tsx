import { useMemo, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog } from "radix-ui";
import { BookmarkMinus, BookmarkPlus, ExternalLink } from "lucide-react";
import { toast } from "sonner";
import { commands, type PortProcessRow, type PortProcessSnapshot } from "../../lib/ipc/bindings";
import { commandData, portProcessErrorMessage } from "./ipc";
import { serviceStatusLabel } from "./model";
import type { ProcessItem } from "./process-view";

type ProcessDetailsProps = Readonly<{
  item: ProcessItem;
  snapshot: PortProcessSnapshot;
  onClose: () => void;
  onMark: (row: PortProcessRow) => void;
  busy: boolean;
}>;

async function openService(row: PortProcessRow) {
  try { await commandData(commands.openLocalService({ rowId: row.rowId })); }
  catch (error) { toast.error("无法打开服务", { description: portProcessErrorMessage(error) }); }
}

export function ProcessDetails({ item, snapshot, onClose, onMark, busy }: ProcessDetailsProps) {
  const live = useMemo(() => new Map(snapshot.rows.map(row => [row.rowId, row])), [snapshot]);
  const listeners = useMemo(() => {
    const grouped = new Map<string, PortProcessRow[]>();
    for (const entry of item.endpoints) {
      if (entry.port === null) continue;
      const existing = grouped.get(entry.processFingerprint);
      if (existing) existing.push(entry);
      else grouped.set(entry.processFingerprint, [entry]);
    }
    return grouped;
  }, [item]);
  const [body, setBody] = useState<HTMLDivElement | null>(null);
  const windowed = item.members.length > 20;
  const virtual = useVirtualizer({
    count: item.members.length, getScrollElement: () => body, enabled: windowed,
    getItemKey: index => item.members[index]!.processFingerprint, estimateSize: () => 108, overscan: 3,
  });
  const entries = windowed ? virtual.getVirtualItems() : item.members.map((_, index) => ({ index, start: 0 }));
  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay"/>
      <Dialog.Content className="dialog-content workspace-dialog process-details system-scroll-surface">
        <Dialog.Title>{item.row.applicationName || item.row.processName}</Dialog.Title>
        <Dialog.Description>{item.row.sourceLabel} · {item.members.length} 个进程 · {item.row.executablePath ?? item.row.processName}</Dialog.Description>
        <div className="process-details-body" ref={setBody}>
          <div style={windowed ? { height: virtual.getTotalSize(), position: "relative" } : undefined}>
            {entries.map(({ index, start }) => {
              const row = item.members[index]!;
              return <section key={row.processFingerprint} data-index={index}
                ref={windowed ? virtual.measureElement : undefined}
                style={windowed ? { position: "absolute", insetInline: 0, top: start } : undefined}>
                <strong>{row.pid === null ? row.containerId : `PID ${row.pid}`} · {row.processName}</strong>
                {row.projectPath && <code>{row.projectPath}</code>}
                {row.command && <code>{row.command}</code>}
                {listeners.get(row.processFingerprint)?.map(entry => {
                  const endpoint = live.get(entry.rowId);
                  if (!endpoint) return <span key={entry.rowId}>端口信息已变化</span>;
                  const label = endpoint.developmentMarked ? "取消开发端口标记" : "标记为开发端口";
                  return <div className="process-endpoint" key={entry.rowId}>
                    <span>{endpoint.protocol?.toUpperCase()} {endpoint.port} · {endpoint.bindAddresses.join("、")} · {serviceStatusLabel(endpoint)}
                      {endpoint.conflict && <span className="process-conflict">{endpoint.conflict.reason}</span>}</span>
                    <button type="button" className="icon-button" aria-label={label} title={label} disabled={busy} onClick={() => onMark(endpoint)}>
                      {endpoint.developmentMarked ? <BookmarkMinus size={16}/> : <BookmarkPlus size={16}/>}
                    </button>
                    {endpoint.localUrl && <button type="button" className="icon-button" title={endpoint.localUrl} aria-label="打开本地服务"
                      onClick={() => void openService(endpoint)}><ExternalLink size={16}/></button>}
                  </div>;
                })}
                {row.usage.establishedTcp !== null && <span>已建立 TCP 连接 {row.usage.establishedTcp}{row.usage.establishedTcp > 32 && "（仅显示前 32 条）"}</span>}
                {snapshot.tcpEndpoints[row.processFingerprint]?.map((address, index) => <code key={index}>{address}</code>)}
              </section>;
            })}
          </div>
        </div>
        <div className="dialog-actions"><Dialog.Close className="button button--secondary">关闭</Dialog.Close></div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
