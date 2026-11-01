import { lazy, Suspense, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog, Tabs } from "radix-ui";
import { Clock, RefreshCw, X } from "lucide-react";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { collectionHttpLabels } from "./http-api";

const noop = () => undefined;
const CodeEditor = lazy(async () => ({ default: (await import("../../components/editors/TextCodeEditor")).TextCodeEditor }));
function HistoryContent({ collectionId }: { collectionId: string }) {
  const [offset, setOffset] = useState(0);
  const [selected, setSelected] = useState("");
  const page = useQuery({ queryKey: ["api-collections", "history", collectionId, offset], queryFn: () => collectionData(commands.listApiCollectionHistory({ collectionId, offset, limit: 25 })), gcTime: 0, retry: false });
  const detail = useQuery({ queryKey: ["api-collections", "history-detail", collectionId, selected], queryFn: () => collectionData(commands.getApiCollectionHistory(collectionId, selected)), enabled: !!selected, gcTime: 0, retry: false });
  return <><div className="collection-history-tools"><span>{page.data?.total ?? 0} 条记录</span><button type="button" className="icon-button" aria-label="刷新历史" disabled={page.isFetching} onClick={() => void page.refetch()}><RefreshCw size={16} /></button><span className="collection-spacer" /><button type="button" className="button button--secondary" disabled={offset === 0 || page.isFetching} onClick={() => { setSelected(""); setOffset(value => Math.max(0, value - 25)); }}>上一页</button><button type="button" className="button button--secondary" disabled={page.data?.nextOffset == null || page.isFetching} onClick={() => { if (page.data?.nextOffset != null) { setSelected(""); setOffset(page.data.nextOffset); } }}>下一页</button></div>
    {page.error ? <p role="status">{collectionError(page.error)}</p> : <div className="collection-history-list"><Table aria-label="集合请求历史"><TableHeader><TableRow><TableHead>接口</TableHead><TableHead>结果</TableHead><TableHead>时间 / 耗时</TableHead></TableRow></TableHeader><TableBody>{page.data?.items.map(item => <TableRow key={item.id} data-selected={item.id === selected}><TableCell><button type="button" className="collection-history-open" aria-label={`查看历史 ${item.name}`} onClick={() => setSelected(item.id)}>{item.method} {item.name}<small>{item.target}</small></button></TableCell><TableCell>{item.status ?? collectionHttpLabels[item.state]}</TableCell><TableCell>{new Date(item.startedAt).toLocaleString()}<small>{item.durationMs} ms</small></TableCell></TableRow>)}</TableBody></Table>{!page.isPending && !page.data?.total && <p>暂无历史记录</p>}</div>}
    {detail.error && <p role="status">{collectionError(detail.error)}</p>}
    {detail.data && <section className="collection-history-detail" aria-label="历史详情"><p>{detail.data.requestUrl}</p>{detail.data.failure && <p role="status">{detail.data.failure}</p>}<Tabs.Root defaultValue="request"><Tabs.List className="collection-history-tools" aria-label="历史详情内容"><Tabs.Trigger className="button button--secondary" value="request">请求</Tabs.Trigger><Tabs.Trigger className="button button--secondary" value="response">响应</Tabs.Trigger></Tabs.List>{(["request", "response"] as const).map(kind => { const data = detail.data!; const headers = kind === "request" ? data.requestHeaders : data.responseHeaders; const body = kind === "request" ? data.requestBody : data.responseBody; const truncated = kind === "request" ? data.requestTruncated : data.responseTruncated; return <Tabs.Content key={kind} value={kind}><p>{truncated ? "内容已按历史预览上限截断" : "内容预览"}</p><Suspense fallback={<p>正在加载…</p>}><CodeEditor key={`${selected}-${kind}`} ariaLabel={`历史${kind === "request" ? "请求" : "响应"}`} fileName="history.txt" readOnly onChange={noop} onSave={noop} historyDepth={0} initialValue={headers.map(header => `${header.name}: ${header.value}`).join("\n") + "\n\n" + body} /></Suspense></Tabs.Content>; })}</Tabs.Root></section>}
  </>;
}
export function CollectionHistoryDialog({ collectionId }: { collectionId: string }) {
  const [open, setOpen] = useState(false);
  return <Dialog.Root open={open} onOpenChange={setOpen}><Dialog.Trigger asChild><button type="button" className="icon-button" title="集合请求历史" aria-label="集合请求历史"><Clock size={16} /></button></Dialog.Trigger><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content collection-history-dialog"><div className="collection-history-tools"><Dialog.Title>集合请求历史</Dialog.Title><span className="collection-spacer" /><Dialog.Close asChild><button type="button" className="icon-button" aria-label="关闭历史"><X size={16} /></button></Dialog.Close></div><Dialog.Description>按集合保存终态记录，凭据字段隐藏，正文按上限预览。</Dialog.Description>{open && <HistoryContent key={collectionId} collectionId={collectionId} />}<div className="dialog-actions"><Dialog.Close asChild><button type="button" className="button button--secondary">关闭</button></Dialog.Close></div></Dialog.Content></Dialog.Portal></Dialog.Root>;
}
