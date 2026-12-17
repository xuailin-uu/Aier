import { skipToken, useQuery } from "@tanstack/react-query";
import { commands, type AgentToolCall } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";
import { latestAgentFileChange } from "./agent-execution-model";

// Old tool receipts counted images as code. Resolve those totals from the same
// snapshot as the file list, without rewriting the historical message.
export function useAgentArtifacts(conversationId: string, messageId: string, calls: AgentToolCall[]) {
  const change = latestAgentFileChange(calls);
  const count = change?.summary.imageCount;
  const historical = !!change?.summary.files && count == null;
  const callId = change?.callId;
  const query = useQuery({
    queryKey: ["ai-agent-artifacts", conversationId, messageId, callId],
    enabled: !!callId && historical,
    queryFn: callId ? () => commandData(commands.readAiAgentArtifacts(conversationId, messageId, callId)) : skipToken,
    gcTime: 0, staleTime: Infinity, retry: false, refetchOnWindowFocus: false,
  });
  if (!change || (historical && query.isPending)) return null;
  return {
    callId: change.callId,
    summary: query.data?.summary ?? change.summary,
  };
}
