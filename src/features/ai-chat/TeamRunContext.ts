import { createContext, useContext } from "react";

import { commands } from "../../lib/ipc/bindings";

export const TeamRunContext = createContext(false);

export function useRunEvidence() {
  const team = useContext(TeamRunContext);
  return {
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
