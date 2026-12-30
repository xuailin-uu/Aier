import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { Circle, RefreshCw } from "lucide-react";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { Trace, TraceLine, TraceIcon, TraceTitle, TraceDescription, TraceCollapsible, TraceCollapsibleTrigger, TraceCollapsibleContent } from "../../components/ui/Trace";
import { commands, type KnowledgeDocument, type KnowledgeTraceStage, type KnowledgeTraceStatus } from "../../lib/ipc/bindings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { documentStatuses } from "./document-model";

const stages: Record<KnowledgeTraceStage, string> = { queue: "排队", prepare: "配置与输入检查", parsing: "文档解析", chunking: "分块", storage: "准备向量存储", embedding: "向量生成", write: "向量写入", finalize: "后处理", cleanup: "失败清理" };
const statuses: Record<KnowledgeTraceStatus, string> = { pending: "未开始", running: "处理中", completed: "已完成", failed: "失败", cancelled: "已取消", skipped: "未执行" };
export const traceDuration = (ms: number) => ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`;

type TraceProps = { baseId: string; documentId: string; onClose: () => void } & (
  | { document: KnowledgeDocument | undefined; onRetry: () => void; pending: boolean; attemptId?: never; documentName?: never }
  | { document?: never; onRetry?: never; pending?: never; attemptId: string; documentName: string }
);

export function DocumentTraceDialog({ baseId, documentId, document, onClose, onRetry, pending, attemptId, documentName }: TraceProps) {
  const [attempt, setAttempt] = useState(attemptId ?? "latest");
  const query = useQuery({ queryKey: ["knowledge", "document-traces", baseId, documentId], gcTime: 0, queryFn: () => commandData(commands.getKnowledgeDocumentTraces({ knowledgeBaseId: baseId, documentId })), refetchInterval: (query) => query.state.data?.some((trace) => trace.status === "waiting" || trace.status === "processing") || document?.status === "waiting" || document?.status === "processing" ? 1500 : false });
  const trace = attempt === "latest" ? query.data?.[0] : query.data?.find((entry) => entry.id === attempt);
  const total = Math.max(trace?.durationMs ?? 0, 1);
  const busy = pending || document?.status === "waiting" || document?.status === "processing";
  return <Dialog.Root open onOpenChange={(open) => { if (!open) onClose(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-trace-dialog">
    <header><div><Dialog.Title>{document?.name ?? documentName ?? "文档处理 Trace"}</Dialog.Title><Dialog.Description>处理流水线 · {trace ? `总耗时 ${traceDuration(trace.durationMs)} · 第 ${trace.attempt} 次尝试 · ${documentStatuses[trace.status]}` : "从解析到向量入库的完整处理记录"}</Dialog.Description></div><button type="button" className="icon-button" title="刷新 Trace" aria-label="刷新 Trace" disabled={query.isFetching} onClick={() => void query.refetch()}><RefreshCw size={15} aria-hidden="true" /></button>{onRetry && <Button className="settings-action settings-action--primary" disabled={busy} onClick={() => { setAttempt("latest"); onRetry(); }}>重新解析</Button>}<DialogCloseButton title="关闭 Trace" aria-label="关闭 Trace" /></header>
    {query.isPending ? <p role="status">正在读取 Trace…</p> : query.isError ? <p className="knowledge-error" role="alert">{knowledgeErrorMessage(query.error)}</p> : !trace ? <p>{attempt === "latest" ? "该文档尚无处理记录。重新解析后会记录完整 Trace。" : "该次处理记录已失效，请刷新列表。"}</p> : <>
      <div className="knowledge-trace-meta"><Select value={attempt} onValueChange={setAttempt}><SelectTrigger aria-label="处理尝试"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="latest">最新尝试</SelectItem>{query.data?.map((entry) => <SelectItem key={entry.id} value={entry.id}>第 {entry.attempt} 次 · {documentStatuses[entry.status]}</SelectItem>)}</SelectContent></Select><small>开始于 {new Date(trace.startedAt).toLocaleString("zh-CN")} · Trace ID: {trace.id}</small></div>
      {trace.errorCode && <div className="knowledge-trace-error" role="alert"><strong>{trace.errorCode}</strong><p>{trace.errorMessage}</p>{trace.requestId && <small>请求 ID: {trace.requestId}</small>}</div>}
      <div className="knowledge-trace-axis"><span>阶段 / 实际耗时</span><div>{[0, 1, 2, 3, 4].map((part) => <small key={part}>{traceDuration(Math.round(total * part / 4))}</small>)}</div></div>
      <Trace className="knowledge-trace-list"><div className={`knowledge-trace-stage is-${trace.status === "processing" ? "running" : trace.status}`}><TraceLine><TraceIcon><Circle size={8} fill="currentColor" /></TraceIcon><TraceTitle>知识处理 · ROOT</TraceTitle><TraceDescription>{traceDuration(trace.durationMs)}</TraceDescription><span className="knowledge-trace-track" aria-hidden="true"><span style={{ left: 0, width: "100%" }} /></span></TraceLine></div>{trace.spans.map((span) => {
        const status = span.status === "running" && trace.finishedAt ? "cancelled" : span.status;
        const start = Math.min(span.startMs / total * 100, 100);
        const width = Math.min(Math.max((span.endMs - span.startMs) / total * 100, 0.4), 100 - start);
        return <TraceCollapsible key={span.stage} className={`knowledge-trace-stage is-${status}`}><TraceCollapsibleTrigger><TraceLine status={status === "failed" ? "error" : status === "running" ? "running" : status === "pending" || status === "skipped" ? "pending" : undefined}><TraceIcon><Circle size={8} fill="currentColor" /></TraceIcon><TraceTitle>{stages[span.stage]}</TraceTitle><TraceDescription>{span.runs ? traceDuration(span.durationMs) : "—"}</TraceDescription><span className="knowledge-trace-track" aria-hidden="true">{span.runs > 0 && <span style={{ left: `${start}%`, width: `${width}%` }} />}</span></TraceLine></TraceCollapsibleTrigger><TraceCollapsibleContent><dl><dt>状态</dt><dd>{statuses[status]}</dd><dt>执行次数</dt><dd>{span.runs}</dd>{span.details.map((detail) => <div key={detail.label}><dt>{detail.label}</dt><dd>{detail.value}</dd></div>)}{span.errorCode && <><dt>错误码</dt><dd>{span.errorCode}</dd><dt>错误详情</dt><dd>{span.errorMessage}</dd><dt>请求 ID</dt><dd>{span.requestId}</dd></>}</dl></TraceCollapsibleContent></TraceCollapsible>;
      })}</Trace><small>点击阶段查看详情。多批次阶段的耗时为累计执行时间，时间条表示首批到末批的时间范围；最多保留最近 5 次尝试。</small>
    </>}
  </Dialog.Content></Dialog.Portal></Dialog.Root>;
}
