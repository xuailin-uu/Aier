import * as Tabs from "../../components/ui/ResponsiveTabs";
import { lazy, Suspense, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Search, X } from "lucide-react";
import { ToggleGroup } from "radix-ui";
import { CopyButton } from "../../components/ui";
import type { TextCodeEditorHandle } from "../../components/editors";
import { commands, type CollectionHttpExecution, type CollectionHttpResponse as HttpResponse } from "../../lib/ipc/bindings";
import { captureHttpHighlighting, InspectorPairs } from "../api-capture";
import { collectionData, collectionError } from "./api";
import { collectionHttpLabels, collectionSize } from "./http-api";
import { formatResponseJson, responseBody, responseStatusGroup } from "./http-response";

const TextCodeEditor = lazy(() => import("../../components/editors/TextCodeEditor").then(module => ({ default: module.TextCodeEditor })));
const ResponseJsonTree = lazy(() => import("./ResponseJsonTree"));
const noop = () => undefined;
type ResponseView = Omit<HttpResponse, "execution" | "redacted"> & {
  execution: Pick<CollectionHttpExecution, "executionId" | "state" | "status" | "protocol" | "startedAt" | "durationMs" | "receivedBytes" | "truncated">;
};

export function CollectionHttpResponse({ owner, execution }: { owner: string; execution: CollectionHttpExecution | undefined }) {
  const response = useQuery({
    queryKey: ["collection-http", "response", owner, execution?.executionId],
    queryFn: () => collectionData(commands.getApiCollectionResponse(owner, execution!.executionId)),
    enabled: !!execution?.responseAvailable, retry: false, gcTime: 0,
  });
  const empty = response.error ? collectionError(response.error) : execution?.error?.message
    ?? (execution?.responseAvailable ? "正在加载响应…" : execution ? collectionHttpLabels[execution.state] : "发送请求后在此查看响应");
  return <CollectionHttpResponseView value={response.data} empty={empty} />;
}

export function CollectionHttpResponseView({ value, empty }: { value?: ResponseView | undefined; empty?: string }) {
  const [selectedTab, setTab] = useState("body");
  const [mode, setMode] = useState("text");
  const tab = selectedTab === "script" && !value?.scriptOutput ? "body" : selectedTab;
  return <section className="collection-http-response" aria-label="HTTP 响应">
    {value ? <Tabs.Root className="collection-response-tabs" value={tab} onValueChange={setTab}>
      <div className="capture-inspector__tabbar">
        <Tabs.List variant="underline" aria-label="HTTP 响应数据">
          <Tabs.Trigger value="body">响应体</Tabs.Trigger>
          <Tabs.Trigger value="headers">响应头 ({value.headers.length})</Tabs.Trigger>
          <Tabs.Trigger value="raw">原始</Tabs.Trigger>
          {value.scriptOutput && <Tabs.Trigger value="script">脚本输出</Tabs.Trigger>}
        </Tabs.List>
        <div className="capture-inspector__actions collection-response-status" aria-live="polite"
          data-status-group={responseStatusGroup(value.execution.status)}>
          <strong>{value.execution.status ?? collectionHttpLabels[value.execution.state]}</strong>
          {value.execution.protocol && <span>{value.execution.protocol}</span>}
        </div>
      </div>
      <ResponseContent key={value.execution.executionId + tab} value={value} tab={tab} mode={mode} setMode={setMode} />
    </Tabs.Root> : <div className="empty-panel empty-panel--fill collection-empty" role="status">
      {empty}
    </div>}
  </section>;
}

