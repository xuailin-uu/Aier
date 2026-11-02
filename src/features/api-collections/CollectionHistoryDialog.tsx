import { lazy, Suspense, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog, Tabs } from "radix-ui";
import { Clock, RefreshCw, X } from "lucide-react";
import { CopyButton, ResizableHandle, ResizablePanel, ResizablePanelGroup, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CollectionHistoryDetail, type CollectionHttpHeader } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { collectionHttpLabels } from "./http-api";

const noop = () => undefined;
const CodeEditor = lazy(async () => ({ default: (await import("../../components/editors/TextCodeEditor")).TextCodeEditor }));
function HistoryContent({ collectionId }: { collectionId: string }) {
  const [offset, setOffset] = useState(0);
  const [selected, setSelected] = useState("");
  const page = useQuery({ queryKey: ["api-collections", "history", collectionId, offset], queryFn: () => collectionData(commands.listApiCollectionHistory({ collectionId, offset, limit: 25 })), gcTime: 0, retry: false });
  return <><div className="collection-history-tools"><span>{page.data?.total ?? 0} 条记录</span><button type="button" className="icon-button" aria-label="刷新历史" disabled={page.isFetching} onClick={() => void page.refetch()}><RefreshCw size={16} /></button><span className="collection-spacer" /><button type="button" className="button button--secondary" disabled={offset === 0 || page.isFetching} onClick={() => { setSelected(""); setOffset(value => Math.max(0, value - 25)); }}>上一页</button><button type="button" className="button button--secondary" disabled={page.data?.nextOffset == null || page.isFetching} onClick={() => { if (page.data?.nextOffset != null) { setSelected(""); setOffset(page.data.nextOffset); } }}>下一页</button></div>
    {page.error ? <p role="status">{collectionError(page.error)}</p> : <div className="collection-history-list"><Table aria-label="集合请求历史"><TableHeader><TableRow><TableHead>接口</TableHead><TableHead>结果</TableHead><TableHead>时间 / 耗时</TableHead></TableRow></TableHeader><TableBody>{page.data?.items.map(item => <TableRow key={item.id} data-selected={item.id === selected}><TableCell><button type="button" className="collection-history-open" aria-label={`查看历史 ${item.name}`} onClick={() => setSelected(item.id)}>{item.method} {item.name}<small>{item.target}</small></button></TableCell><TableCell>{item.status ?? collectionHttpLabels[item.state]}</TableCell><TableCell>{new Date(item.startedAt).toLocaleString()}<small>{item.durationMs} ms</small></TableCell></TableRow>)}</TableBody></Table>{!page.isPending && !page.data?.total && <p>暂无历史记录</p>}</div>}
    <CollectionHistoryDetailView collectionId={collectionId} id={selected} />
  </>;
}
export function CollectionHistoryDialog({ collectionId }: { collectionId: string }) {
  const [open, setOpen] = useState(false);
  return <Dialog.Root open={open} onOpenChange={setOpen}><Dialog.Trigger asChild><button type="button" className="icon-button" title="集合请求历史" aria-label="集合请求历史"><Clock size={16} /></button></Dialog.Trigger><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content collection-history-dialog"><div className="collection-history-tools"><Dialog.Title>集合请求历史</Dialog.Title><span className="collection-spacer" /><Dialog.Close asChild><button type="button" className="icon-button" aria-label="关闭历史"><X size={16} /></button></Dialog.Close></div><Dialog.Description>按集合保存终态记录，凭据字段隐藏，正文按上限预览。</Dialog.Description>{open && <HistoryContent key={collectionId} collectionId={collectionId} />}<div className="dialog-actions"><Dialog.Close asChild><button type="button" className="button button--secondary">关闭</button></Dialog.Close></div></Dialog.Content></Dialog.Portal></Dialog.Root>;
}

export function CollectionHistoryDetailView({ collectionId, id: selected, layout = "dialog" }: { collectionId: string; id: string; layout?: "dialog" | "workspace" }) {
  const detail = useQuery({ queryKey: ["api-collections", "history-detail", collectionId, selected], queryFn: () => collectionData(commands.getApiCollectionHistory(collectionId, selected)), enabled: !!selected, gcTime: 0, retry: false });
  if (layout === "workspace" && detail.data) return <CollectionHistoryHttpView detail={detail.data} />;
  return <>
    {!!selected && detail.isPending && <p role="status">正在加载历史详情…</p>}
    {detail.error && <p role="status">{collectionError(detail.error)}</p>}
    {detail.data && <section className="collection-history-detail" aria-label="历史详情"><p>{detail.data.requestUrl}</p>{detail.data.failure && <p role="status">{detail.data.failure}</p>}<Tabs.Root defaultValue="request"><Tabs.List className="collection-history-tools" aria-label="历史详情内容"><Tabs.Trigger className="button button--secondary" value="request">请求</Tabs.Trigger><Tabs.Trigger className="button button--secondary" value="response">响应</Tabs.Trigger></Tabs.List>{(["request", "response"] as const).map(kind => { const data = detail.data!; const headers = kind === "request" ? data.requestHeaders : data.responseHeaders; const body = kind === "request" ? data.requestBody : data.responseBody; const truncated = kind === "request" ? data.requestTruncated : data.responseTruncated; return <Tabs.Content key={kind} value={kind}><p>{truncated ? "内容已按历史预览上限截断" : "内容预览"}</p><Suspense fallback={<p>正在加载…</p>}><CodeEditor key={`${selected}-${kind}`} ariaLabel={`历史${kind === "request" ? "请求" : "响应"}`} fileName="history.txt" readOnly onChange={noop} onSave={noop} historyDepth={0} initialValue={headers.map(header => `${header.name}: ${header.value}`).join("\n") + "\n\n" + body} /></Suspense></Tabs.Content>; })}</Tabs.Root></section>}
  </>;
}

