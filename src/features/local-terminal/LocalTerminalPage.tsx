import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { useQuery } from "@tanstack/react-query";
import {
  ChevronDown,
  Files,
  History,
  ListChecks,
  MoreHorizontal,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  SplitSquareHorizontal,
  TerminalSquare,
  X,
} from "lucide-react";
import { DropdownMenu } from "radix-ui";

import { commands } from "../../lib/ipc/bindings";
import type {
  CommandBlock,
  DirectoryEntry,
  FileOperationEvent,
  SessionColor,
  ShellCapabilities,
  ShellKind,
  ShellProfile,
  TerminalTabSnapshot,
} from "../../lib/ipc/bindings";
import { CommandBlockList } from "./CommandBlockList";
import { FileTree } from "./FileTree";
import { commandData, errorMessage } from "./ipc";
import {
  NewSessionDialog,
  RecentCommandsDialog,
  SideDrawer,
  TextPromptDialog,
} from "./TerminalDialogs";
import { activeSession, TerminalPane, type PaneSessionState } from "./TerminalPane";
import { useTerminalWorkspaceStore } from "./terminal-store";
import type { WorkspaceAction } from "./workspace-model";

const sessionColors: SessionColor[] = ["none", "blue", "cyan", "green", "amber", "purple", "rose"];

