import { useMemo, useRef, useState, type ReactNode } from "react";
import { Dialog, Tabs, ToggleGroup } from "radix-ui";
import { Search, Star, X } from "lucide-react";
import { Tree } from "antd";
import type { DataNode } from "antd/es/tree";
import { useQuery } from "@tanstack/react-query";
import { CopyButton, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { TextCodeEditor, type TextCodeEditorHandle } from "../../components/editors";
import { commands, type CaptureHeader, type CaptureRecord } from "../../lib/ipc/bindings";
import { captureHttpHighlighting } from "./http-highlighting";
import { captureData, captureError } from "./api";
import { cookiePairs, headersText, queryPairs, stateLabels, formatSize, displayCaptureUrl, serverIp, captureUrlSegments } from "./model";

function treeNodes(value: unknown): DataNode[] {
  let count = 0;
  function node(value: unknown, label: string, path: string, depth: number): DataNode {
    count++;
    if (value !== null && typeof value === "object") {
      if (depth >= 24 || count >= 1500) return { key: path, title: `${label}: …（请使用 JSON 视图）` };
      const entries = Object.entries(value);
      const children: DataNode[] = [];
      for (const [key, child] of entries) { if (count >= 1500) { children.push({ key: `${path}/limit`, title: "更多内容请使用 JSON 视图" }); break; } children.push(node(child, key, `${path}/${JSON.stringify(key)}`, depth + 1)); }
      return { key: path, title: `${label} ${Array.isArray(value) ? `[${entries.length}]` : `{${entries.length}}`}`, children };
    }
    return { key: path, title: `${label}: ${JSON.stringify(value)}` };
  }
  return [node(value, "root", "root", 0)];
}
function PairTable({ pairs, search }: { pairs: CaptureHeader[]; search: string }) {
  const values = pairs.filter(h => `${h.name} ${h.value}`.toLowerCase().includes(search.toLowerCase()));
  return <div className="capture-pairs"><Table><TableHeader><TableRow><TableHead>名称</TableHead><TableHead>值</TableHead></TableRow></TableHeader><TableBody>{values.map((h, i) => <TableRow key={`${i}-${h.name}`}><TableCell>{h.name}</TableCell><TableCell>{h.value || "—"}</TableCell></TableRow>)}</TableBody></Table>{values.length === 0 && <p className="capture-empty">没有匹配的数据</p>}</div>;
}
function InspectorPanel({ record, response = false, actions }: { record: CaptureRecord; response?: boolean; actions?: ReactNode }) {
  const [tab, setTab] = useState(response ? "raw" : "overview");
  const [mode, setMode] = useState("text");
  const [searching, setSearching] = useState(false);
  const [search, setSearch] = useState("");
  const editor = useRef<TextCodeEditorHandle>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const searchButton = useRef<HTMLButtonElement>(null);
  function requestSearch() { setSearching(true); searchInput.current?.focus(); }
  const summary = record.summary;
  const url = captureUrlSegments(summary.url);
  const headers = response ? record.responseHeaders : record.requestHeaders;
  const body = response ? record.responseBody : record.requestBody;
  const truncated = response ? record.responseTruncated : record.requestTruncated;
  const binary = response ? record.responseBinary : record.requestBinary;
  const parameters = queryPairs(summary.url);
  const cookies = cookiePairs(headers, response);
  const overview: CaptureHeader[] = [
    { name: "URL", value: displayCaptureUrl(summary.url) }, { name: "状态", value: stateLabels[summary.state] ?? summary.state },
    { name: "方法", value: summary.method }, { name: "协议", value: summary.protocol }, { name: "状态码", value: String(summary.status ?? "—") },
    { name: "服务器地址", value: serverIp(summary.serverAddress) || "—" }, { name: "开始时间", value: new Date(summary.startedAt).toLocaleString() },
    { name: "时长", value: `${summary.durationMs} ms` }, { name: "大小", value: formatSize(summary.size) },
    { name: "应用程序", value: summary.application ?? "未知应用" },
    { name: "Content Type", value: summary.contentType || "—" },
    { name: "Keep Alive", value: headers.find(h => h.name.toLowerCase() === "connection")?.value ?? "默认（由协议决定）" },
  ];
  const pairs = tab === "overview" ? overview : tab === "params" ? parameters : tab === "cookies" ? cookies : headers;
  const parsed = useMemo(() => { try { return { valid: true as const, value: JSON.parse(body) as unknown }; } catch { return { valid: false as const }; } }, [body]);
  const nodes = useMemo(() => parsed.valid ? treeNodes(parsed.value) : [], [parsed]);
  const raw = `${response ? `${summary.protocol} ${summary.status ?? ""}` : `${summary.method} ${summary.url} ${record.requestProtocol}`}\r\n${headersText(headers)}\r\n\r\n${body}`;
  const text = tab === "raw" ? raw : mode === "json" && parsed.valid ? JSON.stringify(parsed.value, null, 2) : body;
  const isText = tab === "raw" || tab === "body";
  const tree = tab === "body" && mode === "tree" && parsed.valid;
  const tabs: [string, string][] = response ? [["raw", "原始"], ["headers", `响应头 (${headers.length})`], ["body", "响应体"]] : [["overview", "总览"], ["raw", "原始"], ["params", `参数 (${parameters.length})`], ["headers", `请求头 (${headers.length})`], ["body", "请求体"], ["cookies", `Cookies (${cookies.length})`]];
  return <Tabs.Root className="capture-inspector__section" data-side={response ? "response" : "request"} value={tab} onValueChange={value => { setTab(value); setSearching(false); setSearch(""); }}>
    <div className="capture-inspector__tabbar"><Tabs.List aria-label={response ? "响应数据" : "请求数据"}>{tabs.map(([value, label]) => <Tabs.Trigger key={value} value={value}>{label}</Tabs.Trigger>)}</Tabs.List><div className="capture-inspector__actions"><span className="capture-badge">{response ? summary.status ?? "等待" : summary.method}</span>{actions}</div></div>
    {!response && tab === "overview" && <div className="capture-inspector__url" title={displayCaptureUrl(summary.url)}><span className="capture-url-text"><span className="capture-url-scheme">{url.scheme}</span><span className="capture-url-separator">{url.separator}</span><span className="capture-url-domain">{url.domain}</span><span className="capture-url-path">{url.path}</span></span><CopyButton className="icon-button" text={summary.url} idleLabel="复制 URL" /></div>}
    {!response && record.error && <div className="capture-inspector__notice">{record.error}</div>}
    {tab !== "overview" && <div className="capture-inspector__tools">
      {tab === "body" && <ToggleGroup.Root className="capture-body-modes" type="single" value={mode} onValueChange={value => { if (value) setMode(value); }} aria-label="正文视图"><ToggleGroup.Item value="text">{binary ? "Hex" : "Text"}</ToggleGroup.Item><ToggleGroup.Item value="json" disabled={!parsed.valid}>JSON</ToggleGroup.Item><ToggleGroup.Item value="tree" disabled={!parsed.valid}>Tree</ToggleGroup.Item></ToggleGroup.Root>}
      <span className="capture-inspector__hint">{isText && (truncated ? "正文预览已截断" : "")}{isText && binary ? `${truncated ? " · " : ""}二进制十六进制预览` : ""}</span>
      {searching && <input ref={searchInput} autoFocus className="capture-panel-search" type="search" maxLength={256} aria-label={response ? "搜索响应内容" : "搜索请求内容"} placeholder="搜索当前内容…" value={search} onChange={event => setSearch(event.target.value)} onKeyDown={event => { if (event.key === "Enter") { event.preventDefault(); editor.current?.nextSearchResult(event.shiftKey); } if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setSearching(false); setSearch(""); searchButton.current?.focus(); } }} />}
      <button ref={searchButton} className="icon-button" type="button" title={response ? "搜索响应内容" : "搜索请求内容"} aria-label={response ? "切换响应搜索" : "切换请求搜索"} aria-expanded={searching} onClick={() => { if (searching) { setSearching(false); setSearch(""); } else requestSearch(); }}><Search size={16} /></button>
      <CopyButton className="icon-button" text={isText ? text : headersText(pairs)} idleLabel="复制当前内容" />
    </div>}
    {tabs.map(([value]) => <Tabs.Content key={value} value={value} className="capture-inspector__content">
      {isText ? tree ? <div className="capture-json-tree"><Tree key={`${summary.id}-${response}`} treeData={nodes} defaultExpandedKeys={["root"]} virtual height={260} selectable={false} filterTreeNode={node => !!search && String(node.title).toLowerCase().includes(search.toLowerCase())} /></div> : <TextCodeEditor key={`${summary.id}-${tab}-${mode}-${response}`} ref={editor} readOnly appearance="document" {...(tab === "raw" ? { extensions: captureHttpHighlighting } : {})} externalSearch={search} onSearchRequest={requestSearch} ariaLabel={response ? "响应内容" : "请求内容"} fileName={tab === "body" && parsed.valid ? "capture.json" : "capture.txt"} initialValue={text} onChange={() => undefined} onSave={() => undefined} maxLength={262144} /> : <PairTable pairs={pairs} search={search} />}
    </Tabs.Content>)}
  </Tabs.Root>;
}
export function CaptureInspector({ id, container, onClose, onFavorite }: { id: number | null; container: HTMLElement | null; onClose: () => void; onFavorite: (id: number, favorite: boolean) => void }) {
  const outsidePointer = useRef(false);
  const previousFocus = useRef<HTMLElement | null>(null);
  const detail = useQuery({ queryKey: ["api-capture", "detail", id], queryFn: () => captureData(commands.getApiCapture(id!)), enabled: id !== null, gcTime: 0, retry: false });
  return <Dialog.Root open={id !== null} onOpenChange={open => { if (!open) onClose(); }} modal={false}><Dialog.Portal container={container}><Dialog.Content className="capture-inspector split-pane-page" onEscapeKeyDown={event => { if (event.target instanceof Element && event.target.closest(".capture-panel-search")) event.preventDefault(); }} onOpenAutoFocus={() => { outsidePointer.current = false; previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null; }} onCloseAutoFocus={event => { event.preventDefault(); if (!outsidePointer.current && previousFocus.current?.isConnected) previousFocus.current.focus(); }} onInteractOutside={event => {
    if (event.detail.originalEvent.type === "pointerdown") outsidePointer.current = true;
    else event.preventDefault();
  }} aria-describedby="capture-detail-description">
    <Dialog.Title className="sr-only">捕获详情 #{id}</Dialog.Title><Dialog.Description id="capture-detail-description" className="sr-only">请求与响应数据，按 Escape 关闭，点击抽屉外区域收起。</Dialog.Description>
    {detail.data ? <><InspectorPanel record={detail.data} actions={<><button type="button" className="icon-button capture-favorite" aria-label={detail.data.summary.favorite ? "取消收藏" : "收藏当前捕获"} aria-pressed={detail.data.summary.favorite} onClick={() => { if (detail.data) onFavorite(detail.data.summary.id, !detail.data.summary.favorite); }}><Star size={16} /></button><Dialog.Close className="icon-button" aria-label="关闭捕获详情"><X size={18} /></Dialog.Close></>} /><InspectorPanel record={detail.data} response /></> : <><div className="capture-inspector__loading-actions"><Dialog.Close className="icon-button" aria-label="关闭捕获详情"><X size={18} /></Dialog.Close></div><div className="capture-empty">{detail.error ? captureError(detail.error) : "正在加载捕获详情…"}</div></>}

  </Dialog.Content></Dialog.Portal></Dialog.Root>;
}
