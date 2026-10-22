import { lazy, Suspense, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { LoaderCircle, X } from "lucide-react";
import type { DatabaseConnectionView, TerminalPaneSnapshot } from "../../lib/ipc/bindings";

const TerminalPane = lazy(() => import("../local-terminal").then((module) => ({ default: module.TerminalPane })));

export function DatabaseCommandLine({ connection, database, onClose }: { connection: DatabaseConnectionView; database: string | null; onClose: () => void }) {
  const pane = useRef<TerminalPaneSnapshot>({ id: crypto.randomUUID(), shellKind: "cmd", lastKnownCwd: null, terminalAssetId: null });
  const [attempt, setAttempt] = useState(0);
  return <Dialog.Root open onOpenChange={(open) => { if (!open) onClose(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" />
    <Dialog.Content className="dialog-content database-command-line" aria-describedby={undefined}>
      <div className="dialog-heading"><Dialog.Title>{connection.config.name} · 命令行界面{database ? ` · ${database}` : ""}</Dialog.Title><Dialog.Close className="icon-button" aria-label="关闭命令行界面"><X size={16} /></Dialog.Close></div>
      <div className="database-command-line__terminal"><Suspense fallback={<LoaderCircle className="is-spinning" size={18} aria-label="正在加载命令行" />}><TerminalPane key={attempt} databaseConnectionId={connection.id} database={database} pane={pane.current} active visible recentCommands={[]} onActivate={() => undefined} onNewTerminal={() => undefined} canCreateTerminal={false} onReconnect={() => setAttempt((value) => value + 1)} onCwdChange={() => undefined} onSessionReady={() => undefined} /></Suspense></div>
      <div className="dialog-actions"><Dialog.Close className="button button--secondary">关闭</Dialog.Close></div>
    </Dialog.Content>
  </Dialog.Portal></Dialog.Root>;
}