export function LocalTerminalPage() {
  const workspace = useTerminalWorkspaceStore((state) => state.workspace);
  const hydrated = useTerminalWorkspaceStore((state) => state.hydrated);
  const hydrate = useTerminalWorkspaceStore((state) => state.hydrate);
  const dispatch = useTerminalWorkspaceStore((state) => state.dispatch);
  const profilesQuery = useQuery({
    queryKey: ["terminal-profiles"],
    queryFn: () => commandData(commands.listTerminalProfiles()),
  });
  const restoreQuery = useQuery({
    queryKey: ["terminal-workspace"],
    queryFn: () => commandData(commands.restoreTerminalWorkspace()),
  });
  const recentQuery = useQuery({
    queryKey: ["recent-terminal-commands"],
    queryFn: () => commandData(commands.listRecentTerminalCommands()),
    enabled: hydrated,
  });
  const [temporaryMode, setTemporaryMode] = useState(false);
  const [newSessionOpen, setNewSessionOpen] = useState(false);
  const [renameTab, setRenameTab] = useState<TerminalTabSnapshot | null>(null);
  const [recentOpen, setRecentOpen] = useState(false);
  const [tasksOpen, setTasksOpen] = useState(false);
  const [fileTreeVisible, setFileTreeVisible] = useState(true);
  const [startedTabs, setStartedTabs] = useState<Set<string>>(() => new Set());
  const [sessions, setSessions] = useState<Map<string, PaneSessionState>>(() => new Map());
  const [blocksByPane, setBlocksByPane] = useState<Map<string, CommandBlock[]>>(() => new Map());
  const [fileTasks, setFileTasks] = useState<Map<string, FileOperationEvent>>(() => new Map());
  const [cwdRevision, setCwdRevision] = useState<Map<string, number>>(() => new Map());
  const writersRef = useRef<Map<string, (value: string) => void>>(new Map());

  const profiles = profilesQuery.data ?? [];
  const fallbackShell = useMemo(() => preferredShell(profiles), [profiles]);
  const activeTab = workspace.tabs.find((tab) => tab.id === workspace.activeTabId) ?? workspace.tabs[0];
  const activePane = activeTab?.panes.find((pane) => pane.id === activeTab.activePaneId) ?? activeTab?.panes[0];
  const currentSession = activeSession(sessions, activePane?.id);

  useEffect(() => {
    if (hydrated || profilesQuery.isPending || restoreQuery.isPending) return;
    if (profilesQuery.isError) return;
    if (restoreQuery.isError) setTemporaryMode(true);
    hydrate(restoreQuery.data ?? null, fallbackShell);
  }, [
    fallbackShell,
    hydrate,
    hydrated,
    profilesQuery.isError,
    profilesQuery.isPending,
    restoreQuery.data,
    restoreQuery.isError,
    restoreQuery.isPending,
  ]);

  useEffect(() => {
    if (!hydrated) return;
    setStartedTabs((current) => new Set(current).add(workspace.activeTabId));
  }, [hydrated, workspace.activeTabId]);

  useEffect(() => {
    if (!hydrated || temporaryMode) return;
    const timer = window.setTimeout(() => {
      void commandData(commands.saveTerminalWorkspace({ snapshot: workspace })).catch(() => {
        setTemporaryMode(true);
      });
    }, 350);
    return () => window.clearTimeout(timer);
  }, [hydrated, temporaryMode, workspace]);

  useEffect(() => {
    const existing = new Set(workspace.tabs.map((tab) => tab.id));
    setStartedTabs((current) => new Set([...current].filter((id) => existing.has(id))));
  }, [workspace.tabs]);

  const scopeQuery = useQuery({
    queryKey: [
      "directory-scope",
      currentSession?.sessionId,
      activePane ? cwdRevision.get(activePane.id) ?? 0 : 0,
    ],
    queryFn: () =>
      commandData(commands.openDirectoryScope({ sessionId: currentSession?.sessionId ?? "" })),
    enabled: Boolean(currentSession && activePane),
  });

  const onSessionReady = useCallback(
    (paneId: string, sessionId: string | null, capabilities: ShellCapabilities | null) => {
      setSessions((current) => {
        const next = new Map(current);
        if (sessionId && capabilities) next.set(paneId, { sessionId, capabilities });
        else next.delete(paneId);
        return next;
      });
    },
    [],
  );
  const onBlocksChange = useCallback((paneId: string, blocks: CommandBlock[]) => {
    setBlocksByPane((current) => new Map(current).set(paneId, blocks));
  }, []);
  const onFileTaskEvent = useCallback((event: FileOperationEvent) => {
    setFileTasks((current) => {
      const previous = current.get(event.taskId);
      if (previous && previous.sequence >= event.sequence) return current;
      const next = new Map(current).set(event.taskId, event);
      while (next.size > 100) {
        const oldest = next.keys().next().value;
        if (oldest === undefined) break;
        next.delete(oldest);
      }
      return next;
    });
  }, []);
  const registerWriter = useCallback(
    (paneId: string, writer: ((value: string) => void) | null) => {
      if (writer) writersRef.current.set(paneId, writer);
      else writersRef.current.delete(paneId);
    },
    [],
  );

  const createTab = (shellKind: ShellKind, cwd?: string | null) => {
    dispatch(cwd === undefined ? { type: "addTab", shellKind } : { type: "addTab", shellKind, cwd });
    setNewSessionOpen(false);
  };

  const openTerminalAt = (entry: DirectoryEntry) => {
    if (!activeTab || !activePane) return;
    if (activeTab.panes.length === 1) {
      dispatch({
        type: "splitTab",
        tabId: activeTab.id,
        shellKind: activePane.shellKind,
        cwd: entry.displayPath,
      });
    } else {
      createTab(activePane.shellKind, entry.displayPath);
    }
  };

  if (profilesQuery.isPending || !hydrated) {
    return <div className="terminal-loading"><TerminalSquare size={22} />正在初始化本地终端…</div>;
  }
  if (profilesQuery.isError) {
    return (
      <div className="terminal-fatal">
        <TerminalSquare size={28} />
        <h1>无法读取本地 Shell</h1>
        <p>{errorMessage(profilesQuery.error)}</p>
        <button className="button button--primary" type="button" onClick={() => void profilesQuery.refetch()}>
          重试
        </button>
      </div>
    );
  }

  return (
    <div className="terminal-workspace">
      <header className="terminal-tabs" aria-label="终端会话标签">
        <div className="terminal-tabs__list">
          {workspace.tabs.map((tab) => (
            <div className={tab.id === workspace.activeTabId ? "terminal-tab is-active" : "terminal-tab"} key={tab.id}>
              <button
                className="terminal-tab__select"
                type="button"
                title={tab.title}
                onDoubleClick={() => setRenameTab(tab)}
                onClick={() => dispatch({ type: "activateTab", tabId: tab.id })}
              >
                <span className={`session-color session-color--${tab.color}`} aria-hidden="true" />
                <span>{tab.title}</span>
              </button>
              <DropdownMenu.Root>
                <DropdownMenu.Trigger className="terminal-tab__menu" aria-label={`${tab.title} 菜单`}>
                  <MoreHorizontal size={14} />
                </DropdownMenu.Trigger>
                <DropdownMenu.Portal>
                  <DropdownMenu.Content className="context-menu" align="start">
                    <DropdownMenu.Item className="context-menu__item" onSelect={() => setRenameTab(tab)}>
                      重命名
                    </DropdownMenu.Item>
                    <DropdownMenu.Sub>
                      <DropdownMenu.SubTrigger className="context-menu__item">
                        颜色标记 <ChevronDown size={13} />
                      </DropdownMenu.SubTrigger>
                      <DropdownMenu.Portal>
                        <DropdownMenu.SubContent className="context-menu context-menu--colors">
                          {sessionColors.map((color) => (
                            <DropdownMenu.Item
                              className="context-menu__item"
                              key={color}
                              onSelect={() => dispatch({ type: "setTabColor", tabId: tab.id, color })}
                            >
                              <span className={`session-color session-color--${color}`} />
                              {color === "none" ? "无" : color}
                            </DropdownMenu.Item>
                          ))}
                        </DropdownMenu.SubContent>
                      </DropdownMenu.Portal>
                    </DropdownMenu.Sub>
                    <DropdownMenu.Separator />
                    <DropdownMenu.Item
                      className="context-menu__item is-destructive"
                      onSelect={() => dispatch({ type: "closeTab", tabId: tab.id, fallbackShell })}
                    >
                      关闭标签
                    </DropdownMenu.Item>
                  </DropdownMenu.Content>
                </DropdownMenu.Portal>
              </DropdownMenu.Root>
              <button
                className="terminal-tab__close"
                type="button"
                aria-label={`关闭 ${tab.title}`}
                onClick={() => dispatch({ type: "closeTab", tabId: tab.id, fallbackShell })}
              >
                <X size={13} />
              </button>
            </div>
          ))}
          <button className="terminal-tabs__new" type="button" title="新建标签" onClick={() => setNewSessionOpen(true)}>
            <Plus size={15} />
          </button>
        </div>
        <div className="terminal-toolbar">
          {temporaryMode && <span className="badge badge--warning">临时模式</span>}
          <button
            className="toolbar-button"
            type="button"
            disabled={!activeTab || activeTab.panes.length >= 2}
            onClick={() =>
              activeTab && activePane && dispatch({
                type: "splitTab",
                tabId: activeTab.id,
                shellKind: activePane.shellKind,
                cwd: activePane.lastKnownCwd,
              })
            }
          >
            <SplitSquareHorizontal size={15} />分屏
          </button>
          <button className="toolbar-button" type="button" onClick={() => setRecentOpen(true)}>
            <History size={15} />最近命令
          </button>
          <button className="toolbar-button" type="button" onClick={() => setTasksOpen(true)}>
            <ListChecks size={15} />任务记录
          </button>
          <button className="icon-button" type="button" title={fileTreeVisible ? "隐藏文件树" : "显示文件树"} onClick={() => setFileTreeVisible((value) => !value)}>
            {fileTreeVisible ? <PanelRightClose size={16} /> : <PanelRightOpen size={16} />}
          </button>
        </div>
      </header>

      <div className="terminal-workspace__body">
        <main className="terminal-stage">
          {[...startedTabs].map((tabId) => {
            const tab = workspace.tabs.find((item) => item.id === tabId);
            if (!tab) return null;
            const visible = tab.id === workspace.activeTabId;
            return (
              <TerminalTabView
                key={tab.id}
                tab={tab}
                visible={visible}
                dispatch={dispatch}
                onSessionReady={onSessionReady}
                onBlocksChange={onBlocksChange}
                registerWriter={registerWriter}
                onCwdChange={(paneId, cwd) => {
                  dispatch({ type: "setPaneCwd", paneId, cwd });
                  setCwdRevision((current) =>
                    new Map(current).set(paneId, (current.get(paneId) ?? 0) + 1),
                  );
                }}
              />
            );
          })}
        </main>
        {fileTreeVisible && (
          <>
            <PanelResizer
              label="调整文件树宽度"
              onMove={(delta) => dispatch({ type: "setFileTreeWidth", width: workspace.fileTreeWidth - delta })}
            />
            <div className="file-tree-panel" style={{ width: workspace.fileTreeWidth }}>
              {currentSession && activePane && scopeQuery.data ? (
                <FileTree
                  key={scopeQuery.data.id}
                  scope={scopeQuery.data}
                  sessionId={currentSession.sessionId}
                  shellKind={activePane.shellKind}
                  capabilities={currentSession.capabilities}
                  onOpenTerminal={openTerminalAt}
                  onTaskEvent={onFileTaskEvent}
                />
              ) : (
                <div className="file-tree-placeholder">
                  <Files size={20} />
                  <strong>{scopeQuery.isError ? "目录不可用" : "等待终端目录"}</strong>
                  <span>{scopeQuery.isError ? errorMessage(scopeQuery.error) : "Shell 启动后会加载活动窗格目录"}</span>
                </div>
              )}
            </div>
          </>
        )}
      </div>

      <NewSessionDialog
        open={newSessionOpen}
        profiles={profiles}
        onOpenChange={setNewSessionOpen}
        onChoose={createTab}
      />
      <TextPromptDialog
        open={renameTab !== null}
        title="重命名会话标签"
        label="标签名称"
        initialValue={renameTab?.title ?? ""}
        onOpenChange={(open) => !open && setRenameTab(null)}
        onSubmit={(title) => {
          const tab = renameTab;
          setRenameTab(null);
          if (tab) dispatch({ type: "renameTab", tabId: tab.id, title });
        }}
      />
      <RecentCommandsDialog
        open={recentOpen}
        commands={recentQuery.data ?? []}
        onOpenChange={setRecentOpen}
        onInsert={(command) => {
          setRecentOpen(false);
          if (activePane) writersRef.current.get(activePane.id)?.(command);
        }}
      />
      <TaskRecordsDrawer
        open={tasksOpen}
        workspaceTabs={workspace.tabs}
        blocks={[...blocksByPane.values()].flat()}
        fileTasks={[...fileTasks.values()]}
        onOpenChange={setTasksOpen}
        onLocate={(block) => {
          const tab = workspace.tabs.find((item) => item.panes.some((pane) => pane.id === block.paneId));
          if (!tab) return;
          dispatch({ type: "activateTab", tabId: tab.id });
          dispatch({ type: "activatePane", tabId: tab.id, paneId: block.paneId });
          setTasksOpen(false);
        }}
      />
    </div>
  );
}

