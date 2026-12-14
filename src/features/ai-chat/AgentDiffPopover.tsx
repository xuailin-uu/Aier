import { FileDiff } from "lucide-react";
import { lazy, memo, Suspense, useEffect, useRef, useState } from "react";

import { MessageAction } from "../../components/ai-elements";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";
import type { AgentChangeSummary, AgentToolCall } from "../../lib/ipc/bindings";
import type { AgentDiffReference } from "./AgentFileDiff";
import { latestAgentFileChange } from "./agent-execution-model";

const AgentFileDiff = lazy(() => import("./AgentFileDiff"));

function FileChangeCounts({ summary }: { summary: AgentChangeSummary }) {
  return <>
    <span>{summary.files} 个文件已变更</span>
    <span data-change="added" aria-label={"新增 " + summary.added + " 行"}>+{summary.added}</span>
    <span data-change="removed" aria-label={"删除 " + summary.removed + " 行"}>-{summary.removed}</span>
  </>;
}

export const AgentFileChanges = memo(function AgentFileChanges({ conversationId, messageId, calls }: {
  conversationId: string;
  messageId: string;
  calls: AgentToolCall[];
}) {
  const change = latestAgentFileChange(calls);
  if (!change) return null;
  if (change.summary.files === 0) {
    return <output className="ai-chat-composer__changes" aria-label="本轮文件差异">
      <FileChangeCounts summary={change.summary} />
    </output>;
  }
  return <AgentDiffPopover reference={{ conversationId, messageId, callId: change.callId }} summary={change.summary} />;
});

export function AgentDiffPopover({ reference, summary }: {
  reference: AgentDiffReference;
  summary?: AgentChangeSummary;
}) {
  const [mode, setMode] = useState<"hover" | "pinned" | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  function cancelClose() {
    clearTimeout(closeTimer.current);
    closeTimer.current = undefined;
  }
  useEffect(() => cancelClose, []);

  function scheduleClose() {
    if (mode !== "hover") return;
    cancelClose();
    // Keep the list open while the pointer crosses the gap to the portal.
    closeTimer.current = setTimeout(() => {
      closeTimer.current = undefined;
      if (!panel.current?.contains(document.activeElement)) {
        setMode(current => current === "hover" ? null : current);
      }
    }, 160);
  }

  const loading = <p className="ai-chat-agent-diff__notice" role="status">正在加载变更文件…</p>;

  return (
    <Popover open={mode !== null} onOpenChange={open => {
      cancelClose();
      setMode(open ? "pinned" : null);
    }}>
      <PopoverTrigger asChild>
        {summary ? (
          <button ref={trigger} type="button" className="ai-chat-composer__changes"
            aria-label={`查看本轮代码差异，${summary.files} 个文件已变更，新增 ${summary.added} 行，删除 ${summary.removed} 行`}
            title={summary.uncounted ? summary.uncounted + " 个二进制或未加载的文件仅计入文件数" : undefined}
            onPointerEnter={event => {
              if (event.pointerType === "touch") return;
              cancelClose();
              setMode(current => current ?? "hover");
            }}
            onPointerLeave={scheduleClose}
            onClick={event => {
              if (mode !== "hover") return;
              event.preventDefault();
              cancelClose();
              setMode("pinned");
              panel.current?.focus({ preventScroll: true });
            }}>
            <FileChangeCounts summary={summary} />
          </button>
        ) : (
          <MessageAction ref={trigger} tooltip="代码差异" className="ai-chat-message__diff-action">
            <FileDiff aria-hidden="true" size={14} />
          </MessageAction>
        )}
      </PopoverTrigger>
      <PopoverContent ref={panel} side="top" collisionPadding={8} tabIndex={-1}
        aria-label="代码差异" className="ai-chat-agent-diff-popover"
        onPointerEnter={cancelClose} onPointerLeave={scheduleClose} onFocusCapture={cancelClose}
        onOpenAutoFocus={event => { if (mode === "hover") event.preventDefault(); }}
        onCloseAutoFocus={event => event.preventDefault()}
        onEscapeKeyDown={() => {
          if (panel.current?.contains(document.activeElement)) trigger.current?.focus({ preventScroll: true });
        }}>
        <Suspense fallback={loading}>
          <AgentFileDiff key={reference.callId} {...reference} />
        </Suspense>
      </PopoverContent>
    </Popover>
  );
}
