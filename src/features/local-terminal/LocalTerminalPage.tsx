import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Check,
  ChevronRight,
  Files,
  LayoutGrid,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  SplitSquareHorizontal,
  TerminalSquare,
  X,
} from "lucide-react";
import { ContextMenu } from "radix-ui";

import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  RecentTerminalCommand,
  SessionColor,
  ShellCapabilities,
  ShellKind,
  ShellProfile,
  TerminalTabSnapshot,
} from "../../lib/ipc/bindings";
import { FileTree } from "./FileTree";
import { commandData, errorMessage } from "./ipc";
import { ShellIcon } from "./ShellIcon";
import type { TextEditorOpenRequest } from "./TextEditorDialog";
import {
  NewSessionDialog,
  TextPromptDialog,
} from "./TerminalDialogs";
import { activeSession, TerminalPane, type PaneSessionState } from "./TerminalPane";
import { useTerminalWorkspaceStore } from "./terminal-store";
import { shellLabel, type WorkspaceAction } from "./workspace-model";

const sessionColors: SessionColor[] = ["none", "blue", "cyan", "green", "amber", "purple", "rose"];
const TextEditorDialog = lazy(async () => {
  const module = await import("./TextEditorDialog");
  return { default: module.TextEditorDialog };
});
const sessionColorLabels: Record<SessionColor, string> = {
  none: "默认",
  blue: "蓝色",
  cyan: "青色",
  green: "绿色",
  amber: "琥珀色",
  purple: "紫色",
  rose: "玫红色",
};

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
  const [overviewOpen, setOverviewOpen] = useState(false);
  const [renameTab, setRenameTab] = useState<TerminalTabSnapshot | null>(null);
  const [fileTreeVisible, setFileTreeVisible] = useState(true);
  const [startedTabs, setStartedTabs] = useState<Set<string>>(() => new Set());
  const [sessions, setSessions] = useState<Map<string, PaneSessionState>>(() => new Map());
  const [cwdRevision, setCwdRevision] = useState<Map<string, number>>(() => new Map());
  const [fileTreeRevision, setFileTreeRevision] = useState(0);
  const [editorRequest, setEditorRequest] = useState<TextEditorOpenRequest | null>(null);
  const editorRequestIdRef = useRef(0);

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
    if (workspace.activeTabId) {
      setStartedTabs((current) => new Set(current).add(workspace.activeTabId));
    }
  }, [hydrated, workspace.activeTabId]);

  useEffect(() => {
    if (hydrated && workspace.tabs.length === 0) setOverviewOpen(true);
  }, [hydrated, workspace.tabs.length]);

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
    gcTime: 0,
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
  const ignoreFileTaskEvent = useCallback(() => undefined, []);
  const createTab = (shellKind: ShellKind, cwd?: string | null) => {
    dispatch(cwd === undefined ? { type: "addTab", shellKind } : { type: "addTab", shellKind, cwd });
    setNewSessionOpen(false);
    setOverviewOpen(false);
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

  const openTextEditor = useCallback((entry: DirectoryEntry) => {
    editorRequestIdRef.current += 1;
    setEditorRequest({ id: editorRequestIdRef.current, entry });
  }, []);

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
          <button
            className={overviewOpen ? "terminal-tabs__overview is-active" : "terminal-tabs__overview"}
            type="button"
            title="会话资产容器"
            aria-label="会话资产容器"
            aria-pressed={overviewOpen}
            onClick={() =>
              setOverviewOpen((value) => (workspace.tabs.length === 0 ? true : !value))
            }
          >
            <LayoutGrid size={15} />
          </button>
          {workspace.tabs.map((tab) => {
            const tabPane = tab.panes.find((pane) => pane.id === tab.activePaneId) ?? tab.panes[0];
            const tabClasses = [
              "terminal-tab",
              `terminal-tab--${tab.color}`,
              tab.color === "none" ? "" : "has-session-color",
              !overviewOpen && tab.id === workspace.activeTabId ? "is-active" : "",
            ].filter(Boolean).join(" ");
            return (
              <ContextMenu.Root key={tab.id}>
                <ContextMenu.Trigger asChild>
                  <div
                    className={tabClasses}
                    onContextMenu={() => dispatch({ type: "activateTab", tabId: tab.id })}
                  >
                    <button
                      className="terminal-tab__select"
                      type="button"
                      title={tab.title}
                      onDoubleClick={() => setRenameTab(tab)}
                      onClick={() => {
                        dispatch({ type: "activateTab", tabId: tab.id });
                        setOverviewOpen(false);
                      }}
                    >
                      {tabPane && <ShellIcon kind={tabPane.shellKind} />}
                      <span>{tab.title}</span>
                    </button>
                    <button
                      className="terminal-tab__close"
                      type="button"
                      aria-label={`关闭 ${tab.title}`}
                      onClick={() => dispatch({ type: "closeTab", tabId: tab.id })}
                    >
                      <X size={14} />
                    </button>
                  </div>
                </ContextMenu.Trigger>
                <ContextMenu.Portal>
                  <ContextMenu.Content className="context-menu">
                    <ContextMenu.Item
                      className="context-menu__item"
                      disabled={tab.panes.length >= 2 || !tabPane}
                      onSelect={() =>
                        tabPane && dispatch({
                          type: "splitTab",
                          tabId: tab.id,
                          shellKind: tabPane.shellKind,
                          cwd: tabPane.lastKnownCwd,
                        })
                      }
                    >
                      <SplitSquareHorizontal size={14} />分屏
                    </ContextMenu.Item>
                    {tab.panes.length > 1 && tabPane && (
                      <ContextMenu.Item
                        className="context-menu__item"
                        onSelect={() => dispatch({ type: "closePane", tabId: tab.id, paneId: tabPane.id })}
                      >
                        <X size={14} />关闭当前分屏
                      </ContextMenu.Item>
                    )}
                    <ContextMenu.Separator />
                    <ContextMenu.Item className="context-menu__item" onSelect={() => setRenameTab(tab)}>
                      重命名
                    </ContextMenu.Item>
                    <ContextMenu.Sub>
                      <ContextMenu.SubTrigger className="context-menu__item">
                        标签颜色 <ChevronRight className="context-menu__chevron" size={13} />
                      </ContextMenu.SubTrigger>
                      <ContextMenu.Portal>
                        <ContextMenu.SubContent className="context-menu context-menu--colors">
                          {sessionColors.map((color) => (
                            <ContextMenu.Item
                              className="context-menu__item"
                              key={color}
                              onSelect={() => dispatch({ type: "setTabColor", tabId: tab.id, color })}
                            >
                              <span className={`session-color-swatch terminal-tab--${color}`} aria-hidden="true" />
                              {sessionColorLabels[color]}
                              {tab.color === color && <Check className="context-menu__check" size={13} />}
                            </ContextMenu.Item>
                          ))}
                        </ContextMenu.SubContent>
                      </ContextMenu.Portal>
                    </ContextMenu.Sub>
                    <ContextMenu.Separator />
                    <ContextMenu.Item
                      className="context-menu__item is-destructive"
                      onSelect={() => dispatch({ type: "closeTab", tabId: tab.id })}
                    >
                      关闭标签
                    </ContextMenu.Item>
                  </ContextMenu.Content>
                </ContextMenu.Portal>
              </ContextMenu.Root>
            );
          })}
          <button className="terminal-tabs__new" type="button" title="新建标签" onClick={() => setNewSessionOpen(true)}>
            <Plus size={15} />
          </button>
        </div>
        <div className="terminal-toolbar">
          {temporaryMode && <span className="badge badge--warning">临时模式</span>}
          <button className="icon-button" type="button" title={fileTreeVisible ? "隐藏文件树" : "显示文件树"} onClick={() => setFileTreeVisible((value) => !value)}>
            {fileTreeVisible ? <PanelRightClose size={16} /> : <PanelRightOpen size={16} />}
          </button>
        </div>
      </header>

      <div className="terminal-workspace__body">
        <main className="terminal-stage">
          {overviewOpen && (
            <SessionOverview
              tabs={workspace.tabs}
              profiles={profiles}
              activeTabId={workspace.activeTabId}
              onActivate={(tabId) => {
                dispatch({ type: "activateTab", tabId });
                setOverviewOpen(false);
              }}
              onCreate={createTab}
            />
          )}
          {[...startedTabs].map((tabId) => {
            const tab = workspace.tabs.find((item) => item.id === tabId);
            if (!tab) return null;
            const visible = !overviewOpen && tab.id === workspace.activeTabId;
            return (
              <TerminalTabView
                key={tab.id}
                tab={tab}
                visible={visible}
                dispatch={dispatch}
                recentCommands={recentQuery.data ?? []}
                onSessionReady={onSessionReady}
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
                  key={scopeQuery.data.initialRef}
                  scope={scopeQuery.data}
                  sessionId={currentSession.sessionId}
                  capabilities={currentSession.capabilities}
                  refreshRevision={fileTreeRevision}
                  onOpenEditor={openTextEditor}
                  onOpenTerminal={openTerminalAt}
                  onTaskEvent={ignoreFileTaskEvent}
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
      {editorRequest && (
        <Suspense fallback={null}>
          <TextEditorDialog
            request={editorRequest}
            onSaved={() => setFileTreeRevision((current) => current + 1)}
          />
        </Suspense>
      )}
    </div>
  );
}

function SessionOverview({
  tabs,
  profiles,
  activeTabId,
  onActivate,
  onCreate,
}: {
  tabs: TerminalTabSnapshot[];
  profiles: ShellProfile[];
  activeTabId: string;
  onActivate: (tabId: string) => void;
  onCreate: (shellKind: ShellKind) => void;
}) {
  const availableProfiles = profiles.filter((profile) => profile.available);
  return (
    <section className="terminal-session-overview" aria-label="本地终端会话资产">
      <div className="terminal-session-overview__heading">
        <div>
          <h1>本地终端</h1>
          <p>切换已打开的会话，或从本机可用的 Shell 创建新终端。</p>
        </div>
        <span>{tabs.length} 个会话</span>
      </div>
      <section className="terminal-session-overview__section">
        <h2>已打开的会话</h2>
        {tabs.length > 0 ? (
          <div className="terminal-session-grid">
            {tabs.map((tab) => {
              const pane = tab.panes.find((item) => item.id === tab.activePaneId) ?? tab.panes[0];
              if (!pane) return null;
              return (
                <button
                  className={tab.id === activeTabId ? "terminal-session-card is-active" : "terminal-session-card"}
                  type="button"
                  key={tab.id}
                  onClick={() => onActivate(tab.id)}
                >
                  <span className="terminal-session-card__icon"><ShellIcon kind={pane.shellKind} /></span>
                  <span className="terminal-session-card__content">
                    <strong>{tab.title}</strong>
                    <small>{shellLabel(pane.shellKind)} · {tab.panes.length} 个窗格</small>
                    <code title={pane.lastKnownCwd ?? undefined}>{pane.lastKnownCwd ?? "等待 Shell 目录"}</code>
                  </span>
                </button>
              );
            })}
          </div>
        ) : (
          <div className="terminal-session-overview__empty">暂无已打开会话，请创建一个本地终端。</div>
        )}
      </section>
      <section className="terminal-session-overview__section">
        <h2>创建本地终端</h2>
        <div className="terminal-session-grid terminal-session-grid--create">
          {availableProfiles.map((profile) => (
            <button
              className="terminal-session-card terminal-session-card--create"
              type="button"
              key={profile.id}
              onClick={() => onCreate(profile.kind)}
            >
              <span className="terminal-session-card__icon"><ShellIcon kind={profile.kind} /></span>
              <span className="terminal-session-card__content">
                <strong>{profile.displayName}</strong>
                <small>新建本地终端</small>
              </span>
              <Plus size={16} aria-hidden="true" />
            </button>
          ))}
        </div>
      </section>
    </section>
  );
}

type TerminalTabViewProps = {
  tab: TerminalTabSnapshot;
  visible: boolean;
  dispatch: (action: WorkspaceAction) => void;
  recentCommands: RecentTerminalCommand[];
  onSessionReady: (
    paneId: string,
    sessionId: string | null,
    capabilities: ShellCapabilities | null,
  ) => void;
  onCwdChange: (paneId: string, cwd: string | null) => void;
};

function TerminalTabView({
  tab,
  visible,
  dispatch,
  recentCommands,
  onSessionReady,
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
            recentCommands={recentCommands}
            onActivate={() => dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id })}
            onCwdChange={(cwd) => onCwdChange(pane.id, cwd)}
            onSessionReady={onSessionReady}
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

function preferredShell(profiles: ShellProfile[]): ShellKind {
  const order: ShellKind[] = ["powerShell7", "windowsPowerShell", "cmd", "wslDefault"];
  return order.find((kind) => profiles.some((profile) => profile.kind === kind && profile.available)) ?? "powerShell7";
}
