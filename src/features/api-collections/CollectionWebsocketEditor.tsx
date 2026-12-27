import * as Tabs from "../../components/ui/ResponsiveTabs";
import type { OpenCollectionSecret } from "./CollectionSecretDialog";
import { CollectionVariableInput } from "./CollectionVariableEditor";
import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog, ToggleGroup } from "radix-ui";
import { FileInput, Info, Radio, Send, Square, X } from "lucide-react";
import { toast } from "sonner";
import { CopyButton, ResizableHandle, ResizablePanel, ResizablePanelGroup, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CollectionSocketPosition, type CollectionDefinition, type CollectionWsConfiguration, type CollectionWsFormat, type CollectionWsSession } from "../../lib/ipc/bindings";
import { collectionData, collectionError, type CollectionPanelSection } from "./api";
import { CollectionKeyValueTable } from "./CollectionKeyValueTable";
import { collectionSize } from "./http-api";

const CodeEditor = lazy(() => import("./CollectionVariableEditor").then(module => ({ default: module.CollectionVariableEditor })));
const noop = () => undefined;
const formats: Record<CollectionWsFormat, string> = { text: "text", json: "JSON", xml: "XML", binaryBase64: "Binary (Base64)", binaryHex: "Binary (Hex)", binaryFile: "Binary (File)" };
export const collectionWsLabels = { connecting: "连接中", connected: "已连接", closing: "断开中", disconnected: "已断开", failed: "连接失败" } as const;
function report(error: unknown) { if (error && typeof error === "object" && "code" in error && ["collection.request_cancelled", "collection.channel_closed", "collection.closing"].includes(String(error.code))) return; toast.error(collectionError(error)); }
type MessagePosition = {
  initial: CollectionSocketPosition | null;
  onPosition: (position: CollectionSocketPosition) => void;
  visible: boolean;
};
type Props = MessagePosition & { definition: CollectionDefinition; owner: string; session: CollectionWsSession | undefined; section: CollectionPanelSection; onSection: (value: CollectionPanelSection) => void; onChange: (definition: CollectionDefinition) => void; canChange: (definition: CollectionDefinition) => boolean; onSave: () => void; onConnect: () => Promise<unknown>; onDisconnect: () => Promise<unknown>; onSecret: OpenCollectionSecret; followReason: string; problem: boolean; onReconnect: () => void; releasing: boolean };