type TerminalTabViewProps = {
  tab: TerminalTabSnapshot;
  visible: boolean;
  dispatch: (action: WorkspaceAction) => void;
  onSessionReady: (
    paneId: string,
    sessionId: string | null,
    capabilities: ShellCapabilities | null,
  ) => void;
  onBlocksChange: (paneId: string, blocks: CommandBlock[]) => void;
  registerWriter: (paneId: string, writer: ((value: string) => void) | null) => void;
  onCwdChange: (paneId: string, cwd: string | null) => void;
};

function TerminalTabView({
  tab,
  visible,
  dispatch,
  onSessionReady,
  onBlocksChange,
  registerWriter,
  onCwdChange,
}: TerminalTabViewProps) {
  return (
    <div className={visible ? "terminal-tab-view" : "terminal-tab-view is-hidden"} aria-hidden={!visible}>
      {tab.panes.map((pane, index) => (
        <div
          className="terminal-pane-slot"
          key={pane.id}
          style={{ flexBasis: tab.panes.length === 1 ? "100%" : `${index === 0 ? tab.splitRatio : 100 - tab.splitRatio}%` }}
        >
          <TerminalPane
            pane={pane}
            active={visible && pane.id === tab.activePaneId}
            visible={visible}
            canClose={tab.panes.length > 1}
            onActivate={() => dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id })}
            onClose={() => dispatch({ type: "closePane", tabId: tab.id, paneId: pane.id })}
            onCwdChange={(cwd) => onCwdChange(pane.id, cwd)}
            onSessionReady={onSessionReady}
            onBlocksChange={onBlocksChange}
            registerWriter={registerWriter}
          />
          {index === 0 && tab.panes.length === 2 && (
            <PanelResizer
              label="调整终端分屏比例"
              onMove={(delta, originWidth) =>
                dispatch({
                  type: "setSplitRatio",
                  tabId: tab.id,
                  ratio: tab.splitRatio + (delta / originWidth) * 100,
                })
              }
            />
          )}
        </div>
      ))}
    </div>
  );
}

