import {
  lazy,
  memo,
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
  ChevronDown,
  Files,
  List,
  PanelRightClose,
  PanelRightOpen,
  Server,
  SplitSquareHorizontal,
  TerminalSquare,
  X,
} from "lucide-react";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  RecentTerminalCommand,
  SessionColor,
  ShellCapabilities,
  ShellKind,
  ShellProfile,
  TerminalTabSnapshot,
  TerminalAsset,
} from "../../lib/ipc/bindings";
import { beginLayoutDrag } from "../../lib/layout-drag";
import { FileTree } from "./FileTree";
import { commandData, errorMessage } from "./ipc";
import { ShellIcon } from "./ShellIcon";
import type { TextEditorOpenRequest } from "./TextEditorDialog";
import { TextPromptDialog } from "./TerminalDialogs";
import type { PaneSessionState } from "./TerminalPane";
import { useTerminalWorkspaceStore } from "./terminal-store";
import { type WorkspaceAction } from "./workspace-model";
import { TerminalAssets } from "./TerminalAssets";

const sessionColors: SessionColor[] = ["none", "blue", "cyan", "green", "amber", "purple", "rose"];
const EMPTY_RECENT_COMMANDS: RecentTerminalCommand[] = [];
const TERMINAL_TAB_OVERFLOW_THRESHOLD = 5;
const TerminalPane = lazy(() => import("./TerminalPane").then((module) => ({ default: module.TerminalPane })));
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
  const [overviewOpen, setOverviewOpen] = useState(true);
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
  const currentSession = activePane ? sessions.get(activePane.id) ?? null : null;
  const activePaneIsRemote = Boolean(activePane?.terminalAssetId);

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
    if (!overviewOpen && workspace.activeTabId) {
      setStartedTabs((current) => new Set(current).add(workspace.activeTabId));
    }
  }, [hydrated, overviewOpen, workspace.activeTabId]);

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
      activePaneIsRemote,
      activePane ? cwdRevision.get(activePane.id) ?? 0 : 0,
    ],
    queryFn: () =>
      commandData(
        activePaneIsRemote
          ? commands.openRemoteDirectoryScope({ sessionId: currentSession?.sessionId ?? "" })
          : commands.openDirectoryScope({ sessionId: currentSession?.sessionId ?? "" }),
      ),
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
  const onPaneCwdChange = useCallback(
    (paneId: string, cwd: string | null) => {
      dispatch({ type: "setPaneCwd", paneId, cwd });
      setCwdRevision((current) =>
        new Map(current).set(paneId, (current.get(paneId) ?? 0) + 1),
      );
    },
    [dispatch],
  );
  const ignoreFileTaskEvent = useCallback(() => undefined, []);
  const createTab = (shellKind: ShellKind, cwd?: string | null) => {
    dispatch(cwd === undefined ? { type: "addTab", shellKind } : { type: "addTab", shellKind, cwd });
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

  const openAsset = (asset: TerminalAsset) => {
    const target = asset.input.target;
    if (workspace.tabs.length >= 64) return "终端标签最多 64 个，请先关闭部分标签。";
    if (target.kind === "directory") return null;
    if (target.kind === "localTerminal") {
      if (!profiles.some((profile) => profile.kind === target.shellKind && profile.available)) return "该资产的 Shell 当前不可用，请编辑资产并选择本机可用的 Shell。";
      dispatch({ type: "addTab", shellKind: target.shellKind, cwd: target.startingDirectory, title: asset.input.name });
    } else {
      dispatch({ type: "addTab", shellKind: "bash", title: asset.input.name, terminalAssetId: asset.id });
    }
    setOverviewOpen(false);
    return null;
  };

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
  if (profilesQuery.isPending || !hydrated) {
    return <div className="terminal-loading"><TerminalSquare size={22} />正在初始化终端…</div>;
  }

  return (
    <TerminalAssets profiles={profiles} listVisible={overviewOpen} onShowList={() => setOverviewOpen(true)} onOpenAsset={openAsset}>
      {(assetList) => (
    <div className="terminal-workspace">
      <header className="terminal-tabs" aria-label="终端会话标签">
        <div className="terminal-tabs__list">
          <button
            className={overviewOpen ? "terminal-tabs__overview is-active" : "terminal-tabs__overview"}
            type="button"
            title="资产列表"
            aria-label="资产列表"
            aria-pressed={overviewOpen}
            onClick={() => setOverviewOpen(true)}
          >
            <List size={15} /><span>资产列表</span>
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
              <ContextMenu key={tab.id}>
                <ContextMenuTrigger asChild>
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
                      {tabPane && (tabPane.terminalAssetId ? <Server size={15} /> : <ShellIcon kind={tabPane.shellKind} />)}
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
                </ContextMenuTrigger>
                  <ContextMenuContent>
                    <ContextMenuItem
                      disabled={tab.panes.length >= 2 || !tabPane}
                      onSelect={() =>
                        tabPane && dispatch({
                          type: "splitTab",
                          tabId: tab.id,
                          shellKind: tabPane.shellKind,
                          cwd: tabPane.lastKnownCwd,
                          terminalAssetId: tabPane.terminalAssetId ?? null,
                        })
                      }
                    >
                      <SplitSquareHorizontal size={14} />分屏
                    </ContextMenuItem>
                    {tab.panes.length > 1 && tabPane && (
                      <ContextMenuItem
                        onSelect={() => dispatch({ type: "closePane", tabId: tab.id, paneId: tabPane.id })}
                      >
                        <X size={14} />关闭当前分屏
                      </ContextMenuItem>
                    )}
                    <ContextMenuSeparator />
                    <ContextMenuItem onSelect={() => setRenameTab(tab)}>
                      重命名
                    </ContextMenuItem>
                    <ContextMenuSub>
                      <ContextMenuSubTrigger>标签颜色</ContextMenuSubTrigger>
                        <ContextMenuSubContent className="terminal-color-menu">
                          {sessionColors.map((color) => (
                            <ContextMenuItem
                              key={color}
                              onSelect={() => dispatch({ type: "setTabColor", tabId: tab.id, color })}
                            >
                              <span className={`session-color-swatch terminal-tab--${color}`} aria-hidden="true" />
                              {sessionColorLabels[color]}
                              {tab.color === color && <Check className="ml-auto" size={13} />}
                            </ContextMenuItem>
                          ))}
                        </ContextMenuSubContent>
                    </ContextMenuSub>
                    <ContextMenuSeparator />
                    <ContextMenuItem
                      variant="destructive"
                      onSelect={() => dispatch({ type: "closeTab", tabId: tab.id })}
                    >
                      关闭标签
                    </ContextMenuItem>
                  </ContextMenuContent>
              </ContextMenu>
            );
          })}
        </div>
        {workspace.tabs.length > TERMINAL_TAB_OVERFLOW_THRESHOLD && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                className="terminal-tabs__overflow"
                type="button"
                title={`显示全部 ${workspace.tabs.length} 个终端标签`}
                aria-label="打开终端标签列表"
              >
                <ChevronDown size={15} aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              className="terminal-tabs-menu"
              align="end"
              sideOffset={6}
            >
              {workspace.tabs.map((tab) => {
                const tabPane = tab.panes.find((pane) => pane.id === tab.activePaneId)
                  ?? tab.panes[0];
                const isActive = !overviewOpen && tab.id === workspace.activeTabId;
                return (
                  <DropdownMenuItem
                    className={
                      isActive
                        ? "terminal-tabs-menu__item is-active"
                        : "terminal-tabs-menu__item"
                    }
                    key={tab.id}
                    onSelect={() => {
                      dispatch({ type: "activateTab", tabId: tab.id });
                      setOverviewOpen(false);
                    }}
                  >
                    {tabPane && (
                      tabPane.terminalAssetId
                        ? <Server size={15} aria-hidden="true" />
                        : <ShellIcon kind={tabPane.shellKind} />
                    )}
                    <span className="terminal-tabs-menu__title">{tab.title}</span>
                    {isActive && <Check className="ml-auto" size={14} aria-hidden="true" />}
                  </DropdownMenuItem>
                );
              })}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        <div className="terminal-toolbar">
          {temporaryMode && <span className="badge badge--warning">临时模式</span>}
          <button className="icon-button" type="button" title={fileTreeVisible ? "隐藏文件树" : "显示文件树"} onClick={() => setFileTreeVisible((value) => !value)}>
            {fileTreeVisible ? <PanelRightClose size={16} /> : <PanelRightOpen size={16} />}
          </button>
        </div>
      </header>

      <div className="terminal-workspace__body">
        <main className="terminal-stage">
          {overviewOpen && assetList}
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
                recentCommands={recentQuery.data ?? EMPTY_RECENT_COMMANDS}
                onSessionReady={onSessionReady}
                onCwdChange={onPaneCwdChange}
              />
            );
          })}
        </main>
        {fileTreeVisible && !overviewOpen && (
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
                  <strong>{scopeQuery.isError ? (activePaneIsRemote ? "远程目录不可用" : "目录不可用") : "等待终端目录"}</strong>
                  <span>{scopeQuery.isError ? errorMessage(scopeQuery.error) : "Shell 启动后会加载活动窗格目录"}</span>
                </div>
              )}
            </div>
          </>
        )}
      </div>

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
      )}
    </TerminalAssets>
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