export function CollectionWebsocketEditor(props: Props) {
  const { definition, owner, session } = props;
  const [pending, setPending] = useState(false);
  const inFlight = useRef(false);
  const alive = useRef(true);
  useEffect(() => {alive.current=true;return () => { alive.current = false; };}, []);
  const websocket = definition.websocket;
  const active = !!session && ["connecting", "connected", "closing"].includes(session.state);
  const frozen = active || pending || props.releasing;
  const section = ["parameters", "headers"].includes(props.section) ? props.section : "message";
  const change = (value: CollectionWsConfiguration) => props.onChange({ ...definition, websocket: value });
  const file = useMutation({ mutationFn: () => collectionData(commands.pickApiCollectionWsFile(owner, definition.node.id)), gcTime: 0, onSuccess: value => { if (value && websocket) change({ ...websocket, message: { ...websocket.message, file: value } }); }, onError: report });
  useWorkspaceLease("/api", pending || file.isPending, "pending");
  const action = async (send: boolean) => {
    if (inFlight.current || !websocket) return;
    inFlight.current = true; setPending(true);
    try {
      if (send && session) await collectionData(commands.sendApiCollectionWebsocket({ ownerId: owner, sessionId: session.sessionId, messageId: crypto.randomUUID(), message: { format: websocket.message.format, content: websocket.message.format === "binaryFile" ? "" : websocket.message.text[websocket.message.format], file: websocket.message.format === "binaryFile" ? websocket.message.file : null } }));
      else if (active) await props.onDisconnect(); else await props.onConnect();
    } catch (error) { report(error); }
    finally { inFlight.current = false; if (alive.current) setPending(false); }
  };
  if (!websocket) return <div className="collection-empty" role="status">无法读取 WebSocket 配置，请重新打开接口。</div>;
  const message = websocket.message;
  const source = message.format === "binaryFile" ? "" : message.text[message.format];
  return <>
    <form className="collection-request-address collection-http-address collection-ws-address" onSubmit={event => { event.preventDefault(); void action(false); }}><span className="collection-ws-method">WS</span><label className="field-label collection-url-label"><span className="sr-only">WebSocket URL</span><CollectionVariableInput aria-label="WebSocket URL" placeholder="ws:// 或 wss://" value={definition.url} maxLength={8192} disabled={frozen} onValueChange={url => props.onChange({ ...definition, url })} /></label>
      <button type="button" className="icon-button collection-follow" aria-label="跟随调试" aria-pressed={websocket.followDebug} disabled={frozen || !websocket.followDebug && !!props.followReason} title={props.followReason || "跟随调试"} onClick={() => change({ ...websocket, followDebug: !websocket.followDebug })}><Radio size={16} /></button>
      {props.problem ? <button type="button" className="button button--primary" onClick={props.onReconnect}>重新连接</button> : <button type="submit" className="button button--primary" aria-label={active ? "断开 WebSocket" : "连接 WebSocket"} disabled={!owner || pending || props.releasing || session?.state === "closing" || !active && websocket.followDebug && !!props.followReason}>{active ? <Square size={15} /> : <Send size={15} />}{active ? "断开" : "连接"}</button>}
    </form>
    <ResizablePanelGroup className="collection-http-panels" orientation="horizontal"><ResizablePanel defaultSize="50%" minSize="28%"><div className="collection-http-request collection-ws-request"><Tabs.Root className="collection-configuration" value={section} onValueChange={value => props.onSection(value as CollectionPanelSection)}><div className="collection-config-tabbar"><Tabs.List variant="underline" aria-label="WebSocket 请求配置"><Tabs.Trigger value="message">消息</Tabs.Trigger><Tabs.Trigger value="parameters">参数 ({definition.configuration.parameters.filter(row => row.enabled).length})</Tabs.Trigger><Tabs.Trigger value="headers">请求头 ({definition.configuration.headers.filter(row => row.enabled).length})</Tabs.Trigger></Tabs.List></div>
      <Tabs.Content value="message"><div className="collection-config-toolbar"><Select value={message.format} disabled={file.isPending} onValueChange={value => change({ ...websocket, message: { ...message, format: value as CollectionWsFormat } })}><SelectTrigger aria-label="WebSocket 消息类型"><SelectValue /></SelectTrigger><SelectContent>{Object.entries(formats).map(([value, label]) => <SelectItem key={value} value={value}>{label}</SelectItem>)}</SelectContent></Select><span className="collection-spacer" /><button type="button" className="button button--primary" aria-label="发送 WebSocket 消息" disabled={session?.state !== "connected" || pending || file.isPending || message.format === "binaryFile" && !message.file} onClick={() => void action(true)}><Send size={14} />发送消息</button></div>
        {message.format === "binaryFile" ? <div className="collection-body-file collection-ws-file"><button type="button" className="button button--primary" disabled={!owner || file.isPending} onClick={() => file.mutate()}><FileInput size={14} />{message.file ? "更换文件" : "选择文件"}</button><span>{message.file ? `${message.file.name} · ${collectionSize(message.file.size)}` : "选择最多 1 MiB 的本地文件"}</span></div> : <div className="collection-body-editor collection-ws-editor"><Suspense fallback={<div className="collection-empty">正在加载编辑器…</div>}><CodeEditor appearance="document" key={`${definition.node.id}-${message.format}`} ariaLabel="WebSocket 消息内容" fileName={`message.${message.format === "json" ? "json" : message.format === "xml" ? "xml" : "txt"}`} initialValue={source} onSave={props.onSave} maxLength={2 * 1024 * 1024} acceptChange={value => { const next = { ...websocket, message: { ...message, text: { ...message.text, [message.format]: value } } }; return Object.values(next.message.text).reduce((bytes, text) => bytes + new TextEncoder().encode(text).length, 0) <= 2 * 1024 * 1024 && props.canChange({ ...definition, websocket: next }); }} onLimitExceeded={() => toast.warning("消息草稿合计最多 2 MiB，发送后最多 1 MiB。")} onChange={value => change({ ...websocket, message: { ...message, text: { ...message.text, [message.format]: value } } })} /></Suspense></div>}
      </Tabs.Content>
      <Tabs.Content value="parameters"><fieldset className="collection-ws-handshake-fields" disabled={frozen}><CollectionKeyValueTable disabled={frozen} kind="parameters" rows={definition.configuration.parameters} onChange={parameters => props.onChange({ ...definition, configuration: { ...definition.configuration, parameters } })} onSecret={props.onSecret} /></fieldset>{frozen && <p className="collection-default-automatic">连接期间参数已冻结，断开后可修改。</p>}</Tabs.Content>
      <Tabs.Content value="headers"><fieldset className="collection-ws-handshake-fields" disabled={frozen}><CollectionKeyValueTable disabled={frozen} kind="headers" rows={definition.configuration.headers} onChange={headers => props.onChange({ ...definition, configuration: { ...definition.configuration, headers } })} onSecret={props.onSecret} /></fieldset>{frozen && <p className="collection-default-automatic">连接期间请求头已冻结，断开后可修改。</p>}</Tabs.Content>
    </Tabs.Root></div></ResizablePanel><ResizableHandle /><ResizablePanel defaultSize="50%" minSize="28%"><WebsocketMessages key={session?.sessionId ?? "idle"} owner={owner} session={session}
      visible={props.visible} initial={props.initial?.sessionId === session?.sessionId ? props.initial : null} onPosition={props.onPosition} /></ResizablePanel></ResizablePanelGroup>
  </>;
}