function PanelResizer({
  label,
  onMove,
}: {
  label: string;
  onMove: (delta: number, originWidth: number) => void;
}) {
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = event.clientX;
    const originWidth = event.currentTarget.parentElement?.getBoundingClientRect().width ?? 1;
    const move = (moveEvent: PointerEvent) => onMove(moveEvent.clientX - start, originWidth);
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up, { once: true });
  };
  return <div className="panel-resizer" role="separator" aria-label={label} onPointerDown={onPointerDown} />;
}

function TaskRecordsDrawer({
  open,
  workspaceTabs,
  blocks,
  fileTasks,
  onOpenChange,
  onLocate,
}: {
  open: boolean;
  workspaceTabs: TerminalTabSnapshot[];
  blocks: CommandBlock[];
  fileTasks: FileOperationEvent[];
  onOpenChange: (open: boolean) => void;
  onLocate: (block: CommandBlock) => void;
}) {
  const [tabId, setTabId] = useState("all");
  const [shell, setShell] = useState<"all" | ShellKind>("all");
  const [state, setState] = useState<"all" | CommandBlock["state"]>("all");
  const paneIds = useMemo(
    () => new Set(workspaceTabs.find((tab) => tab.id === tabId)?.panes.map((pane) => pane.id) ?? []),
    [tabId, workspaceTabs],
  );
  const visible = blocks
    .filter((block) => tabId === "all" || paneIds.has(block.paneId))
    .filter((block) => shell === "all" || block.shellKind === shell)
    .filter((block) => state === "all" || block.state === state)
    .sort((left, right) => right.startedAt.localeCompare(left.startedAt));
  const visibleFileTasks = fileTasks
    .slice()
    .reverse()
    .filter(() => tabId === "all" && shell === "all")
    .filter((event) => {
      if (state === "all") return true;
      if (event.type === "failed") return state === "failed";
      if (event.type === "completed") return state === "succeeded";
      return state === "running";
    });
  return (
    <SideDrawer open={open} title="任务记录" onOpenChange={onOpenChange}>
      <div className="task-filters">
        <select aria-label="标签筛选" value={tabId} onChange={(event) => setTabId(event.target.value)}>
          <option value="all">全部标签</option>
          {workspaceTabs.map((tab) => <option value={tab.id} key={tab.id}>{tab.title}</option>)}
        </select>
        <select aria-label="Shell 筛选" value={shell} onChange={(event) => setShell(event.target.value as "all" | ShellKind)}>
          <option value="all">全部 Shell</option>
          <option value="powerShell7">PowerShell 7</option>
          <option value="windowsPowerShell">Windows PowerShell</option>
          <option value="cmd">CMD</option>
        </select>
        <select aria-label="状态筛选" value={state} onChange={(event) => setState(event.target.value as "all" | CommandBlock["state"])}>
          <option value="all">全部状态</option>
          <option value="running">运行中</option>
          <option value="succeeded">成功</option>
          <option value="failed">失败</option>
          <option value="interrupted">中断</option>
          <option value="completedUnknown">已完成</option>
        </select>
      </div>
      <div className="task-records">
        {visibleFileTasks.length > 0 && (
          <div className="file-task-records">
            {visibleFileTasks.map((event) => (
              <div className={`file-task-record file-task-record--${event.type}`} key={event.taskId}>
                <strong>{fileOperationLabel(event.operation)}</strong>
                <span>{fileOperationStatus(event)}</span>
                <code title={event.taskId}>{event.taskId}</code>
              </div>
            ))}
          </div>
        )}
        <CommandBlockList blocks={visible} onLocate={onLocate} />
      </div>
    </SideDrawer>
  );
}

function fileOperationLabel(operation: FileOperationEvent["operation"]): string {
  switch (operation) {
    case "copy":
      return "复制文件";
    case "move":
      return "移动文件";
    case "restore":
      return "恢复文件";
  }
}

function fileOperationStatus(event: FileOperationEvent): string {
  switch (event.type) {
    case "started":
      return `准备处理 ${event.totalEntries} 项`;
    case "progress":
      return `${event.completedEntries} / ${event.totalEntries}`;
    case "completed":
      return `完成 ${event.changedEntries} 项${event.skipped ? `，跳过 ${event.skipped} 项` : ""}`;
    case "failed":
      return event.error.message;
  }
}

function preferredShell(profiles: ShellProfile[]): ShellKind {
  const order: ShellKind[] = ["powerShell7", "windowsPowerShell", "cmd", "wslDefault"];
  return order.find((kind) => profiles.some((profile) => profile.kind === kind && profile.available)) ?? "powerShell7";
}
