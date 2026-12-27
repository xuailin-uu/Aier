import { Dialog } from "radix-ui";
import { useEffect, useRef, useState } from "react";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { ToggleGroup, ToggleGroupItem } from "../../components/ui";
import { commands, type TerminalTransferProtocol, type TerminalTransferSnapshot } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import { type TransferObserver, transferActive } from "./terminal-transfer";
import { useTerminalVisibility } from "./use-terminal-visibility";

const protocols = {
  Xmodem: "XMODEM",
  Xmodem1K: "XMODEM-1K",
  Ymodem: "YMODEM",
} satisfies Record<TerminalTransferProtocol, string>;

export function TerminalTransferDialog({ sessionId, observer, onClose, onSent }: {
  observer: TransferObserver;
  sessionId: string;
  onClose: () => void;
  onSent: () => void;
}) {
  const [protocol, setProtocol] = useState<TerminalTransferProtocol>("Ymodem");
  const [receive, setReceive] = useState(true);
  const showing = useTerminalVisibility();
  const [snapshot, setSnapshot] = useState<TerminalTransferSnapshot | null>(null);
  const [reading, setReading] = useState(true);
  const [disconnected, setDisconnected] = useState(false);
  const [message, setMessage] = useState("");
  const [starting, setStarting] = useState(false);
  const launching = useRef(false);
  const busy = transferActive(snapshot) || starting;
  const state = starting ? "picking" : snapshot?.status.kind;
  const bytes = BigInt(snapshot?.bytes ?? 0);
  const batch = protocol === "Ymodem";
  const transferId = busy ? snapshot?.transferId : undefined;

  useEffect(() => {
    if (!showing || !reading) return;
    let current = true;
    void commandData(commands.getTerminalTransfer(sessionId)).then((latest) => {
      if (!current) return;
      const value = observer.restore(latest);
      if (value) {
        setProtocol(value.protocol);
        setReceive(value.receive);
        setSnapshot(value);
      } else {
        setSnapshot(null);
      }
      setMessage("");
      setDisconnected(false);
      setReading(false);
    }).catch((error: unknown) => {
      if (!current) return;
      setMessage(errorMessage(error));
      setDisconnected(true);
      setReading(false);
    });
    return () => { current = false; };
  }, [observer, reading, sessionId, showing]);

  useEffect(() => {
    if (!showing || !transferId || disconnected || reading) return;
    return observer.watch(sessionId, transferId, setSnapshot, (error) => {
      setMessage(errorMessage(error));
      setDisconnected(true);
    });
  }, [disconnected, observer, reading, sessionId, showing, transferId]);

  useEffect(() => {
    if (showing && snapshot && observer.claimSent(snapshot)) onSent();
  }, [observer, onSent, showing, snapshot]);

  async function start() {
    if (disconnected) return setReading(true);
    if (busy || reading || launching.current) return;
    launching.current = true;
    setSnapshot(null);
    setMessage("");
    setStarting(true);
    try {
      setSnapshot(await commandData(commands.transferTerminalFile(sessionId, protocol, receive)));
    } catch (error) {
      setMessage(errorMessage(error));
      setDisconnected(true);
    } finally {
      setStarting(false);
      launching.current = false;
    }
  }

  async function close() {
    if (!busy) return onClose();
    if (state === "stopping" || !transferId) return;
    try {
      await commandData(commands.cancelTerminalTransfer(sessionId, transferId));
    } catch (error) {
      setMessage(errorMessage(error));
      setDisconnected(true);
    }
  }

  if (!showing) return null;
  const done = state === "completed";
  const locked = busy || done || reading || disconnected;
  const status = snapshot?.status;

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content terminal-dialog terminal-transfer" onInteractOutside={(event) => event.preventDefault()}>
          <div className="dialog-heading">
            <div>
              <Dialog.Title>文件传输</Dialog.Title>
              <Dialog.Description>
                请先在对端运行 <code>{receive ? (batch ? "sb 文件名" : "sx 文件名") : (batch ? "rb" : "rx 文件名")}</code>，再点“开始”选择{receive ? "本地保存目录" : "要发送的本地文件"}。
              </Dialog.Description>
            </div>
            <DialogCloseButton aria-label="关闭" disabled={busy} />
          </div>
          <div className="terminal-transfer__body">
            协议
            <ToggleGroup type="single" aria-label="协议" value={protocol} disabled={locked}
              onValueChange={(value) => { if (Object.hasOwn(protocols, value)) setProtocol(value as TerminalTransferProtocol); }}>
              {Object.entries(protocols).map(([value, label]) => (
                <ToggleGroupItem key={value} value={value}>{label}</ToggleGroupItem>
              ))}
            </ToggleGroup>
            方向
            <ToggleGroup type="single" aria-label="方向" value={receive ? "receive" : "send"} disabled={locked}
              onValueChange={(value) => { if (value) setReceive(value === "receive"); }}>
              <ToggleGroupItem value="send">发送</ToggleGroupItem>
              <ToggleGroupItem value="receive">接收</ToggleGroupItem>
            </ToggleGroup>
            {receive && !batch && <small>保存为 xmodem.bin，重名自动编号。协议未提供文件长度，末块填充会保留。</small>}
            <div role="status">
              {reading && "正在读取进度…"}
              {status?.kind === "completed" && (receive ? "已保存到 " : "已发送 ") + status.location}
              {status?.kind === "failed" && status.error.message}
              {status?.kind === "cancelled" && "已取消"}
              {state === "picking" && "等待选择本地位置…"}
              {state === "running" && (bytes ? (receive ? "已接收 " : "已发送 ") + bytes.toLocaleString() + " 字节" : "等待对端传输…")}
              {state === "stopping" && "正在取消…"}
              {message}
            </div>
          </div>
          <div className="dialog-actions">
            {done ? <Dialog.Close className="button button--primary">完成</Dialog.Close> : <>
              <button type="button" className="button button--secondary" disabled={starting || state === "stopping"} onClick={() => void close()}>取消</button>
              <button type="button" className="button button--primary" disabled={reading || (busy && !disconnected)} onClick={() => void start()}>{disconnected ? "重新读取" : busy ? "传输中…" : "开始"}</button>
            </>}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
