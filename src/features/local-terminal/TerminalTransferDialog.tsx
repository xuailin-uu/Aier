import { Channel } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { ToggleGroup, ToggleGroupItem } from "../../components/ui";
import { commands, type TerminalTransferProtocol } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";

const protocols = {
  Xmodem: "XMODEM",
  Xmodem1K: "XMODEM-1K",
  Ymodem: "YMODEM",
} satisfies Record<TerminalTransferProtocol, string>;

export function TerminalTransferDialog({ sessionId, onClose, onSent }: {
  sessionId: string;
  onClose: () => void;
  onSent: () => void;
}) {
  const [protocol, setProtocol] = useState<TerminalTransferProtocol>("Ymodem");
  const [receive, setReceive] = useState(true);
  const [state, setState] = useState<"ready" | "picking" | "running" | "stopping" | "done">("ready");
  const [message, setMessage] = useState("");
  const [bytes, setBytes] = useState(0);
  const active = useRef<Channel<number | null> | null>(null);
  const busy = state === "picking" || state === "running" || state === "stopping";
  const batch = protocol === "Ymodem";
  useEffect(() => () => {
    if (active.current) {
      active.current = null;
      void commands.cancelTerminalTransfer(sessionId);
    }
  }, [sessionId]);

  async function start() {
    if (active.current) return;
    setMessage("");
    setState("picking");
    setBytes(0);
    const channel = new Channel<number | null>();
    active.current = channel;
    channel.onmessage = (count) => {
      if (active.current !== channel) return;
      setState((previous) => previous === "picking" ? "running" : previous);
      setBytes(count ?? 0);
    };
    try {
      const result = await commandData(commands.transferTerminalFile(sessionId, protocol, receive, channel));
      if (active.current !== channel) return;
      if (result === null) {
        setState("ready");
        return;
      }
      setState("done");
      setMessage((receive ? "已保存到 " : "已发送 ") + result);
      if (!receive) onSent();
    } catch (error) {
      if (active.current !== channel) return;
      setMessage(errorMessage(error));
      setState("ready");
    } finally {
      if (active.current === channel) active.current = null;
    }
  }

  async function close() {
    if (!active.current) return onClose();
    if (state === "stopping") return;
    setState("stopping");
    try {
      await commandData(commands.cancelTerminalTransfer(sessionId));
    } catch (error) {
      if (active.current) {
        setMessage(errorMessage(error));
        setState("running");
      }
    }
  }

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open) void close(); }}>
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
            <Dialog.Close className="icon-button" aria-label="关闭" disabled={busy}><X size={16} /></Dialog.Close>
          </div>
          <div className="terminal-transfer__body">
            协议
            <ToggleGroup type="single" aria-label="协议" value={protocol} disabled={busy || state === "done"}
              onValueChange={(value) => { if (Object.hasOwn(protocols, value)) setProtocol(value as TerminalTransferProtocol); }}>
              {Object.entries(protocols).map(([value, label]) => (
                <ToggleGroupItem key={value} value={value}>{label}</ToggleGroupItem>
              ))}
            </ToggleGroup>
            方向
            <ToggleGroup type="single" aria-label="方向" value={receive ? "receive" : "send"} disabled={busy || state === "done"}
              onValueChange={(value) => { if (value) setReceive(value === "receive"); }}>
              <ToggleGroupItem value="send">发送</ToggleGroupItem>
              <ToggleGroupItem value="receive">接收</ToggleGroupItem>
            </ToggleGroup>
            {receive && !batch && <small>保存为 xmodem.bin，重名自动编号。协议未提供文件长度，末块填充会保留。</small>}
            <div role="status">
              {state === "picking" && "等待选择本地位置…"}
              {state === "running" && (bytes ? (receive ? "已接收 " : "已发送 ") + bytes.toLocaleString() + " 字节" : "等待对端传输…")}
              {state === "stopping" && "正在取消…"}
              {message}
            </div>
          </div>
          <div className="dialog-actions">
            {state === "done" ? <Dialog.Close className="button button--primary">完成</Dialog.Close> : <>
              <button type="button" className="button button--secondary" disabled={state === "stopping"} onClick={() => void close()}>取消</button>
              <button type="button" className="button button--primary" disabled={busy} onClick={() => void start()}>{busy ? "传输中…" : "开始"}</button>
            </>}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
