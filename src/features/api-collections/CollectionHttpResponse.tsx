import { lazy, Suspense, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import Tree from "antd/es/tree";
import { Tabs, ToggleGroup } from "radix-ui";
import { CopyButton, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { jsonTreeNodes } from "../../components/editors";
import { commands, type CollectionHttpExecution } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { collectionHttpLabels, collectionSize } from "./http-api";

const TextCodeEditor = lazy(() => import("../../components/editors/TextCodeEditor").then(module => ({ default: module.TextCodeEditor })));
const noop = () => undefined;

export function CollectionHttpResponse({ owner, execution }: { owner: string; execution: CollectionHttpExecution | undefined }) {
  const [selectedTab, setTab] = useState("body");
  const [mode, setMode] = useState("text");
  const response = useQuery({ queryKey: ["collection-http", "response", owner, execution?.executionId], queryFn: () => collectionData(commands.getApiCollectionResponse(owner, execution!.executionId)), enabled: !!execution?.responseAvailable, retry: false, gcTime: 0 });
  const value = response.data;
  const tab = selectedTab === "script" && !value?.scriptOutput ? "body" : selectedTab;
  const parsed = useMemo(() => {
    if (!value || value.encoding !== "text" || value.execution.truncated) return { valid: false as const };
    try { return { valid: true as const, value: JSON.parse(value.body) as unknown }; } catch { return { valid: false as const }; }
  }, [value]);
  const nodes = useMemo(() => mode === "tree" && parsed.valid ? jsonTreeNodes(parsed.value) : [], [mode, parsed]);
  const headers = value?.headers.map(header => `${header.name}: ${header.value}`).join("\r\n") ?? "";
  const text = !value ? "" : tab === "script" ? value.scriptOutput ?? "" : tab === "raw" ? `${value.execution.protocol ?? "未发送 HTTP 请求"} ${value.execution.status ?? ""}\r\n${headers}\r\n\r\n${value.body}` : value.body;
  return <section className="collection-http-response" aria-label="HTTP 响应">
    <div className="collection-response-summary" aria-live="polite">{execution ? <><strong>{execution.status ?? collectionHttpLabels[execution.state]}</strong><span>{execution.protocol}</span><span>{execution.durationMs} ms</span><span>{collectionSize(execution.receivedBytes)}</span></> : "请求尚未开始"}</div>
    {value ? <Tabs.Root className="collection-response-tabs" value={tab} onValueChange={setTab}>
      <div className="collection-config-tabbar"><Tabs.List aria-label="HTTP 响应数据"><Tabs.Trigger value="body">响应体</Tabs.Trigger><Tabs.Trigger value="headers">响应头 ({value.headers.length})</Tabs.Trigger><Tabs.Trigger value="raw">原始</Tabs.Trigger>{value.scriptOutput && <Tabs.Trigger value="script">脚本输出</Tabs.Trigger>}</Tabs.List><CopyButton className="icon-button collection-copy" aria-label="复制响应内容" title="复制响应内容" text={tab === "headers" ? headers : text} idleLabel="复制响应内容" /></div>
      <div className="collection-response-tools">{tab === "body" && <ToggleGroup.Root type="single" value={mode} onValueChange={value => { if (value) setMode(value); }} aria-label="响应正文视图"><ToggleGroup.Item value="text">{value.encoding === "hex" ? "Hex" : "Text"}</ToggleGroup.Item><ToggleGroup.Item value="json" disabled={!parsed.valid}>JSON</ToggleGroup.Item><ToggleGroup.Item value="tree" disabled={!parsed.valid}>Tree</ToggleGroup.Item></ToggleGroup.Root>}{execution?.truncated && <span>预览已截断</span>}{value.redacted && <span>已隐藏凭据</span>}{value.note && <span>{value.note}</span>}{tab === "raw" && <span>按已解析响应重建</span>}</div>
      <Tabs.Content className="collection-response-content" value={tab} key={tab}>
        {tab === "headers" ? <Table><TableHeader><TableRow><TableHead>名称</TableHead><TableHead>值</TableHead></TableRow></TableHeader><TableBody>{value.headers.map((header, index) => <TableRow key={index}><TableCell>{header.name}</TableCell><TableCell>{header.value}</TableCell></TableRow>)}</TableBody></Table>
          : tab === "body" && mode === "tree" && parsed.valid ? <Tree className="collection-response-tree" treeData={nodes} defaultExpandedKeys={["root"]} selectable={false} virtual height={350} />
          : <Suspense fallback={<div className="collection-empty">正在加载编辑器…</div>}><TextCodeEditor key={`${execution?.executionId}-${tab}-${mode}`} readOnly appearance="document" ariaLabel="HTTP 响应内容" fileName={tab === "body" && parsed.valid && mode !== "text" ? "response.json" : "response.txt"} initialValue={text} onChange={noop} onSave={noop} maxLength={4 * 1024 * 1024} historyDepth={0} /></Suspense>}
      </Tabs.Content>
    </Tabs.Root> : <div className="collection-empty collection-response-empty" role={response.error || execution?.error ? "status" : undefined}>{response.error ? collectionError(response.error) : execution?.error?.message ?? (execution?.responseAvailable ? "正在加载响应…" : execution ? collectionHttpLabels[execution.state] : "发送请求后在此查看响应")}</div>}
  </section>;
}
