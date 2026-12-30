import { useTerminalVisibility } from "./use-terminal-visibility";
import { MoreTabs, useTabOverflow } from "../../components/ui/TabOverflow";
import { acquireWorkspaceLease, useWorkspaceLease } from "../../lib/workspace-resources";
import {
  lazy,
  memo,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { toast } from "sonner";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowLeftRight, Files, RefreshCw,
  List,
  PanelRightClose,
  PanelRightOpen,
  History, Radio, SplitSquareVertical,
  SplitSquareHorizontal,
  TerminalSquare,
  X,
} from "lucide-react";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuCheckboxItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  ShellCapabilities,
  ShellKind,
  ShellProfile,
  TerminalTabSnapshot,
  TerminalPaneSnapshot,
  TerminalAsset,
} from "../../lib/ipc/bindings";
import { trackLayoutDrag } from "../../lib/layout-drag";
import { FileTree, FileTreeLoadingPlaceholder } from "./FileTree";
import { commandData, errorMessage } from "./ipc";
import { ShellIcon } from "./ShellIcon";
import { SshSessionStatus } from "./SshSessionStatus";
import type { TextEditorOpenRequest } from "./TextEditorDialog";
import { TerminalTransferDialog } from "./TerminalTransferDialog";
import { RemoteDirectories } from "./remote-directories";
import { EntryTransfers } from "./entry-transfers";
import { TransferObserver } from "./terminal-transfer";
import { TextPromptDialog } from "./TerminalDialogs";
import type { PaneSessionState } from "./TerminalPane";
import { useTerminalWorkspaceStore } from "./terminal-store";
import { paneLayout } from "./pane-layout";
import "./terminal-tools.css";
import { shellLabel, type WorkspaceAction } from "./workspace-model";
import { TerminalAssets } from "./TerminalAssets";

import { menuColorOptions } from "../../lib/menu-colors";
const TransferBrowser = lazy(() => import("./TransferBrowser").then(module => ({ default: module.TransferBrowser })));
const TransferCenter = lazy(() => import("./TransferCenter").then(module => ({ default: module.TransferCenter })));
const TerminalPane = lazy(() => import("./TerminalPane").then((module) => ({ default: module.TerminalPane })));
const TextEditorDialog = lazy(async () => {
  const module = await import("./TextEditorDialog");
  return { default: module.TextEditorDialog };
});

