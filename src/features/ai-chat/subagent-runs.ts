import { useQuery } from "@tanstack/react-query";
import { commands, type AiSubagentRun } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

export const branchStates = {
  queued: "排队中",
  running: "执行中",
  cancelling: "中断中",
  paused: "待确认继续",
  interrupted: "已中断",
  succeeded: "已完成",
  failed: "失败",
} satisfies Record<AiSubagentRun["state"], string>;

export function acceptsMail(state: AiSubagentRun["state"]) {
  return state === "running" || state === "queued";
}

export function indexSubagentRuns(items: readonly AiSubagentRun[]) {
  const byId = new Map<string, AiSubagentRun[]>();
  const byCall = new Map<string, AiSubagentRun[]>();
  for (const item of items) {
    const group = byId.get(item.id) ?? [];
    group.push(item);
    byId.set(item.id, group);
    if (item.parentCallId) byCall.set(item.parentCallId, group);
  }
  for (const group of byId.values()) group.sort((a, b) => a.ordinal - b.ordinal);
  return byCall;
}

export const branchQueryKey = (conversationId: string) => ["chat-subagent-runs", conversationId] as const;

export function useSubagentRuns(conversationId: string, visible: boolean) {
  return useQuery({
    queryKey: branchQueryKey(conversationId),
    enabled: visible && !!conversationId,
    queryFn: async () => {
      const data = await commandData(commands.controlAiSubagent(conversationId, { action: "list" }));
      if (data.kind !== "runs") throw new Error("子智能体记录异常");
      return data.items;
    },
    select: indexSubagentRuns,
    gcTime: 0, retry: false,
    refetchInterval: query => !query.state.error && query.state.data?.some(item =>
      acceptsMail(item.state) || item.state === "cancelling") ? 2500 : false,
  });
}
