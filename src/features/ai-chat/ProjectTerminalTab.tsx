import { useWindowVisibility, useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { commands, type ShellKind, type TerminalPaneSnapshot } from "../../lib/ipc/bindings";
import { readProjectTerminalPreference } from "../ai-settings/chat";
import { TerminalPane } from "../local-terminal";
import { commandData, errorMessage } from "../local-terminal/ipc";

const ignore = () => undefined;

export function ProjectTerminalTab({ paneId, path, visible: selected }: { paneId: string; path: string; visible: boolean }) {
  const workspace = useWorkspaceVisible();
  const windowVisible = useWindowVisibility();
  const visible = selected && workspace && windowVisible;
  const [preference, setPreference] = useState(() => visible ? readProjectTerminalPreference() : null);
  useEffect(() => {
    if (visible) setPreference((selected) => selected ?? readProjectTerminalPreference());
  }, [visible]);
  const profiles = useQuery({
    queryKey: ["terminal-profiles"],
    queryFn: () => commandData(commands.listTerminalProfiles()),
    enabled: visible && preference === "powershell",
    staleTime: 30_000,
    retry: false,
  });
  if (!preference) return null;
  if (preference === "powershell" && profiles.isPending) {
    return <p className="ai-project-panel__message" role="status">正在读取终端配置…</p>;
  }
  if (preference === "powershell" && profiles.isError && !profiles.data) {
    return <div className="ai-project-panel__message">
      <p role="alert">{errorMessage(profiles.error)}</p>
      <button type="button" className="button" onClick={() => void profiles.refetch()}>重试</button>
    </div>;
  }
  const shellKind: ShellKind = preference === "cmd" ? "cmd" : preference === "wsl" ? "wslDefault"
    : profiles.data?.some((profile) => profile.kind === "powerShell7" && profile.available)
      ? "powerShell7"
      : "windowsPowerShell";
  return <ProjectTerminal paneId={paneId} path={path} shellKind={shellKind} visible={visible} />;
}

function ProjectTerminal({ paneId, path, shellKind, visible }: { paneId: string; path: string; shellKind: ShellKind; visible: boolean }) {
  useWorkspaceLease("/ai/chat", true);
  const [pane] = useState<TerminalPaneSnapshot>(() => ({
    id: paneId, shellKind, lastKnownCwd: path, terminalAssetId: null,
  }));
  const [attempt, setAttempt] = useState(0);
  return <div className="ai-project-terminal" aria-label="项目终端">
    <TerminalPane
      key={attempt}
      pane={pane}
      active={visible}
      visible={visible}
      onActivate={ignore}
      onNewTerminal={ignore}
      canCreateTerminal={false}
      onReconnect={() => setAttempt((current) => current + 1)}
      onCwdChange={ignore}
      onSessionReady={ignore}
    />
  </div>;
}
