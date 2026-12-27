import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useEffect } from "react";
import { toast } from "sonner";
import { showSaveSuccessToast } from "../../../components/ui";
import { commands, type TeamAction, type TeamState_Serialize as TeamState } from "../../../lib/ipc/bindings";
import { commandData, errorMessage } from "../../local-terminal/ipc";

export type { TeamAction, TeamState_Serialize as TeamState, TeamRoom, TeamTurn_Serialize as TeamTurn, TeamJob_Serialize as TeamJob, TeamMember } from "../../../lib/ipc/bindings";

const key = ["ai", "team"] as const;

function latest(previous: TeamState | undefined, next: TeamState) {
  return previous && previous.revision > next.revision ? previous : next;
}

export function useTeam(enabled: boolean) {
  const client = useQueryClient();
  const query = useQuery({
    queryKey: key,
    enabled: false,
    gcTime: 0,
    queryFn: () => commandData(commands.getAiTeam()),
    retry: false,
    structuralSharing: (old, next) => latest(old as TeamState | undefined, next as TeamState),
  });
  const { refetch } = query;
  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let busy = true;
    let requested = 0;
    const channel = new Channel<number>();
    const refresh = async () => {
      if (busy || disposed) return;
      busy = true;
      try {
        while (!disposed && requested > (client.getQueryData<TeamState>(key)?.revision ?? -1)) {
          const before = requested;
          const result = await refetch();
          if (result.isError || before === requested) break;
        }
      } finally {
        busy = false;
      }
    };
    channel.onmessage = revision => {
      requested = Math.max(requested, revision);
      void refresh();
    };
    const subscription = commandData(commands.subscribeAiTeam(channel)).then(snapshot => {
      if (!disposed) client.setQueryData<TeamState>(key, old => latest(old, snapshot));
    }).catch(error => {
      if (!disposed) toast.error(errorMessage(error));
    }).finally(() => {
      busy = false;
      void refresh();
    });
    return () => {
      disposed = true;
      channel.onmessage = () => {};
      void subscription.then(() => commands.unsubscribeAiTeam(channel.id));
    };
  }, [client, enabled, refetch]);

  const mutation = useMutation({
    mutationFn: (action: TeamAction) => commandData(commands.changeAiTeam(action)),
    onSuccess: (snapshot, action) => {
      client.setQueryData<TeamState>(key, old => latest(old, snapshot));
      if (action.kind === "saveMember" || action.kind === "saveRoom" || action.kind === "category") {
        showSaveSuccessToast("已保存");
      }
    },
    onError: error => toast.error(errorMessage(error)),
  });
  return {
    data: query.data,
    error: query.error,
    pending: mutation.isPending,
    act: async (action: TeamAction) => { await mutation.mutateAsync(action); },
  };
}
