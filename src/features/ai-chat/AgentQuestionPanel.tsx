import { useChatOwner } from "./chat-view";
import { useWorkspaceVisible } from "../../lib/workspace-resources";
import AntImage from "antd/es/image";
import { ChevronLeft, ChevronRight, CircleHelp, Pencil, X } from "lucide-react";
import { Collapsible } from "radix-ui";
import { toast } from "sonner";
import { useEffect, useId, useRef, useState } from "react";
import { ToggleGroup, ToggleGroupItem } from "../../components/ui/ToggleGroup";
import type { AgentAction, AgentQuestionAnswer, AgentQuestionBatch } from "../../lib/ipc/bindings";

type Props = {
  batch: AgentQuestionBatch;
  onAnswer: (action: AgentAction) => Promise<void>;
};

export function AgentQuestionPanel({ batch, onAnswer }: Props) {
  const heading = useId();
  const [page, setPage] = useState(() => Math.max(0, batch.answers.findIndex(answer => answer === null)));
  const [drafts, setDrafts] = useState<Record<number, AgentQuestionAnswer>>({});
  const [sending, setSending] = useState(false);
  const visible = useWorkspaceVisible();
  useChatOwner(sending || Object.keys(drafts).length > 0);
  const inFlight = useRef(false);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!visible || batch.expiresAtMs === 0) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [batch.expiresAtMs, visible]);
  const question = batch.questions[page];
  const details = batch.commandDetails;
  const authorizationImage = batch.authorizationImage;
  const seconds = batch.expiresAtMs === 0 ? undefined : Math.max(0, Math.ceil((batch.expiresAtMs - now) / 1000));
  if (!question || seconds === 0) return null;
  const answer = drafts[page] ?? batch.answers[page];
  const selected = answer && typeof answer === "object" && answer.choice !== undefined ? String(answer.choice) : "";
  const custom = answer && typeof answer === "object" && answer.custom !== undefined ? answer.custom : "";
  const next = batch.questions.findIndex((_, i) => i > page && !batch.answers[i]);
  const nextPage = next >= 0 ? next : batch.questions.findIndex((_, i) => i !== page && !batch.answers[i]);
  const draft = (value: AgentQuestionAnswer) => setDrafts(current => ({ ...current, [page]: value }));

  async function submit(value?: AgentQuestionAnswer) {
    if (inFlight.current) return;
    inFlight.current = true;
    setSending(true);
    try {
      await onAnswer(value === undefined
        ? { skipQuestions: { id: batch.id } }
        : { answerQuestion: { id: batch.id, index: page, answer: value } });
      if (value !== undefined) {
        draft(value);
        if (nextPage >= 0) setPage(nextPage);
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "无法提交回答");
    } finally {
      setSending(false);
      inFlight.current = false;
    }
  }

  return (
    <section className={authorizationImage ? "ai-chat-questions ai-chat-questions--authorization" : "ai-chat-questions"} aria-labelledby={heading}>
      <header>
        <CircleHelp aria-hidden="true" size={16} /><span>{authorizationImage ? "设备授权" : details ? "操作确认" : "问题"}</span>
        {seconds !== undefined && <span className="ai-chat-questions__timeout" title={authorizationImage ? "二维码的剩余有效期" : details ? "到时跳过本次操作" : "到时将为未回答的问题采用推荐项"}>
          {seconds} 秒后{authorizationImage ? "过期" : details ? "跳过" : "采用推荐项"}
        </span>}
        {!details && <>
          <button type="button" className="icon-button" aria-label="上一题" disabled={sending || page === 0}
            onClick={() => setPage(page - 1)}><ChevronLeft size={16} /></button>
          <span aria-live="polite">{page + 1} / {batch.questions.length}{answer === "skip" ? " · 已跳过" : ""}</span>
          <button type="button" className="icon-button" aria-label="下一题" disabled={sending || page + 1 === batch.questions.length}
            onClick={() => setPage(page + 1)}><ChevronRight size={16} /></button>
        </>}
        <button type="button" className="icon-button" aria-label="关闭并跳过剩余问题" title="关闭并跳过剩余问题"
          disabled={sending} onClick={() => void submit()}><X size={16} /></button>
      </header>
      <div className="ai-chat-questions__body">
        <h3 id={heading}>{question.question}</h3>
        {authorizationImage ? (
          <AntImage
            rootClassName="ai-chat-authorization-image"
            alt="设备授权登录二维码"
            preview={false}
            src={`data:image/png;base64,${authorizationImage}`}
          />
        ) : details ? <>
          <p>{question.options[0]?.description}</p>
          <Collapsible.Root className="ai-chat-agent-tool">
            <Collapsible.Trigger className="ai-chat-agent-tool__trigger">
              查看操作详情<ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
            </Collapsible.Trigger>
            <Collapsible.Content className="ai-chat-agent-tool__payload"><pre>{details}</pre></Collapsible.Content>
          </Collapsible.Root>
        </> : <ToggleGroup type="single" orientation="vertical" aria-labelledby={heading} disabled={sending}
          value={selected} onValueChange={value => { if (value) draft({ choice: Number(value) }); }}>
          {question.options.map((option, index) => (
            <ToggleGroupItem key={option.label} value={String(index)}>
              <span className="ai-chat-questions__number">{index + 1}</span>
              <span><strong>{option.label}</strong>
                {index === question.recommendedIndex && <small>推荐</small>}
                <span className="ai-chat-questions__description">{option.description}</span>
              </span>
            </ToggleGroupItem>
          ))}
        </ToggleGroup>}
      </div>
      <footer>
        {details || authorizationImage ? <>
          <button type="button" className="ai-chat-questions__skip" disabled={sending}
            onClick={() => void submit({ choice: 1 })}>{question.options[1]?.label}</button>
          <button type="button" className="ai-chat-questions__submit" disabled={sending}
            onClick={() => void submit({ choice: 0 })}>{question.options[0]?.label}</button>
        </> : <>
          <label><Pencil aria-hidden="true" size={15} />
            <input aria-label="自定义回答" placeholder="或自行撰写回复" maxLength={1000} value={custom} disabled={sending}
              onChange={e => draft({ custom: e.target.value })} onKeyDown={e => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing && custom.trim()) void submit({ custom: custom.trim() });
              }} />
          </label>
          <button className="ai-chat-questions__skip" type="button" disabled={sending}
            onClick={() => void submit("skip")}>跳过</button>
          <button className="ai-chat-questions__submit" type="button" disabled={sending || (!selected && !custom.trim())}
            onClick={() => { if (answer) void submit(answer); }}>{nextPage >= 0 ? "下一步" : "提交"}</button>
        </>}
      </footer>
    </section>
  );
}
