import { useMemo, useRef, useState } from "react";
import { Dialog, Tabs, ToggleGroup } from "radix-ui";
import { Search, Star, X } from "lucide-react";
import { Tree } from "antd";
import type { DataNode } from "antd/es/tree";
import { useQuery } from "@tanstack/react-query";
import { CopyButton, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { TextCodeEditor, type TextCodeEditorHandle } from "../../components/editors";
import { commands, type CaptureHeader, type CaptureRecord } from "../../lib/ipc/bindings";
import { captureData, captureError } from "./api";
import { cookiePairs, headersText, queryPairs, stateLabels, formatSize } from "./model";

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
function InspectorPanel({ record, response = false }: { record: CaptureRecord; response?: boolean }) {
  const [tab, setTab] = useState(response ? "raw" : "overview");
  const [mode, setMode] = useState("text");
  const [searching, setSearching] = useState(false);
  const [search, setSearch] = useState("");
  const editor = useRef<TextCodeEditorHandle>(null);
  const summary = record.summary;
  const headers = response ? record.responseHeaders : record.requestHeaders;
  const body = response ? record.responseBody : record.requestBody;
  const truncated = response ? record.responseTruncated : record.requestTruncated;
  const binary = response ? record.responseBinary : record.requestBinary;
  const parameters = queryPairs(summary.url);
  const cookies = cookiePairs(headers, response);
  const overview: CaptureHeader[] = [
    { name: "URL", value: summary.url }, { name: "状态", value: stateLabels[summary.state] ?? summary.state },
    { name: "方法", value: summary.method }, { name: "协议", value: summary.protocol }, { name: "状态码", value: String(summary.status ?? "—") },
    { name: "服务器地址", value: summary.serverAddress || "—" }, { name: "开始时间", value: new Date(summary.startedAt).toLocaleString() },
    { name: "时长", value: `${summary.durationMs} ms` }, { name: "大小", value: formatSize(summary.size) },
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
  return <Tabs.Root className="capture-inspector__section" value={tab} onValueChange={value => { setTab(value); setSearching(false); setSearch(""); }}>
    <div className="capture-inspector__tabbar"><Tabs.List aria-label={response ? "响应数据" : "请求数据"}>{tabs.map(([value, label]) => <Tabs.Trigger key={value} value={value}>{label}</Tabs.Trigger>)}</Tabs.List><span className="capture-badge">{response ? summary.status ?? "等待" : summary.method}</span></div>
    <div className="capture-inspector__tools">
      {tab === "body" && <ToggleGroup.Root className="capture-body-modes" type="single" value={mode} onValueChange={value => { if (value) setMode(value); }} aria-label="正文视图"><ToggleGroup.Item value="text">{binary ? "Hex" : "Text"}</ToggleGroup.Item><ToggleGroup.Item value="json" disabled={!parsed.valid}>JSON</ToggleGroup.Item><ToggleGroup.Item value="tree" disabled={!parsed.valid}>Tree</ToggleGroup.Item></ToggleGroup.Root>}
      <span className="capture-inspector__hint">{isText && (truncated ? "正文预览已截断 · " : "")}{isText && binary ? "二进制十六进制预览" : tab === "raw" ? "重建的 HTTP 文本" : ""}</span>
      <button className="icon-button" type="button" title="搜索当前内容" aria-label="搜索当前内容" onClick={() => { if (isText && !tree) editor.current?.openSearch(); else setSearching(value => !value); }}><Search size={16} /></button>
      <CopyButton className="icon-button" text={isText ? text : headersText(pairs)} idleLabel="复制当前内容" />
    </div>
    {searching && <input autoFocus className="capture-panel-search" aria-label="在当前内容中搜索" placeholder="搜索名称或值…" value={search} onChange={e => setSearch(e.target.value)} />}
    {tabs.map(([value]) => <Tabs.Content key={value} value={value} className="capture-inspector__content">
      {isText ? tree ? <div className="capture-json-tree"><Tree key={`${summary.id}-${response}`} treeData={nodes} defaultExpandedKeys={["root"]} virtual height={260} selectable={false} filterTreeNode={node => !!search && String(node.title).toLowerCase().includes(search.toLowerCase())} /></div> : <TextCodeEditor key={`${summary.id}-${tab}-${mode}-${response}`} ref={editor} readOnly appearance="document" ariaLabel={response ? "响应内容" : "请求内容"} fileName={tab === "body" && parsed.valid ? "capture.json" : "capture.txt"} initialValue={text} onChange={() => undefined} onSave={() => undefined} maxLength={262144} /> : <PairTable pairs={pairs} search={search} />}
    </Tabs.Content>)}
  </Tabs.Root>;
}
export function CaptureInspector({ id, container, onClose, onFavorite }: { id: number | null; container: HTMLElement | null; onClose: () => void; onFavorite: (id: number, favorite: boolean) => void }) {
  const previousFocus = useRef<HTMLElement | null>(null);
  const detail = useQuery({ queryKey: ["api-capture", "detail", id], queryFn: () => captureData(commands.getApiCapture(id!)), enabled: id !== null, gcTime: 0, retry: false });
  return <Dialog.Root open={id !== null} onOpenChange={open => { if (!open) onClose(); }} modal={false}><Dialog.Portal container={container}><Dialog.Content className="capture-inspector split-pane-page" onOpenAutoFocus={() => { previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null; }} onCloseAutoFocus={event => { event.preventDefault(); if (previousFocus.current?.isConnected) previousFocus.current.focus(); }} onInteractOutside={event => event.preventDefault()} aria-describedby="capture-detail-description">
    <header className="capture-inspector__header"><Dialog.Title>捕获详情 <span>#{id}</span></Dialog.Title><Dialog.Description id="capture-detail-description" className="sr-only">请求与响应数据，按 Escape 关闭。</Dialog.Description>
      <button type="button" className="icon-button capture-favorite" aria-label={detail.data?.summary.favorite ? "取消收藏" : "收藏当前捕获"} aria-pressed={detail.data?.summary.favorite ?? false} disabled={!detail.data} onClick={() => { if (detail.data) onFavorite(detail.data.summary.id, !detail.data.summary.favorite); }}><Star size={16} /></button><Dialog.Close className="icon-button" aria-label="关闭捕获详情"><X size={18} /></Dialog.Close>
    </header>
    {detail.data ? <><div className="capture-inspector__url" title={detail.data.summary.url}>{detail.data.summary.url}<CopyButton className="icon-button" text={detail.data.summary.url} idleLabel="复制 URL" /></div>{detail.data.error && <div className="capture-inspector__notice">{detail.data.error}</div>}<InspectorPanel record={detail.data} /><InspectorPanel record={detail.data} response /></> : <div className="capture-empty">{detail.error ? captureError(detail.error) : "正在加载捕获详情…"}</div>}
  </Dialog.Content></Dialog.Portal></Dialog.Root>;
}
