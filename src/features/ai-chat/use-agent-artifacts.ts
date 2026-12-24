import { useRunEvidence } from "./TeamRunContext";
import { skipToken, useQuery } from "@tanstack/react-query";
import { type AgentToolCall } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";
import { latestAgentFileChange } from "./agent-execution-model";

// Older tool receipts included images and non-project files. Resolve those totals from the same
// snapshot as the file list, without rewriting the historical message.
export function useAgentArtifacts(conversationId: string, messageId: string, calls: AgentToolCall[]) {
  const evidence = useRunEvidence();
  const change = latestAgentFileChange(calls);
  const historical = !!change?.summary.files && !change.summary.projectOnly;
  const callId = change?.callId;
  const query = useQuery({
    queryKey: [evidence.key("ai-agent-artifacts"), conversationId, messageId, callId],
    enabled: !!callId && historical,
    queryFn: callId ? () => commandData(evidence.artifacts(conversationId, messageId, callId)) : skipToken,
    gcTime: 0, staleTime: Infinity, retry: false, refetchOnWindowFocus: false,
  });
  if (!change || (historical && !query.data)) return null;
  return {
    callId: change.callId,
    summary: query.data?.summary ?? change.summary,
  };
}