const TerminalTabView = memo(function TerminalTabView({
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
          <Suspense fallback={<div className="terminal-loading">正在加载终端…</div>}>
          <TerminalPane
            pane={pane}
            active={visible && pane.id === tab.activePaneId}
            visible={visible}
            recentCommands={recentCommands}
            onActivate={() => dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id })}
            onCwdChange={(cwd) => onCwdChange(pane.id, cwd)}
            onSessionReady={onSessionReady}
          />
          </Suspense>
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
});

function PanelResizer({
  label,
  onMove,
}: {
  label: string;
  onMove: (delta: number, originWidth: number) => void;
}) {
  const cleanupRef = useRef<() => void>(() => undefined);

  useEffect(() => () => cleanupRef.current(), []);

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    cleanupRef.current();
    const start = event.clientX;
    const originWidth = event.currentTarget.parentElement?.getBoundingClientRect().width ?? 1;
    const releaseDrag = beginLayoutDrag();
    const move = (moveEvent: PointerEvent) => onMove(moveEvent.clientX - start, originWidth);
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
      window.removeEventListener("pointercancel", stop);
      cleanupRef.current = () => undefined;
      releaseDrag();
    };
    cleanupRef.current = stop;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop, { once: true });
    window.addEventListener("pointercancel", stop, { once: true });
  };
  return <div className="panel-resizer" role="separator" aria-label={label} onPointerDown={onPointerDown} />;
}

function preferredShell(profiles: ShellProfile[]): ShellKind {
  const order: ShellKind[] = ["powerShell7", "windowsPowerShell", "cmd", "bash", "wslDefault"];
  return order.find((kind) => profiles.some((profile) => profile.kind === kind && profile.available)) ?? "powerShell7";
}