function HistoryHttpPane({ headers, body, raw, parameters, truncated, label }: { headers: CollectionHttpHeader[]; body: string; raw: string; parameters?: CollectionHttpHeader[]; truncated: boolean; label: string }) {
  const [tab, setTab] = useState("body");
  const rows = tab === "parameters" ? parameters ?? [] : headers;
  const pairs = tab === "parameters" || tab === "headers";
  const text = tab === "raw" ? raw : body;
  return <Tabs.Root className="collection-response-tabs" value={tab} onValueChange={setTab}>
    <div className="collection-config-tabbar"><Tabs.List aria-label={`历史${label}数据`}>{parameters && <Tabs.Trigger value="parameters">参数 ({parameters.length})</Tabs.Trigger>}<Tabs.Trigger value="headers">{label}头 ({headers.length})</Tabs.Trigger><Tabs.Trigger value="body">{label}体</Tabs.Trigger><Tabs.Trigger value="raw">原始</Tabs.Trigger></Tabs.List><CopyButton className="icon-button" text={pairs ? rows.map(row => `${row.name}: ${row.value}`).join("\n") : text} idleLabel={`复制历史${label}内容`} /></div>
    {truncated && <div className="collection-response-tools">正文预览已截断</div>}
    <Tabs.Content value={tab} className="collection-response-content">
      {pairs ? <Table aria-label={`历史${label}${tab === "parameters" ? "参数" : "头"}`}><TableHeader><TableRow><TableHead>名称</TableHead><TableHead>值</TableHead></TableRow></TableHeader><TableBody>{rows.map((row, index) => <TableRow key={index}><TableCell>{row.name}</TableCell><TableCell>{row.value}</TableCell></TableRow>)}</TableBody></Table> : <Suspense fallback={<div className="collection-empty">正在加载编辑器…</div>}><CodeEditor key={tab} ariaLabel={`历史${label}内容`} appearance="document" fileName="history.txt" readOnly onChange={noop} onSave={noop} historyDepth={0} initialValue={text} maxLength={2 * 1024 * 1024} /></Suspense>}
    </Tabs.Content>
  </Tabs.Root>;
}
function CollectionHistoryHttpView({ detail }: { detail: CollectionHistoryDetail }) {
  let parameters: CollectionHttpHeader[] = [];
  try { parameters = [...new URL(detail.requestUrl).searchParams].map(([name, value]) => ({ name, value })); } catch { /* Historical URLs may predate the current validator. */ }
  const rawRequest = `${detail.entry.method} ${detail.requestUrl}\r\n${detail.requestHeaders.map(header => `${header.name}: ${header.value}`).join("\r\n")}\r\n\r\n${detail.requestBody}`;
  const rawResponse = `${detail.entry.status ?? collectionHttpLabels[detail.entry.state]}\r\n${detail.responseHeaders.map(header => `${header.name}: ${header.value}`).join("\r\n")}\r\n\r\n${detail.responseBody}`;
  return <section className="collection-history-http" aria-label="历史接口请求与响应">
    <div className="collection-request-address collection-http-address"><span className="api-history-method">{detail.entry.method}</span><label className="api-history-url"><span className="sr-only">历史接口 URL</span><input readOnly value={detail.requestUrl} /></label><CopyButton className="icon-button" text={detail.requestUrl} idleLabel="复制历史接口 URL" /></div>
    <div className="collection-response-summary"><strong>{detail.entry.status ?? collectionHttpLabels[detail.entry.state]}</strong><span>{detail.entry.durationMs} ms</span><span>{detail.entry.receivedBytes} B</span><span>{new Date(detail.entry.startedAt).toLocaleString()}</span></div>
    {detail.failure && <p className="api-history-message" role="status">{detail.failure}</p>}
    <ResizablePanelGroup orientation="horizontal" className="collection-http-panels"><ResizablePanel id="history-request" defaultSize="50%" minSize="28%"><section className="collection-history-http-pane" aria-label="历史 HTTP 请求"><HistoryHttpPane headers={detail.requestHeaders} body={detail.requestBody} raw={rawRequest} parameters={parameters} truncated={detail.requestTruncated} label="请求" /></section></ResizablePanel><ResizableHandle aria-label="调整历史请求与响应宽度" /><ResizablePanel id="history-response" defaultSize="50%" minSize="28%"><section className="collection-history-http-pane" aria-label="历史 HTTP 响应"><HistoryHttpPane headers={detail.responseHeaders} body={detail.responseBody} raw={rawResponse} truncated={detail.responseTruncated} label="响应" /></section></ResizablePanel></ResizablePanelGroup>
  </section>;
}
