import { useWindowVisibility, useWorkspaceVisible } from "../../lib/workspace-resources";
import { lazy, Suspense, useState } from "react";
import { LoaderCircle } from "lucide-react";
import type { DatabaseConnectionView, TerminalPaneSnapshot } from "../../lib/ipc/bindings";

const TerminalPane = lazy(() => import("../local-terminal").then((module) => ({ default: module.TerminalPane })));

export function DatabaseCommandLine({ connection, database, active }: { connection: DatabaseConnectionView; database: string | null; active: boolean }) {
  const workspace = useWorkspaceVisible();
  const windowVisible = useWindowVisibility();
  const visible = active && workspace && windowVisible;
  const [pane] = useState<TerminalPaneSnapshot>(() => ({ id: crypto.randomUUID(), shellKind: "cmd", lastKnownCwd: null, terminalAssetId: null }));
  const [attempt, setAttempt] = useState(0);
  return <div className="database-command-line__terminal" aria-label={`${connection.config.name} 命令行`}><Suspense fallback={<LoaderCircle className="is-spinning" size={18} aria-label="正在加载命令行" />}><TerminalPane key={attempt} databaseConnectionId={connection.id} database={database} pane={pane} active={visible} visible={visible} onActivate={() => undefined} onNewTerminal={() => undefined} canCreateTerminal={false} onReconnect={() => setAttempt((value) => value + 1)} onCwdChange={() => undefined} onSessionReady={() => undefined} /></Suspense></div>;
}
