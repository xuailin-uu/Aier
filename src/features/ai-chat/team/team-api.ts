import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import { showSaveSuccessToast } from "../../../components/ui";
import { commands, type TeamAction, type TeamState_Serialize as TeamState } from "../../../lib/ipc/bindings";
import { commandData, errorMessage } from "../../local-terminal/ipc";
import { latestTeam, recoverMessages } from "./team-sync";

export type { TeamAction, TeamState_Serialize as TeamState, TeamRoom, TeamTurn_Serialize as TeamTurn, TeamJob_Serialize as TeamJob, TeamMember, TeamMessage, TeamIdentity, TeamFile, TeamNote, TeamRequestUsage } from "../../../lib/ipc/bindings";

const key = ["ai", "team"] as const;

function sync(snapshot: TeamState) {
  return recoverMessages(snapshot, query => commandData(commands.readAiTeamMessages(query)));
}

export function useTeam(enabled: boolean) {
  const client = useQueryClient();
  const [subscriptionError, setSubscriptionError] = useState<unknown>();
  const [generation, setGeneration] = useState(0);
  const [connecting, setConnecting] = useState(false);
  const query = useQuery({
    queryKey: key,
    enabled: false,
    gcTime: 0,
    queryFn: () => commandData(commands.getAiTeam()).then(sync),
    retry: false,
    structuralSharing: (old, next) => latestTeam(old as TeamState | undefined, next as TeamState),
  });
  const { refetch } = query;
  const refreshSnapshot = useCallback(async (): Promise<TeamState> => {
    const snapshot = await commandData(commands.getAiTeam()).then(sync);
    return client.setQueryData<TeamState>(key, old => latestTeam(old, snapshot)) ?? snapshot;
  }, [client]);
  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let busy = true;
    let requested = 0;
    let frame: number | undefined;
    let reconnect = false;
    const channel = new Channel<number>();
    const refresh = async () => {
      if (busy || disposed) return;
      busy = true;
      try {
        while (!disposed && (reconnect || requested > (client.getQueryData<TeamState>(key)?.revision ?? -1))) {
          reconnect = false;
          const before = requested;
          const result = await refetch({ cancelRefetch: false });
          if (result.isError || (!reconnect && before === requested)) break;
        }
      } finally {
        busy = false;
      }
    };
    const schedule = () => {
      if (busy || disposed || frame !== undefined) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        void refresh();
      });
    };
    const restore = () => {
      if (document.visibilityState === "hidden") return;
      reconnect = true;
      schedule();
    };
    window.addEventListener("focus", restore);
    document.addEventListener("visibilitychange", restore);
    channel.onmessage = revision => {
      requested = Math.max(requested, revision);
      schedule();
    };
    const subscription = commandData(commands.subscribeAiTeam(channel)).then(sync).then(snapshot => {
      if (disposed) return;
      setSubscriptionError(undefined);
      client.setQueryData<TeamState>(key, old => latestTeam(old, snapshot));
    }).catch(error => {
      if (!disposed) {
        reconnect = true;
        setSubscriptionError(error);
      }
    }).finally(() => {
      if (!disposed) setConnecting(false);
      busy = false;
      void refresh();
    });
    return () => {
      disposed = true;
      if (frame !== undefined) cancelAnimationFrame(frame);
      window.removeEventListener("focus", restore);
      document.removeEventListener("visibilitychange", restore);
      channel.onmessage = () => {};
      void subscription.then(() => commands.unsubscribeAiTeam(channel.id));
    };
  }, [client, enabled, generation, refetch]);

  const mutation = useMutation({
    mutationFn: (action: TeamAction) => commandData(commands.changeAiTeam(action)).then(sync),
    onSuccess: (snapshot, action) => {
      client.setQueryData<TeamState>(key, old => latestTeam(old, snapshot));
      if (action.kind === "setPrice" || action.kind === "saveMember" || action.kind === "saveRoom" || action.kind === "category" || (action.kind === "note" && !action.edit.delete)) {
        showSaveSuccessToast("已保存");
      }
    },
    onError: error => toast.error(errorMessage(error)),
  });
  return {
    data: query.data,
    error: subscriptionError ?? query.error,
    connecting,
    reconnect: () => {
      setConnecting(true);
      setGeneration(value => value + 1);
    },
    pending: mutation.isPending,
    refresh: refreshSnapshot,
    act: async (action: TeamAction) => { await mutation.mutateAsync(action); },
  };
}
