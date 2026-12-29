import { ChevronDown, ChevronRight } from "lucide-react";
import { Collapsible } from "radix-ui";
import { lazy, Suspense, useMemo, useState } from "react";
import { toast } from "sonner";

import { JsonCode, MessageResponse } from "../../../components/ai-elements";
import { CopyButton } from "../../../components/ui/CopyButton";
import { AgentFileChanges } from "../AgentDiffPopover";
import { AgentEvidenceView, AgentExecution } from "../AgentThinking";
import { TeamRunContext } from "../TeamRunContext";
import type { TeamJob, TeamTurn } from "./team-api";
import { publicEvidence, publicText } from "./team-public-evidence";
import "./team-execution.css";

const JsonTree = lazy(async () => {
  const { default: JsonView } = await import("@uiw/react-json-view");
  return { default: ({ value }: { value: object }) => (
    <JsonView value={value} displayDataTypes={false} displayObjectSize={false} enableClipboard={false}
      collapsed={3} shortenTextAfterLength={0} highlightUpdates={false}
      style={{ background: "transparent", fontSize: "var(--text-xs)" }}>
      <JsonView.Arrow render={({ style }, { keyName }) =>
        <button type="button" style={style} aria-label={String(keyName ?? "根节点")}
          aria-expanded={style?.transform === "rotate(0deg)"}>
          <ChevronDown size={13} />
        </button>
      } />
    </JsonView>
  ) };
});

function EvidenceValue({ value }: { value: string }) {
  const { text, tree } = useMemo(() => publicEvidence(value), [value]);
  const [raw, setRaw] = useState(false);
  return <div className="team-evidence-value">
    <div className="team-row">
      {tree && <button className="team-link" type="button" onClick={() => setRaw(!raw)}>
        {raw ? "树形视图" : "原始 JSON"}
      </button>}
      <CopyButton text={text} iconOnly idleLabel={tree ? "复制 JSON" : "复制文本"} />
    </div>
    <div className="team-evidence-body team-scroll">
      {tree ? raw ? <JsonCode>{text}</JsonCode>
        : <Suspense fallback={<pre>{text}</pre>}><JsonTree value={tree} /></Suspense>
        : <pre>{text}</pre>}
    </div>
  </div>;
}

const evidenceView = { Value: EvidenceValue, publicText };
const statuses = { completed: "已完成", failed: "失败", streaming: "执行中", cancelled: "已取消" };

function attemptText(message: TeamJob["attempts"][number], job: TeamJob) {
  const body = message.content.trim();
  if (message.status !== "completed" || !(body.startsWith("{") || body.startsWith("```json"))) return message.content;
  try {
    const record: unknown = JSON.parse(body.replace(/^```json\s*|\s*```$/g, ""));
    if (record && typeof record === "object" && "jobId" in record && record.jobId === job.id &&
      "summary" in record && typeof record.summary === "string" && "completed" in record && typeof record.completed === "boolean") {
      return job.report.includes(record.summary) ? "" : record.summary;
    }
  } catch {
    return message.content;
  }
  return message.content;
}

function Attempt({ message, number, job }: { message: TeamJob["attempts"][number]; number: number; job: TeamJob }) {
  const calls = useMemo(() => message.toolCalls.map(call => ({
    ...call,
    name: publicText(call.name),
    arguments: publicEvidence(call.arguments).text,
    output: call.output === null ? null : publicEvidence(call.output).text,
    ...(call.mcpTool && { mcpTool: {
      serviceName: publicText(call.mcpTool.serviceName), toolName: publicText(call.mcpTool.toolName),
    } }),
  })), [message.toolCalls]);
  const content = useMemo(() => attemptText(message, job), [message, job]);
  return <section className="team-attempt" aria-label={`第 ${number} 次执行`}>
    <div className="team-row">
      <strong>第 {number} 次执行 · {statuses[message.status]}</strong>
      <time dateTime={message.createdAt} title={new Date(message.createdAt).toLocaleString("zh-CN")}>
        {new Date(message.createdAt).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}
      </time>
    </div>
    <small>输入 {message.usage.inputTokens ?? "未知"} · 输出 {message.usage.outputTokens ?? "未知"} Token</small>
    {message.agentFailureMessage && <p className="field-error">{publicText(message.agentFailureMessage)}</p>}
    <AgentExecution terminalStatusInToolbar calls={calls} content={content} status={message.status}
      imageOwner={{ conversationId: message.conversationId, messageId: message.id }}
      createdAt={message.createdAt} updatedAt={message.updatedAt} />
    <AgentFileChanges conversationId={message.conversationId} messageId={message.id} calls={calls} />
    {!calls.length && !message.content && <small>
      {message.status === "streaming" ? "等待执行回执" : "未记录正文或工具回执"}
    </small>}
  </section>;
}

const proofLabels = new Map([
  ["text", "文字交付"], ["markdown", "Markdown 文档"], ["command", "命令回执"], ["tool", "工具回执"],
]);

export function TeamExecution({ turn, job }: { turn: TeamTurn; job: TeamJob }) {
  const report = publicText(job.report);
  const dependencies = job.dependsOn.map(id => turn.jobs.find(step => step.id === id)?.goal || "依赖步骤不可用");
  return <section className="team-execution" aria-label="步骤执行记录">
    {turn.exchanges?.filter(item => item.fromJob === job.id || item.toJob === job.id).map(item => {
      const other = turn.jobs.find(step => step.id === (item.fromJob === job.id ? item.toJob : item.fromJob));
      return <p key={item.runId}>{item.kind === "help" ? "请求协助" : "审核退回"} · {publicText(other?.goal || "关联步骤")}<br />{publicText(item.feedback)}</p>;
    })}
    {report && job.status === "done" && <CopyButton text={report} idleLabel="复制报告"
      onCopyError={() => toast.error("复制报告失败，请检查剪贴板权限")} />}
    {report && <MessageResponse>{report}</MessageResponse>}
    {!job.attempts.length && <small>{job.dependsOn.length && job.status === "queued"
      ? "等待前序工作完成" : "暂无执行回执"}</small>}
    <TeamRunContext.Provider value={true}>
      <AgentEvidenceView.Provider value={evidenceView}>
        {job.attempts.map((message, index) => <Attempt key={message.id} message={message} number={index + 1} job={job} />)}
      </AgentEvidenceView.Provider>
    </TeamRunContext.Provider>
    {(job.acceptance || job.proof || dependencies.length > 0) && <Collapsible.Root className="team-step-spec"
      defaultOpen={job.status === "done" || job.status === "failed"}>
      <Collapsible.Trigger className="team-link team-row">
        <ChevronRight aria-hidden size={14} />步骤要求
      </Collapsible.Trigger>
      <Collapsible.Content>
        {job.acceptance && <p>验收条件 · {publicText(job.acceptance)}</p>}
        {!!dependencies.length && <p>依赖 · {publicText(dependencies.join("、"))}</p>}
        {job.proof && <p>依据 · {proofLabels.get(job.proof) ?? publicText(job.proof)}</p>}
      </Collapsible.Content>
    </Collapsible.Root>}
  </section>;
}
