import { Layers } from "lucide-react";
import { lazy, Suspense, useRef, useState } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";
import type { AiChatMessage } from "../../lib/ipc/bindings";

const ChatArtifacts = lazy(() => import("./ChatArtifacts"));

export function ChatArtifactsButton({ conversationId, pageSize, latest, messages = [] }: {
  conversationId: string | undefined;
  pageSize: number;
  latest: AiChatMessage | undefined;
  messages?: readonly AiChatMessage[];
}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger asChild>
      <button type="button" className="icon-button ai-chat-companion-action" ref={trigger}
        title="会话摘要" aria-label="会话摘要" aria-pressed={open} disabled={!conversationId}>
        <Layers size={16} aria-hidden="true" />
      </button>
    </PopoverTrigger>
    {open && conversationId && <PopoverContent className="chat-artifacts" aria-label="会话摘要" align="end"
      collisionBoundary={trigger.current?.closest(".ai-chat-primary-pane") ?? []} collisionPadding={8}>
      <Suspense fallback={<span role="status">正在加载摘要…</span>}>
        <ChatArtifacts conversationId={conversationId} pageSize={pageSize} revision={latest?.id + "/" + latest?.status} messages={messages} />
      </Suspense>
    </PopoverContent>}
  </Popover>;
}
