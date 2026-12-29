import { skipToken, useInfiniteQuery } from "@tanstack/react-query";
import { Layers } from "lucide-react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";
import type { AiChatMessage, AiChatMessagePage } from "../../lib/ipc/bindings";
import { artifactPage } from "./chat-artifacts";
import type { SummaryTarget } from "./companion-panel-model";

const loadSummary = () => import("./ChatArtifacts");
const ChatArtifacts = lazy(loadSummary);

export function ChatArtifactsButton({ conversationId, pageSize, latestPage, messages, onOpenItem }: {
  conversationId: string | undefined;
  pageSize: number;
  latestPage: AiChatMessagePage | null | undefined;
  messages: readonly AiChatMessage[];
  onOpenItem: (target: SummaryTarget) => void;
}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  // Keep ordinary history paging independent of the summary when switching workspaces.
  const source = open ? conversationId : undefined;
  const latest = source ? latestPage?.items.at(-1) : undefined;
  const prepareSummary = () => {
    if (conversationId) void loadSummary().catch(() => {});
  };
  const query = useInfiniteQuery({
    queryKey: ["chat-artifacts", source, latest?.id, latest?.status],
    // Wait for the shared first page. On a history error, let the summary retry independently.
    initialPageParam: null as number | null,
    queryFn: source && latestPage !== undefined
      ? ({ pageParam, signal }) => artifactPage(source, pageSize, pageParam, signal,
        pageParam === null ? latestPage ?? undefined : undefined)
      : skipToken,
    getNextPageParam: page => page.next, gcTime: 0, retry: false, refetchOnWindowFocus: false,
  });
  const { hasNextPage, isFetching, error, fetchNextPage, data } = query;
  useEffect(() => {
    if (source && hasNextPage && !isFetching && !error) void fetchNextPage();
  }, [source, hasNextPage, isFetching, error, fetchNextPage, data]);
  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger asChild>
      <button type="button" className="icon-button ai-chat-companion-action" ref={trigger}
        onPointerEnter={prepareSummary} onFocus={prepareSummary}
        title="会话摘要" aria-label="会话摘要" aria-pressed={open} disabled={!conversationId}>
        <Layers size={16} aria-hidden="true" />
      </button>
    </PopoverTrigger>
    {open && conversationId && <PopoverContent className="chat-artifacts" aria-label="会话摘要" align="end"
      collisionBoundary={trigger.current?.closest(".ai-chat-primary-pane") ?? []} collisionPadding={8}>
      <Suspense fallback={<span role="status">正在加载摘要…</span>}>
        <ChatArtifacts pages={data?.pages} pending={query.isPending || isFetching || (hasNextPage && !error)}
          failed={!!error} retry={() => void query.refetch()} messages={messages}
          onOpenItem={target => {
            onOpenItem(target);
            setOpen(false);
          }} />
      </Suspense>
    </PopoverContent>}
  </Popover>;
}