export function LocalTerminalPage() {
  const showing = useTerminalVisibility();
  const workspace = useTerminalWorkspaceStore((state) => state.workspace);
  const hydrated = useTerminalWorkspaceStore((state) => state.hydrated);
  const hydrate = useTerminalWorkspaceStore((state) => state.hydrate);
  const dispatch = useTerminalWorkspaceStore((state) => state.dispatch);
  const queryClient = useQueryClient();
  const profilesQuery = useQuery({
    enabled: showing,
    queryKey: ["terminal-profiles"],
    queryFn: () => commandData(commands.listTerminalProfiles()),
  });
  const restoreQuery = useQuery({
    enabled: showing && !hydrated,
    queryKey: ["terminal-workspace"],
    queryFn: () => commandData(commands.restoreTerminalWorkspace()),
  });
  const [temporaryMode, setTemporaryMode] = useState(false);
  const [overviewOpen, setOverviewOpen] = useState(true);
  const [renameTab, setRenameTab] = useState<TerminalTabSnapshot | null>(null);
  type Tool = "history" | "files" | "broadcast" | "transfer";
  const [tool, setTool] = useState<Tool | null>(null);
  const lastTool = useRef<Tool>("files");
  const toggle = (next: Tool) => {
    lastTool.current = next;
    setTool(tool === next ? null : next);
  };
  const [transfers] = useState(() => new EntryTransfers(sessionId => {
    for (const session of sessionsRef.current.values()) {
      if (session.sessionId === sessionId) session.directories.invalidate();
    }
  }));
  const [centerOpen, setCenterOpen] = useState(false);
  const transferVisible = tool === "transfer" && !overviewOpen;
  const transferCount = useSyncExternalStore(transfers.subscribe, transfers.activeCount);
  const transferRevision = useSyncExternalStore(transfers.subscribe, transfers.completedRevision);
  const fileTreeVisible = tool === "files";
  const inputs = useRef(new Map<string, (value: string) => void>());
  const registerInput = useCallback((id: string, insert: ((value: string) => void) | null) => {
    if (insert) inputs.current.set(id, insert);
    else inputs.current.delete(id);
  }, []);
  const [selected, setSelected] = useState<string[]>([]);
  const [command, setCommand] = useState("");
  const [historyTarget, setHistoryTarget] = useState<HTMLDivElement | null>(null);
  const [startedTabs, setStartedTabs] = useState<Set<string>>(() => new Set());
  const [transfer, setTransfer] = useState<{ paneId: string; sessionId: string; observer: TransferObserver } | null>(null);
  const [sessions, setSessions] = useState<Map<string, BrowserSession>>(() => new Map());
  useWorkspaceLease("/terminal/local", startedTabs.size > 0 || sessions.size > 0 || !overviewOpen);
  const sessionsRef = useRef(sessions);
  const [openedFileTreePanes, setOpenedFileTreePanes] = useState<Set<string>>(
    () => new Set(),
  );
  const [cwdRevision, setCwdRevision] = useState<Map<string, number>>(() => new Map());
  const [fileTreeRevisions, setFileTreeRevisions] = useState<Map<string, number>>(
    () => new Map(),
  );
  const [editorRequest, setEditorRequest] = useState<{
    paneId: string;
    request: TextEditorOpenRequest;
  } | null>(null);
  const editorRequestIdRef = useRef(0);
  useWorkspaceLease("/terminal/local", temporaryMode || !!command || !!renameTab || !!editorRequest, "dirty");

  const profiles = profilesQuery.data ?? [];
  const fallbackShell = useMemo(() => preferredShell(profiles), [profiles]);
  const { strip, visible, hidden } = useTabOverflow(workspace.tabs,
    overviewOpen ? null : workspace.activeTabId, tab => tab.id);
  const activeTab = workspace.tabs.find((tab) => tab.id === workspace.activeTabId) ?? workspace.tabs[0];
  const activePane = activeTab?.panes.find((pane) => pane.id === activeTab.activePaneId) ?? activeTab?.panes[0];
  const currentSession = activePane ? sessions.get(activePane.id) ?? null : null;
  const targets = workspace.tabs.flatMap((tab, i) => tab.panes.flatMap((pane, j) => {
    const session = sessions.get(pane.id);
    return session ? [{
      id: pane.id, sessionId: session.sessionId,
      label: `${i + 1}.${j + 1}  ${tab.title} · ${pane.lastKnownCwd || shellLabel(pane.shellKind)}`,
    }] : [];
  }));
  const recipients = targets.filter(t => selected.includes(t.sessionId));
  const split = (tab: TerminalTabSnapshot, pane: TerminalPaneSnapshot, down: boolean) => {
    dispatch({ type: "splitTab", tabId: tab.id, sourceId: pane.id, down,
      shellKind: pane.shellKind, cwd: pane.lastKnownCwd, terminalAssetId: pane.terminalAssetId ?? null });
  };
  const activePaneIsRemote = Boolean(activePane?.terminalAssetId);
  const sshId = activePaneIsRemote ? currentSession?.sessionId ?? null : null;
  const { data: connectedHost } = useQuery({
    queryKey: ["ssh-session-metrics", sshId],
    queryFn: () => commandData(commands.getSshSessionMetrics({ sessionId: sshId! })),
    enabled: showing && transferVisible && !!sshId,
    staleTime: Infinity,
    retry: false,
    select: metrics => {
      const host = metrics.host.includes(":") && !metrics.host.startsWith("[") ? `[${metrics.host}]` : metrics.host;
      return `${metrics.username}@${host}:${metrics.port}`;
    },
  });
  const transferHost = connectedHost ?? (sshId ? "当前 SSH 会话" : "服务器");
  const [browserPane, setBrowserPane] = useState<string>();
  useEffect(() => {
    if (transferVisible) setBrowserPane(activePane?.id);
  }, [activePane?.id, transferVisible]);
  const panesById = useMemo(
    () => new Map(workspace.tabs.flatMap((tab) => tab.panes.map((pane) => [pane.id, pane] as const))),
    [workspace.tabs],
  );
  const retainedFileTreePaneIds = useMemo(() => {
    const paneIds = [...openedFileTreePanes].filter(
      (paneId) => sessions.has(paneId) && panesById.has(paneId),
    );
    if (fileTreeVisible && activePane && currentSession && !paneIds.includes(activePane.id)) {
      paneIds.push(activePane.id);
    }
    return paneIds;
  }, [activePane, currentSession, fileTreeVisible, openedFileTreePanes, panesById, sessions]);

  useEffect(() => {
    if (hydrated || profilesQuery.isPending || restoreQuery.isPending) return;
    if (profilesQuery.isError && !profilesQuery.data) return;
    if (restoreQuery.isError) setTemporaryMode(true);
    hydrate(restoreQuery.data ?? null, fallbackShell);
  }, [
    fallbackShell,
    hydrate,
    hydrated,
    profilesQuery.data,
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

  useLayoutEffect(() => {
    if (!hydrated || temporaryMode) return;
    const release = acquireWorkspaceLease("/terminal/local", "pending");
    let started = false;
    const timer = window.setTimeout(() => {
      started = true;
      void commandData(commands.saveTerminalWorkspace({ snapshot: workspace })).catch(() => {
        setTemporaryMode(true);
      }).finally(release);
    }, 350);
    return () => {
      window.clearTimeout(timer);
      if (!started) release();
    };
  }, [hydrated, temporaryMode, workspace]);

  useEffect(() => {
    const existingTabs = new Set(workspace.tabs.map((tab) => tab.id));
    const existingPanes = new Set(workspace.tabs.flatMap((tab) => tab.panes.map((pane) => pane.id)));
    setStartedTabs((current) => new Set([...current].filter((id) => existingTabs.has(id))));
    setOpenedFileTreePanes(
      (current) => new Set([...current].filter((id) => existingPanes.has(id))),
    );
  }, [workspace.tabs]);

  useEffect(() => {
    if (!fileTreeVisible || !activePane || !currentSession) return;
    setOpenedFileTreePanes((current) => {
      if (current.has(activePane.id)) return current;
      return new Set(current).add(activePane.id);
    });
  }, [activePane, currentSession, fileTreeVisible]);

  const clearSessionQueries = useCallback(
    (sessionId: string) => {
      queryClient.removeQueries({ queryKey: ["directory-scope", sessionId] });
      queryClient.removeQueries({ queryKey: ["ssh-session-metrics", sessionId], exact: true });
      queryClient.removeQueries({ queryKey: ["ssh-processes", sessionId] });
    },
    [queryClient],
  );

  useEffect(
    () => () => {
      for (const session of sessionsRef.current.values()) {
        session.directories.invalidate();
        clearSessionQueries(session.sessionId);
      }
    },
    [clearSessionQueries],
  );

  const onSessionReady = useCallback(
    (paneId: string, sessionId: string | null, capabilities: ShellCapabilities | null) => {
      const previous = sessionsRef.current.get(paneId);
      if (previous && previous.sessionId !== sessionId) {
        setSelected(ids => ids.filter(id => id !== previous.sessionId));
        previous.directories.invalidate();
        clearSessionQueries(previous.sessionId);
        transfers.disconnect(previous.sessionId);
      }
      const next = new Map(sessionsRef.current);
      if (sessionId && capabilities) next.set(paneId, {
        sessionId, capabilities,
        directories: previous?.sessionId === sessionId ? previous.directories : new RemoteDirectories(queryClient, sessionId),
      });
      else next.delete(paneId);
      sessionsRef.current = next;
      setSessions(next);

      if (!sessionId) {
        setOpenedFileTreePanes((current) => {
          if (!current.has(paneId)) return current;
          const remaining = new Set(current);
          remaining.delete(paneId);
          return remaining;
        });
        setCwdRevision((current) => {
          if (!current.has(paneId)) return current;
          const remaining = new Map(current);
          remaining.delete(paneId);
          return remaining;
        });
        setFileTreeRevisions((current) => {
          if (!current.has(paneId)) return current;
          const remaining = new Map(current);
          remaining.delete(paneId);
          return remaining;
        });
      }
    },
    [clearSessionQueries, queryClient, transfers],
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
  const openTextEditor = useCallback(
    (paneId: string, entry: DirectoryEntry, remoteSessionId?: string) => {
      const id = ++editorRequestIdRef.current;
      const request: TextEditorOpenRequest = { id, entry, remoteSessionId };
      // Only the first open is guaranteed to have no existing (possibly dirty)
      // tab. Overlap its SSH read with loading CodeMirror, then drop the result.
      if (id === 1 && remoteSessionId) {
        let pending: ReturnType<typeof commands.readRemoteTextFile> | undefined =
          commands.readRemoteTextFile({ sessionId: remoteSessionId, entryPath: entry.entryRef });
        void pending.catch(() => undefined); // The dialog handles the original rejection.
        request.takeInitialRead = () => {
          const read = pending;
          pending = undefined;
          return read;
        };
      }
      setEditorRequest({
        paneId,
        request,
      });
    },
    [],
  );

  const openAsset = (asset: TerminalAsset) => {
    const target = asset.input.target;
    if (target.kind === "directory") return null;
    if (target.kind === "localTerminal") {
      if (!profiles.some((profile) => profile.kind === target.shellKind && profile.available)) return "该资产的 Shell 当前不可用，请编辑资产并选择本机可用的 Shell。";
      dispatch({ type: "addTab", shellKind: target.shellKind, cwd: target.startingDirectory, localAssetId: asset.id, title: asset.input.name });
    } else {
      dispatch({ type: "addTab", shellKind: "bash", title: asset.input.name, terminalAssetId: asset.id });
    }
    if (tool === "transfer") setTool(null);
    setOverviewOpen(false);
    return null;
  };

  // A failed background profile refresh must never unmount running PTYs.
  if (profilesQuery.isError && !profilesQuery.data) {
    return (
      <div className="terminal-fatal empty-panel empty-panel--fill">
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
    return <div className="terminal-loading loading-state loading-state--fill" role="status"><TerminalSquare size={22} />正在初始化终端…</div>;
  }

  return (
    <TerminalAssets profiles={profiles} listVisible={overviewOpen} onShowList={() => setOverviewOpen(true)} onOpenAsset={openAsset}>
      {(assetList, assets) => (
    <div className="terminal-workspace">
      <header className="terminal-tabs" aria-label="终端会话标签">
          <button
            className={overviewOpen ? "terminal-tabs__overview is-active" : "terminal-tabs__overview"}
            type="button"
            title="资产列表"
            aria-label="资产列表"
            aria-pressed={overviewOpen}
            onClick={() => setOverviewOpen(true)}
          >
            <List size={16} /><span>资产列表</span>
          </button>
          <div ref={strip} className="tab-strip">
          <div className="terminal-tabs__list">
          {visible.map((tab) => {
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
                      aria-pressed={!overviewOpen && tab.id === workspace.activeTabId}
                      type="button"
                      title={tab.title}
                      onDoubleClick={() => setRenameTab(tab)}
                      onClick={() => {
                        dispatch({ type: "activateTab", tabId: tab.id });
                        setOverviewOpen(false);
                      }}
                    >
                      {tabPane && paneIcon(tabPane, assets)}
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
                  <ContextMenuContent className="terminal-scroll-surface">
                    <ContextMenuItem disabled={tab.panes.length >= 8} onSelect={() => tabPane && split(tab, tabPane, false)}>
                      <SplitSquareHorizontal size={14} />向右分屏
                    </ContextMenuItem>
                    <ContextMenuItem disabled={tab.panes.length >= 8} onSelect={() => tabPane && split(tab, tabPane, true)}>
                      <SplitSquareVertical size={14} />向下分屏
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
                        <ContextMenuSubContent className="terminal-color-menu terminal-scroll-surface">
                          {menuColorOptions.map(({ value: color, label }) => (
                            <ContextMenuCheckboxItem
                              key={color}
                              className="menu-color-item"
                              checked={tab.color === color}
                              onSelect={() => dispatch({ type: "setTabColor", tabId: tab.id, color })}
                            >
                              <span className="menu-color-swatch" data-menu-color={color} aria-hidden="true" />
                              {label}
                            </ContextMenuCheckboxItem>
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
        <MoreTabs tabs={hidden} getKey={tab => tab.id} label="更多终端标签"
          render={tab => {
            const pane = tab.panes.find(item => item.id === tab.activePaneId) ?? tab.panes[0];
            return <>{pane && paneIcon(pane, assets)}<span>{tab.title}</span></>;
          }}
          onSelect={tab => {
            dispatch({ type: "activateTab", tabId: tab.id });
            setOverviewOpen(false);
          }} />
        </div>
        <div className="terminal-toolbar">
          {temporaryMode && <span className="badge badge--warning">临时模式</span>}
        </div>
      </header>

      <div className="terminal-workspace__body">
        <main className="terminal-stage">
          {overviewOpen && assetList}
          {[...startedTabs].map((tabId) => {
            const tab = workspace.tabs.find((item) => item.id === tabId);
            if (!tab) return null;
            const visible = showing && !overviewOpen && !transferVisible && tab.id === workspace.activeTabId;
            return (
              <TerminalTabView
                key={tab.id}
                tab={tab}
                visible={visible}
                dispatch={dispatch}
                assets={assets}
                registerInput={registerInput}
                onSplit={split}
                onFiles={(pane) => {
                  if (!pane.terminalAssetId) {
                    lastTool.current = "files";
                    setTool("files");
                    return;
                  }
                  const session = sessionsRef.current.get(pane.id);
                  if (session) setTransfer({ paneId: pane.id, sessionId: session.sessionId, observer: new TransferObserver() });
                }}
                historyTarget={historyTarget}
                onSessionReady={onSessionReady}
                onCwdChange={onPaneCwdChange}
              />
            );
          })}
          {activeTab && activePane && (transferVisible || browserPane === activePane.id) && (
            <div className="terminal-transfer-stage" hidden={!transferVisible}>
              <Suspense fallback={<div role="status" className="terminal-loading">正在打开文件传输…</div>}>
                <TransferBrowser
                  key={activePane.id}
                  visible={showing && transferVisible}
                  sessionId={sshId}
                  directories={currentSession?.directories}
                  host={transferHost}
                  activeCount={transferCount}
                  revision={transferRevision}
                  onOpenCenter={() => setCenterOpen(true)}
                  onTransfer={entry => {
                    if (!sshId || sessionsRef.current.get(activePane.id)?.sessionId !== sshId) {
                      toast.warning("SSH 连接已断开，请重新连接后再传输");
                      return;
                    }
                    const name = assets.find(asset => asset.id === activePane.terminalAssetId)?.input.name;
                    transfers.enqueue(sshId, name ? name + " · " + transferHost : transferHost, entry);
                  }}
                />
              </Suspense>
            </div>
          )}
        </main>
        {tool && !transferVisible && !overviewOpen && (
          <PanelResizer
            label="调整终端面板宽度"
            onMove={(delta) => dispatch({ type: "setFileTreeWidth", width: workspace.fileTreeWidth - delta })}
          />
        )}
        <div
          className="file-tree-panel terminal-slide"
          hidden={!fileTreeVisible || overviewOpen}
          style={{ width: workspace.fileTreeWidth }}
        >
          {retainedFileTreePaneIds.map((paneId) => {
            const pane = panesById.get(paneId);
            const session = sessions.get(paneId);
            if (!pane || !session) return null;
            return (
              <SessionFileTree
                key={`${paneId}:${session.sessionId}`}
                paneId={paneId}
                remote={Boolean(pane.terminalAssetId)}
                session={session}
                cwdRevision={cwdRevision.get(paneId) ?? 0}
                refreshRevision={(fileTreeRevisions.get(paneId) ?? 0) + (pane.terminalAssetId ? 0 : transferRevision)}
                visible={showing && fileTreeVisible && !overviewOpen && paneId === activePane?.id}
                onOpenEditor={openTextEditor}
                onTaskEvent={ignoreFileTaskEvent}
              />
            );
          })}
          {activePane && !currentSession && (
            <div className="file-tree-placeholder">
              <Files size={20} />
              <strong>等待终端目录</strong>
              <span>Shell 启动后会加载活动窗格目录</span>
            </div>
          )}
        </div>
        {!overviewOpen && tool === "history" && (
          <aside className="terminal-slide terminal-tools-panel" style={{ width: workspace.fileTreeWidth }}>
            <strong>历史命令</strong>
            <div className="terminal-history-body" ref={setHistoryTarget} />
          </aside>
        )}
        {!overviewOpen && tool === "broadcast" && (
          <form className="terminal-slide terminal-tools-panel" style={{ width: workspace.fileTreeWidth }}
            onSubmit={event => {
              event.preventDefault();
              if (!command.trim() || !recipients.length) return;
              if (recipients.some(target => !inputs.current.has(target.id))) {
                toast.warning("连接状态已变化，请核对广播目标后重试");
                return;
              }
              for (const target of recipients) inputs.current.get(target.id)!(command + "\r");
              setCommand("");
            }}>
            <strong>广播输入 · 已选 {recipients.length} / {targets.length}</strong>
            <label><input type="checkbox" checked={targets.length > 0 && recipients.length === targets.length}
              onChange={e => setSelected(e.target.checked ? targets.map(t => t.sessionId) : [])} />全选已连接终端</label>
            <div className="terminal-broadcast-list terminal-scroll-surface">
              {targets.map(t => <label key={t.sessionId} title={t.label}>
                <input type="checkbox" checked={selected.includes(t.sessionId)}
                  onChange={e => setSelected(e.target.checked ? [...selected, t.sessionId] : selected.filter(id => id !== t.sessionId))} />
                <span>{t.label}</span>
              </label>)}
            </div>
            <label className="field-label">广播命令
              <input placeholder="输入要执行的命令" spellCheck={false} autoComplete="off"
                value={command} onChange={e => setCommand(e.target.value)} />
            </label>
            <button className="button button--primary" type="submit" disabled={!command.trim() || !recipients.length}>发送并执行（{recipients.length}）</button>
          </form>
        )}
        {!overviewOpen && activeTab && activePane && (
          <nav className="terminal-tools" aria-label="终端工具">
            <button type="button" className="icon-button" title="历史命令" aria-pressed={tool === "history"} onClick={() => toggle("history")}><History size={17} /></button>
            <button type="button" className="icon-button" title={activePaneIsRemote ? "远程文件" : "本地文件"} aria-pressed={fileTreeVisible} onClick={() => toggle("files")}><Files size={17} /></button>
            <button type="button" className="icon-button" title="文件传输" aria-label="文件传输" aria-pressed={transferVisible} onClick={() => toggle("transfer")}><ArrowLeftRight size={17} /></button>
            <button type="button" className="icon-button" title="上下分屏" disabled={activeTab.panes.length >= 8} onClick={() => split(activeTab, activePane, true)}><SplitSquareVertical size={17} /></button>
            <button type="button" className="icon-button" title="左右分屏" disabled={activeTab.panes.length >= 8} onClick={() => split(activeTab, activePane, false)}><SplitSquareHorizontal size={17} /></button>
            <button type="button" className="icon-button" title="广播输入" aria-pressed={tool === "broadcast"} onClick={() => toggle("broadcast")}><Radio size={17} /></button>
            <button type="button" className="icon-button" title={tool ? "折叠面板" : "展开面板"} onClick={() => setTool(tool ? null : lastTool.current)}>
              {tool ? <PanelRightClose size={17} /> : <PanelRightOpen size={17} />}
            </button>
          </nav>
        )}
      </div>

      {centerOpen && showing && (
        <Suspense fallback={null}>
          <TransferCenter transfers={transfers} onClose={() => setCenterOpen(false)} />
        </Suspense>
      )}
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
      {!overviewOpen && activePaneIsRemote && currentSession && (
        <SshSessionStatus sessionId={currentSession.sessionId} />
      )}
      {transfer && sessions.get(transfer.paneId)?.sessionId === transfer.sessionId && (
        <TerminalTransferDialog
          key={transfer.sessionId}
          sessionId={transfer.sessionId}
          observer={transfer.observer}
          onClose={() => setTransfer(null)}
          onSent={() => sessionsRef.current.get(transfer.paneId)?.directories.invalidate()}
        />
      )}
      {editorRequest && (
        <Suspense fallback={null}>
          <TextEditorDialog
            request={editorRequest.request}
            fileTreeWidth={fileTreeVisible ? workspace.fileTreeWidth : 0}
            onSaved={() => {
              const session = sessionsRef.current.get(editorRequest.paneId);
              if (editorRequest.request.remoteSessionId) {
                if (session?.sessionId === editorRequest.request.remoteSessionId) session.directories.invalidate();
                return;
              }
              setFileTreeRevisions((current) =>
                new Map(current).set(
                  editorRequest.paneId,
                  (current.get(editorRequest.paneId) ?? 0) + 1,
                ));
            }}
          />
        </Suspense>
      )}
    </div>
      )}
    </TerminalAssets>
  );
}

type BrowserSession = PaneSessionState & { directories: RemoteDirectories };

type SessionFileTreeProps = {
  paneId: string;
  remote: boolean;
  session: BrowserSession;
  cwdRevision: number;
  refreshRevision: number;
  visible: boolean;
  onOpenEditor: (paneId: string, entry: DirectoryEntry, remoteSessionId?: string) => void;
  onTaskEvent: () => void;
};

const SessionFileTree = memo(function SessionFileTree({
  paneId,
  remote,
  session,
  cwdRevision,
  refreshRevision,
  visible,
  onOpenEditor,
  onTaskEvent,
}: SessionFileTreeProps) {
  const handledCwdRevisionRef = useRef(cwdRevision);
  const scopeQuery = useQuery({
    enabled: visible,
    queryKey: ["directory-scope", session.sessionId],
    queryFn: () =>
      commandData(
        remote
          ? commands.openRemoteDirectoryScope({ sessionId: session.sessionId })
          : commands.openDirectoryScope({ sessionId: session.sessionId }),
      ),
    gcTime: Infinity,
    staleTime: Infinity,
    refetchOnMount: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const refetchScope = scopeQuery.refetch;

  useEffect(() => {
    // TanStack Query shares the first pending fetch. Keep a newer revision
    // pending until that request settles, then fetch only the latest scope.
    if (!visible || scopeQuery.isFetching || handledCwdRevisionRef.current === cwdRevision) return;
    handledCwdRevisionRef.current = cwdRevision;
    void refetchScope();
  }, [cwdRevision, refetchScope, scopeQuery.isFetching, visible]);

  return (
    <div className="terminal-file-tree-session" hidden={!visible} aria-hidden={!visible}>
      {scopeQuery.data ? (
        <FileTree
          key={`${scopeQuery.data.id}:${scopeQuery.data.initialRef}`}
          visible={visible}
          scope={scopeQuery.data}
          scopeError={scopeQuery.isRefetchError ? errorMessage(scopeQuery.error) : undefined}
          onRetryScope={() => void refetchScope()}
          sessionId={session.sessionId}
          directories={session.directories}
          capabilities={session.capabilities}
          refreshRevision={refreshRevision}
          onOpenEditor={(entry, remoteSessionId) =>
            onOpenEditor(paneId, entry, remoteSessionId)}
          onTaskEvent={onTaskEvent}
        />
      ) : scopeQuery.isPending ? (
        <FileTreeLoadingPlaceholder />
      ) : (
        <div className="file-tree-placeholder">
          <Files size={20} />
          <strong>{remote ? "远程目录不可用" : "目录不可用"}</strong>
          <span>{errorMessage(scopeQuery.error)}</span>
          <button type="button" className="button button--secondary" disabled={scopeQuery.isFetching} onClick={() => void refetchScope()}>
            <RefreshCw size={15} />刷新
          </button>
        </div>
      )}
    </div>
  );
});


function connectionLabel(pane: TerminalPaneSnapshot, assets: TerminalAsset[]) {
  const target = assets.find(asset => asset.id === pane.terminalAssetId)?.input.target;
  const endpoint = target?.kind === "ssh" ? `${target.username}@${target.host}:${target.port}` : shellLabel(pane.shellKind);
  return pane.lastKnownCwd ? `${endpoint} · ${pane.lastKnownCwd}` : endpoint;
}

function paneIcon(pane: TerminalPaneSnapshot, assets: TerminalAsset[]) {
  const asset = assets.find(item => item.id === (pane.terminalAssetId ?? pane.localAssetId));
  return <ShellIcon kind={pane.shellKind} remote={Boolean(pane.terminalAssetId)} iconColor={asset?.input.iconColor} />;
}

type TerminalTabViewProps = {
  assets: TerminalAsset[];
  registerInput: (id: string, insert: ((value: string) => void) | null) => void;
  onSplit: (tab: TerminalTabSnapshot, pane: TerminalPaneSnapshot, down: boolean) => void;
  onFiles: (pane: TerminalPaneSnapshot) => void;
  tab: TerminalTabSnapshot;
  visible: boolean;
  dispatch: (action: WorkspaceAction) => void;
  historyTarget: HTMLDivElement | null;
  onSessionReady: (
    paneId: string,
    sessionId: string | null,
    capabilities: ShellCapabilities | null,
  ) => void;
  onCwdChange: (paneId: string, cwd: string | null) => void;
};

const TerminalTabView = memo(function TerminalTabView({
  tab, assets, registerInput, onSplit, onFiles,
  visible,
  dispatch,
  historyTarget,
  onSessionReady,
  onCwdChange,
}: TerminalTabViewProps) {
  const { boxes, dividers } = paneLayout(tab);
  const [paneGenerations, setPaneGenerations] = useState<Record<string, number>>({});
  useEffect(() => {
    setPaneGenerations((current) => Object.fromEntries(
      Object.entries(current).filter(([paneId]) => tab.panes.some((pane) => pane.id === paneId)),
    ));
  }, [tab.panes]);
  return (
    <div className={visible ? "terminal-tab-view" : "terminal-tab-view is-hidden"} aria-hidden={!visible}>
      {tab.panes.map((pane, index) => {
        const { x, y, w, h } = boxes.get(pane.id)!;
        const connection = connectionLabel(pane, assets);
        return (
        <div
          className="terminal-pane-slot"
          key={pane.id}
          style={{ left: `${x}%`, top: `${y}%`, width: `${w}%`, height: `${h}%` }}
        >
          {tab.panes.length > 1 && (
            <div className="terminal-pane-heading" data-active={tab.activePaneId === pane.id}>
              <button type="button" onClick={() => dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id })}>
                {paneIcon(pane, assets)}
                <span title={connection}>{index + 1} · {connection}</span>
              </button>
              <button type="button" className="icon-button" title="关闭分屏" onClick={() => dispatch({ type: "closePane", tabId: tab.id, paneId: pane.id })}><X size={14} /></button>
            </div>
          )}
          <Suspense fallback={<div className="terminal-loading loading-state loading-state--fill" role="status">正在加载终端…</div>}>
          <TerminalPane
            key={`${pane.id}:${paneGenerations[pane.id] ?? 0}`}
            pane={pane}
            active={visible && pane.id === tab.activePaneId}
            visible={visible}
            historyTarget={historyTarget}
            canCreateTerminal
            registerInput={registerInput}
            onSplitRight={() => onSplit(tab, pane, false)}
            onSplitDown={() => onSplit(tab, pane, true)}
            canSplit={tab.panes.length < 8}
            onFileTransfer={() => { dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id }); onFiles(pane); }}
            onNewTerminal={() => dispatch({
              type: "addTab",
              shellKind: pane.shellKind,
              cwd: pane.lastKnownCwd,
              terminalAssetId: pane.terminalAssetId ?? null,
              localAssetId: pane.localAssetId ?? null,
              title: tab.title,
            })}
            onReconnect={() => setPaneGenerations((current) => ({
              ...current,
              [pane.id]: (current[pane.id] ?? 0) + 1,
            }))}
            onActivate={() => dispatch({ type: "activatePane", tabId: tab.id, paneId: pane.id })}
            onCwdChange={(cwd) => onCwdChange(pane.id, cwd)}
            onSessionReady={onSessionReady}
          />
          </Suspense>
        </div>
        );
      })}
      {dividers.map(({ box, size, down, ratio, paneId }, index) => (
        <PanelResizer key={paneId} label="调整终端分屏比例" down={down}
          style={{
            position: "absolute", left: `${box.x + (down ? 0 : size)}%`, top: `${box.y + (down ? size : 0)}%`,
            width: down ? `${box.w}%` : "1px", height: down ? "1px" : `${box.h}%`,
          }}
          onMove={(delta, extent) => dispatch({
            type: "setSplitRatio", tabId: tab.id, index,
            ratio: ratio + delta * 10000 / (extent * (down ? box.h : box.w)),
          })}
        />
      ))}
    </div>
  );
});

function PanelResizer({
  label, down = false, style,
  onMove,
}: {
  down?: boolean;
  style?: React.CSSProperties;
  label: string;
  onMove: (delta: number, originWidth: number) => void;
}) {
  const cleanupRef = useRef<() => void>(() => undefined);

  useEffect(() => () => cleanupRef.current(), []);

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!event.isPrimary || event.button !== 0) return;
    cleanupRef.current();
    const start = down ? event.clientY : event.clientX;
    const originWidth = event.currentTarget.parentElement?.getBoundingClientRect()[down ? "height" : "width"] ?? 1;
    cleanupRef.current = trackLayoutDrag(event.currentTarget, event.pointerId, {
      onMove: moveEvent => onMove((down ? moveEvent.clientY : moveEvent.clientX) - start, originWidth),
    });
  };
  return <div className="panel-resizer" role="separator" style={style} aria-orientation={down ? "horizontal" : "vertical"} data-resize-divider={style ? "line" : "quiet"} aria-label={label} onPointerDown={onPointerDown} />;
}

function preferredShell(profiles: ShellProfile[]): ShellKind {
  const order: ShellKind[] = ["powerShell7", "windowsPowerShell", "cmd", "bash", "wslDefault"];
  return order.find((kind) => profiles.some((profile) => profile.kind === kind && profile.available)) ?? "powerShell7";
}
