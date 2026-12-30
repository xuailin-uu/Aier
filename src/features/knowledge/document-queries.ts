import { queryOptions } from "@tanstack/react-query";
import { commands } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

// Each observer owns only the read side. Detaching a pane must never stop
// parsing, embedding or an upload that the host has already accepted.
export function documentListOptions(knowledgeBaseId: string, active: boolean) {
  return queryOptions({
    queryKey: ["knowledge", "documents", knowledgeBaseId] as const,
    queryFn: () => commandData(commands.listKnowledgeDocuments({ knowledgeBaseId })),
    enabled: active,
    subscribed: active,
    gcTime: 0,
    refetchInterval: query => active && query.state.data?.some(doc =>
      doc.status === "waiting" || doc.status === "processing") ? 2000 : false,
  });
}