function ResponseContent({ value, tab, mode, setMode }: {
  value: ResponseView; tab: string; mode: string; setMode: (mode: string) => void;
}) {
  const [searching, setSearching] = useState(false);
  const [search, setSearch] = useState("");
  const editor = useRef<TextCodeEditorHandle>(null);
  const searchButton = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const { execution, headers, body, note } = value;
  const info = useMemo(() => tab === "body" ? responseBody(value) : undefined, [tab, value]);
  const view = info?.tree ? mode : "text";
  const tree = view === "tree" && info?.tree;
  const codeSearch = tab !== "headers" && !tree;
  const text = useMemo(() => {
    if (tab === "script") return value.scriptOutput ?? "";
    if (tab === "body") return view === "json" ? formatResponseJson(body) : body;
    const lines = headers.map(header => header.name + ": " + header.value).join("\r\n");
    if (tab === "headers") return lines;
    return `${execution.protocol ?? (execution.status == null ? collectionHttpLabels[execution.state] : "HTTP")} ${execution.status ?? ""}\r\n${lines}\r\n\r\n${body}`;
  }, [tab, view, body, execution, headers, value.scriptOutput]);
  const notice = [
    (tab === "body" || tab === "raw") && execution.truncated && "正文预览已截断",
    note,
  ].filter(Boolean).join(" · ");

  function clearSearch() {
    setSearching(false);
    setSearch("");
  }

  return <>
    <div className="capture-inspector__tools">
      {tab === "body" && <ToggleGroup.Root className="capture-body-modes ui-segments" type="single" value={view}
        onValueChange={next => { if (next) { clearSearch(); setMode(next); } }} aria-label="响应正文视图">
        <ToggleGroup.Item value="text">{value.encoding === "hex" ? "Hex" : "Text"}</ToggleGroup.Item>
        <ToggleGroup.Item value="json" disabled={!info?.tree}>JSON</ToggleGroup.Item>
        <ToggleGroup.Item value="tree" disabled={!info?.tree}>Tree</ToggleGroup.Item>
      </ToggleGroup.Root>}
      <span className="capture-inspector__hint">
        {tab === "raw" && <><time dateTime={execution.startedAt}>{new Date(execution.startedAt).toLocaleString()}</time> · {execution.durationMs} ms · {collectionSize(execution.receivedBytes)}</>}
      </span>
      {searching && !codeSearch && <input ref={input} autoFocus className="capture-panel-search" type="search"
        aria-label="搜索响应内容" placeholder="搜索当前内容…" value={search} onChange={event => setSearch(event.target.value)}
        onKeyDown={event => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            clearSearch();
            searchButton.current?.focus();
          }
        }} />}
      <button ref={searchButton} className="icon-button" type="button" title={searching ? "关闭搜索" : "搜索响应内容"}
        aria-label={searching ? "关闭搜索" : "搜索响应内容"} aria-expanded={searching}
        onClick={() => {
          if (codeSearch) editor.current?.openSearch();
          else if (searching) clearSearch();
          else setSearching(true);
        }}>
        {searching ? <X size={16} /> : <Search size={16} />}
      </button>
      <CopyButton iconOnly aria-label="复制响应内容" title="复制响应内容" text={text} idleLabel="复制响应内容" />
    </div>
    {notice && <div className="capture-inspector__notice" role="status">{notice}</div>}
    <Tabs.Content className="capture-inspector__content" value={tab} onKeyDown={event => {
      if (!codeSearch && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        setSearching(true);
        input.current?.focus();
      }
    }}>
      {tab === "headers" ? <InspectorPairs pairs={headers} search={search} /> : <Suspense fallback={<div className="collection-empty">正在加载响应视图…</div>}>
        {tree ? <ResponseJsonTree value={tree} search={search} /> :
          <TextCodeEditor key={view} ref={editor} readOnly appearance="document" ariaLabel="HTTP 响应内容"
            fileName={info?.fileName ?? "response.txt"} initialValue={text} onChange={noop} onSave={noop}
            {...(tab === "raw" || (info?.fileName === "response.txt" && value.encoding === "text") ? { extensions: captureHttpHighlighting } : {})}
            onSearchOpenChange={setSearching} historyDepth={0} />}
      </Suspense>}
    </Tabs.Content>
  </>;
}