function WebsocketMessages({ owner, session, visible, initial, onPosition }: MessagePosition & { owner: string; session: CollectionWsSession | undefined }) {
  const client = useQueryClient();
  const [before, setBefore] = useState<number | null>(initial?.before ?? null);
  const [selected, setSelected] = useState(initial?.selected ?? 0);
  const [mode, setMode] = useState(initial?.mode ?? "text");
  const [handshake, setHandshake] = useState(false);
  const scroll = useRef<HTMLDivElement>(null);
  const offset = useRef(initial?.offset ?? 0);
  useWorkspaceTabLease("/api", handshake);
  const sessionId = session?.sessionId;
  useLayoutEffect(() => {
    if (sessionId) onPosition({ sessionId, before, selected, mode, get offset() { return offset.current; } });
  }, [sessionId, before, selected, mode, onPosition]);
  const page = useQuery({ queryKey: ["collection-ws", "messages", owner, session?.sessionId, before], queryFn: () => collectionData(commands.listApiCollectionWsMessages({ ownerId: owner, sessionId: session!.sessionId, beforeSequence: before, limit: 100 })), enabled: visible && !!owner && !!session, gcTime: 0, retry: false });
  useEffect(() => { if (visible && session) void client.invalidateQueries({ queryKey: ["collection-ws", "messages", owner, session.sessionId] }); }, [visible, client, owner, session?.sessionId, session?.version]);
  const rows = page.data?.items ?? [];
  const row = rows.find(row => row.sequence === selected) ?? rows[0];
  const binary = row?.frame === "binary" || row?.frame === "ping" || row?.frame === "pong";
  const view = binary ? mode === "base64" ? "base64" : "hex" : "text";
  const content = useQuery({ queryKey: ["collection-ws", "content", owner, session?.sessionId, row?.sequence, view], queryFn: () => collectionData(commands.getApiCollectionWsContent({ ownerId: owner, sessionId: session!.sessionId, sequence: row!.sequence, format: view })), enabled: visible && !!owner && !!session && !!row, gcTime: 0, retry: false });
  const detail = useQuery({ queryKey: ["collection-ws", "handshake", owner, session?.sessionId], queryFn: () => collectionData(commands.getApiCollectionWsHandshake(owner, session!.sessionId)), enabled: visible && handshake && !!owner && !!session, gcTime: 0, retry: false });
  const virtual = useVirtualizer({ enabled: visible, initialOffset: () => offset.current, count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 5 });
  const items = virtual.getVirtualItems();
  if (!visible) return null;
  const raw = content.data?.text ?? content.data?.hex ?? content.data?.base64 ?? "";
  const display = view === "hex" ? raw.replace(/(.{32})/g, "$1\n") : raw;
  const headers = detail.data?.headers.map(row => `${row.name}: ${row.value}`).join("\n") ?? "";
  return <section className="collection-http-response collection-ws-response" aria-label="WebSocket 消息记录"><div className="collection-response-summary" aria-live="polite"><strong>{session ? collectionWsLabels[session.state] : "尚未连接"}</strong>{session && <><span>发送 {session.sentMessages}</span><span>接收 {session.receivedMessages}</span><span>保留 {session.retainedMessages} 条 · {collectionSize(session.retainedBytes)}</span>{session.droppedMessages > 0 && <span>已淘汰 {session.droppedMessages} 条</span>}</>}<span className="collection-spacer" /><button type="button" className="icon-button" aria-label="查看 WebSocket 握手" disabled={!session || session.state === "connecting"} onClick={() => setHandshake(true)}><Info size={15} /></button></div>
    {session?.error && <p className="collection-ws-problem" role="status">{session.error.message}</p>}
    <div className="collection-response-tools"><button type="button" disabled={before === null} onClick={() => { setBefore(null); setSelected(0); }}>最新消息</button><button type="button" disabled={!page.data?.nextBefore} onClick={() => { setBefore(page.data?.nextBefore ?? null); setSelected(0); }}>更早消息</button>{page.error && <span role="status">{collectionError(page.error)}</span>}</div>
    <div ref={scroll} onScroll={event => { if (visible) offset.current = event.currentTarget.scrollTop; }} className="collection-ws-message-list"><Table stickyHeader aria-label="WebSocket 收发消息"><TableHeader><TableRow><TableHead>方向</TableHead><TableHead>类型</TableHead><TableHead>大小</TableHead><TableHead>内容预览</TableHead></TableRow></TableHeader><TableBody>{items[0] && items[0].start > 0 && <TableRow className="collection-grid-spacer" aria-hidden="true" style={{ height: items[0].start }}><TableCell colSpan={4} /></TableRow>}{items.map(item => { const value = rows[item.index]; return value && <TableRow key={value.sequence} className="collection-ws-message-row" aria-selected={value.sequence === row?.sequence} onClick={() => setSelected(value.sequence)} style={{ height: item.size }}><TableCell><button type="button" className="collection-ws-open" aria-label={`查看消息 ${value.sequence}`} aria-pressed={value.sequence === row?.sequence} onClick={() => setSelected(value.sequence)} title={new Date(value.timestamp).toLocaleString()}>{value.direction === "sent" ? "发送" : "接收"}</button></TableCell><TableCell>{value.frame}</TableCell><TableCell>{collectionSize(value.bytes)}</TableCell><TableCell className="collection-ws-preview" title={value.preview}>{value.preview || "空消息"}</TableCell></TableRow>; })}{items.at(-1) && virtual.getTotalSize() > items.at(-1)!.end && <TableRow className="collection-grid-spacer" aria-hidden="true" style={{ height: virtual.getTotalSize() - items.at(-1)!.end }}><TableCell colSpan={4} /></TableRow>}</TableBody></Table></div>
    <div className="collection-response-tools">{binary && <ToggleGroup.Root className="ui-segments" type="single" value={view} onValueChange={value => { if (value) setMode(value); }} aria-label="二进制消息视图"><ToggleGroup.Item value="hex">Hex</ToggleGroup.Item><ToggleGroup.Item value="base64">Base64</ToggleGroup.Item></ToggleGroup.Root>}{row && <span>{new Date(row.timestamp).toLocaleTimeString()} · #{row.sequence}</span>}{row?.redacted && <span>已隐藏凭据</span>}<span className="collection-spacer" /><CopyButton iconOnly aria-label="复制消息内容" title="复制消息内容" text={raw} idleLabel="复制消息内容" disabled={!content.data} /></div>
    <div className="collection-response-content collection-ws-message-content">{content.error ? <div className="collection-empty" role="status">{collectionError(content.error)}</div> : row && content.data ? <Suspense fallback={<div className="collection-empty">正在加载编辑器…</div>}><CodeEditor key={`${session?.sessionId}-${row.sequence}-${view}`} readOnly appearance="document" ariaLabel="WebSocket 消息预览" fileName={view === "text" && raw.trim().startsWith("<") ? "message.xml" : view === "text" && /^[{[]/.test(raw.trim()) ? "message.json" : "message.txt"} initialValue={display} onChange={noop} onSave={noop} maxLength={4 * 1024 * 1024} historyDepth={0} /></Suspense> : <div className="collection-empty">{row ? "正在读取消息…" : "连接后在此查看收发消息"}</div>}</div>
    <Dialog.Root open={handshake} onOpenChange={setHandshake}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content collection-ws-handshake"><div className="collection-config-toolbar"><Dialog.Title>WebSocket 握手</Dialog.Title><span className="collection-spacer" /><button type="button" className="icon-button" aria-label="关闭 WebSocket 握手" onClick={() => setHandshake(false)}><X size={16} /></button></div><Dialog.Description>握手响应头与本次请求前脚本输出。</Dialog.Description>{detail.error ? <p role="status">{collectionError(detail.error)}</p> : detail.data ? <><pre>{headers}</pre>{detail.data.scriptOutput && <div className="collection-script-editor"><Suspense fallback={null}><CodeEditor readOnly appearance="document" ariaLabel="WebSocket 握手脚本输出" initialValue={detail.data.scriptOutput} fileName="output.txt" onChange={noop} onSave={noop} maxLength={65536} historyDepth={0} /></Suspense></div>}</> : <p>正在读取握手…</p>}<div className="dialog-actions"><button type="button" className="button button--secondary" onClick={() => setHandshake(false)}>关闭</button></div></Dialog.Content></Dialog.Portal></Dialog.Root>
  </section>;
}
