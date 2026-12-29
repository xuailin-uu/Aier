import { createContext, useContext } from "react";

import { commands } from "../../lib/ipc/bindings";
import { commandData, type CommandResult } from "../local-terminal/ipc";

export const TeamRunContext = createContext(false);

export function useRunEvidence() {
  return runEvidence(useContext(TeamRunContext));
}

export function runEvidence(team: boolean) {
  return {
    async read<T>(context: { readonly signal: AbortSignal }, request: () => Promise<CommandResult<T>>) {
      // Only team observers cancel on detach. A reopened record must reauthorize even while the old IPC is pending.
      const signal = team ? context.signal : undefined;
      signal?.throwIfAborted();
      const value = await commandData(request());
      signal?.throwIfAborted();
      return value;
    },
    key: (name: string) => team ? "team-" + name : name,
    output: team ? commands.readAiTeamToolOutputPage : commands.readAiToolOutputPage,
    files: team ? commands.readAiTeamDiffFiles : commands.readAiAgentDiffFiles,
    preview: team ? commands.readAiTeamDiffPreview : commands.readAiAgentDiffPreview,
    text: team ? commands.readAiTeamDiffText : commands.readAiAgentDiffText,
    bytes: team ? commands.readAiTeamArtifactBytes : commands.readAiAgentArtifactBytes,
    artifacts: team ? commands.readAiTeamArtifacts : commands.readAiAgentArtifacts,
    image: team ? commands.readAiTeamImage : commands.readAiAgentImage,
  };
}
