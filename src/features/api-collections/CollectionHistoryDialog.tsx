import { useWorkspaceTabLease } from "../../lib/workspace-resources";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { PageControls } from "../../components/ui/PageControls";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { lazy, Suspense, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { Clock, RefreshCw } from "lucide-react";
import { CopyButton, Select, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CollectionHistoryDetail, type CollectionHttpHeader } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { collectionHttpLabels } from "./http-api";
import { CollectionHttpLayout } from "./CollectionHttpLayout";
import { CollectionHttpResponseView } from "./CollectionHttpResponse";
import { captureHttpHighlighting, InspectorPairs } from "../api-capture";
import { responseBody } from "./http-response";

const noop = () => undefined;
const CodeEditor = lazy(async () => ({ default: (await import("../../components/editors/TextCodeEditor")).TextCodeEditor }));
function HistoryContent({ collectionId }: { collectionId: string }) {
  const [offset, setOffset] = useState(0);
  const [selected, setSelected] = useState("");
  const page = useQuery({ queryKey: ["api-collections", "history", collectionId, offset], queryFn: () => collectionData(commands.listApiCollectionHistory({ collectionId, offset, limit: 25 })), gcTime: 0, retry: false });
  return <><div className="collection-history-tools"><span>{page.data?.total ?? 0} 条记录</span><button type="button" className="icon-button" aria-label="刷新历史" disabled={page.isFetching} onClick={() => void page.refetch()}><RefreshCw size={16} /></button><span className="collection-spacer" />
    <PageControls
      previous={{ disabled: offset === 0 || page.isFetching, onClick: () => { setSelected(""); setOffset(value => Math.max(0, value - 25)); } }}
      next={{ disabled: page.data?.nextOffset == null || page.isFetching, onClick: () => { if (page.data?.nextOffset != null) { setSelected(""); setOffset(page.data.nextOffset); } } }}
    />
  </div>
    {page.error ? <p role="status">{collectionError(page.error)}</p> : <div className="collection-history-list"><Table aria-label="集合请求历史"><TableHeader><TableRow><TableHead>接口</TableHead><TableHead>结果</TableHead><TableHead>时间 / 耗时</TableHead></TableRow></TableHeader><TableBody>{page.data?.items.map(item => <TableRow key={item.id} data-selected={item.id === selected}><TableCell><button type="button" className="collection-history-open" aria-label={`查看历史 ${item.name}`} onClick={() => setSelected(item.id)}><span className="collection-method" data-method={item.method}>{item.method}</span> {item.name}<small>{item.target}</small></button></TableCell><TableCell>{item.status ?? collectionHttpLabels[item.state]}</TableCell><TableCell>{new Date(item.startedAt).toLocaleString()}<small>{item.durationMs} ms</small></TableCell></TableRow>)}</TableBody></Table>{!page.isPending && !page.data?.total && <p>暂无历史记录</p>}</div>}
    <CollectionHistoryDetailView collectionId={collectionId} id={selected} />
  </>;
}
export function CollectionHistoryDialog({ collectionId }: { collectionId: string }) {
  const [open, setOpen] = useState(false);
  useWorkspaceTabLease("/api", open);
  return <Dialog.Root open={open} onOpenChange={setOpen}><Dialog.Trigger asChild><button type="button" className="icon-button" title="集合请求历史" aria-label="集合请求历史"><Clock size={16} /></button></Dialog.Trigger><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content collection-history-dialog"><div className="collection-history-tools"><Dialog.Title>集合请求历史</Dialog.Title><span className="collection-spacer" /><DialogCloseButton aria-label="关闭历史" /></div><Dialog.Description>按集合保存终态记录，凭据字段隐藏，正文按上限预览。</Dialog.Description>{open && <HistoryContent key={collectionId} collectionId={collectionId} />}</Dialog.Content></Dialog.Portal></Dialog.Root>;
}

export function CollectionHistoryDetailView({ collectionId, id }: { collectionId: string; id: string }) {
  const detail = useQuery({
    queryKey: ["api-collections", "history-detail", collectionId, id],
    queryFn: () => collectionData(commands.getApiCollectionHistory(collectionId, id)),
    enabled: !!id, gcTime: 0, retry: false,
  });
  if (!id) return null;
  if (detail.isPending) return <p role="status">正在加载历史详情…</p>;
  if (detail.error) return <p role="alert">{collectionError(detail.error)}</p>;
  return <section className="collection-history-detail api-collections" aria-label="历史接口请求与响应">
    <ArchivedHttpRequest key={id} detail={detail.data} />
  </section>;
}

function ArchivedHttpRequest({ detail }: { detail: CollectionHistoryDetail }) {
  const { entry, requestUrl } = detail;
  return <CollectionHttpLayout
    address={<>
      <Select value={entry.method} disabled><SelectTrigger aria-label="请求方法"><SelectValue><span className="collection-method" data-method={entry.method}>{entry.method}</span></SelectValue></SelectTrigger></Select>
      <label className="field-label collection-url-label"><span className="sr-only">URL</span><input aria-label="URL" readOnly value={requestUrl} /></label>
      <CopyButton iconOnly text={requestUrl} idleLabel="复制历史接口 URL" />
    </>}
    request={<ArchivedRequestConfiguration detail={detail} />}
    response={<CollectionHttpResponseView value={{
      execution: { ...entry, executionId: entry.id, protocol: null, truncated: detail.responseTruncated },
      headers: detail.responseHeaders, body: detail.responseBody, encoding: detail.responseEncoding,
      note: detail.failure, scriptOutput: null,
    }} />}
  />;
}

function ArchivedRequestConfiguration({ detail }: { detail: CollectionHistoryDetail }) {
  const { requestUrl, requestHeaders, requestBody, requestTruncated } = detail;
  const [section, setSection] = useState("parameters");
  let parameters: CollectionHttpHeader[] = [];
  if (URL.canParse(requestUrl)) {
    parameters = [...new URL(requestUrl).searchParams].map(([name, value]) => ({ name, value }));
  }
  const fileName = responseBody({ headers: requestHeaders, body: requestBody, encoding: "text", execution: { truncated: requestTruncated } })
    .fileName.replace("response.", "request.");
  return <div className="collection-configuration">
    <Tabs.Root value={section} onValueChange={setSection}>
      <div className="collection-config-tabbar">
        <Tabs.List variant="underline" aria-label="接口配置">
          <Tabs.Trigger value="parameters">参数 ({parameters.length})</Tabs.Trigger>
          <Tabs.Trigger value="headers">请求头 ({requestHeaders.length})</Tabs.Trigger>
          <Tabs.Trigger value="body">请求体</Tabs.Trigger>
        </Tabs.List>
      </div>
      <Tabs.Content value="parameters"><InspectorPairs pairs={parameters} search="" /></Tabs.Content>
      <Tabs.Content value="headers"><InspectorPairs pairs={requestHeaders} search="" /></Tabs.Content>
      <Tabs.Content value="body" className="collection-history-request-body">
        {requestTruncated && <p role="status">正文预览已截断</p>}
        <Suspense fallback={<p role="status">正在加载编辑器…</p>}>
          <CodeEditor ariaLabel="HTTP 请求体" appearance="document" fileName={fileName} readOnly onChange={noop} onSave={noop}
            historyDepth={0} initialValue={requestBody} extensions={captureHttpHighlighting} />
        </Suspense>
      </Tabs.Content>
    </Tabs.Root>
  </div>;
}
