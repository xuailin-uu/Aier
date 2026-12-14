import { leaveNativeDrop } from "../../lib/native-drag";
import { allowTerminalEntryDrop, takeTerminalEntryDrop } from "./entry-drag";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type DragEvent,
} from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { ArrowDown, ArrowUp, ClipboardPaste, Copy, Eraser, History, RotateCw, Search, SquarePlus, X } from "lucide-react";
import { HoverCard } from "radix-ui";
import { toast } from "sonner";

import {
  Popover, PopoverTrigger, PopoverContent,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  ShellCapabilities,
  TerminalPaneSnapshot,
  TerminalStreamEvent,
} from "../../lib/ipc/bindings";
import { terminalTheme } from "./CommandBlockList";
import { AppCommandError, commandData, errorMessage } from "./ipc";
import { encodePaste, isMultilinePaste } from "./paste-policy";
import { encodeCommandInsertion, recentCommandsForShell } from "./recent-commands";
import { trackPaneRelease, waitForPaneRelease } from "./session-lifecycle";
import { PastePreviewDialog } from "./TerminalDialogs";
import {
  DEFAULT_TERMINAL_FONT_SIZE,
  TerminalRuntime,
} from "./terminal-runtime";
import { findTerminalText } from "./terminal-search";
import { shellLabel } from "./workspace-model";

type TerminalPaneProps = {
  historyTarget?: HTMLDivElement | null;
  databaseConnectionId?: string;
  database?: string | null;
  pane: TerminalPaneSnapshot;
  separateWslPrompt?: boolean;
  active: boolean;
  visible: boolean;
  onActivate: () => void;
  onNewTerminal: () => void;
  canCreateTerminal: boolean;
  onReconnect: () => void;
  onCwdChange: (cwd: string | null) => void;
  onSessionReady: (
    paneId: string,
    sessionId: string | null,
    capabilities: ShellCapabilities | null,
  ) => void;
};

const FALLBACK_CAPABILITIES: ShellCapabilities = {
  commandBlocks: false,
  cwdTracking: false,
  exitCode: false,
  bracketedPaste: false,
};

const MAX_PENDING_INPUT_CHARS = 16 * 1024;
const RECENT_COMMANDS_KEY = ["recent-terminal-commands"] as const;
const WRITE_CHUNK_CHARS = 4 * 1024;
const RESIZE_RETRY_MS = 100;
const TERMINAL_FONT_LOAD_QUERY = `${DEFAULT_TERMINAL_FONT_SIZE}px "JetBrains Mono Variable"`;
const TERMINAL_FONT_LOAD_SAMPLE = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz@:#~";

let terminalFontReady = false;
let terminalFontLoadPromise: Promise<void> | null = null;

function ensureTerminalFontLoaded(): Promise<void> {
  if (terminalFontReady) return Promise.resolve();
  if (terminalFontLoadPromise) return terminalFontLoadPromise;
  if (typeof document === "undefined" || !document.fonts) {
    terminalFontReady = true;
    return Promise.resolve();
  }

  terminalFontLoadPromise = document.fonts
    .load(TERMINAL_FONT_LOAD_QUERY, TERMINAL_FONT_LOAD_SAMPLE)
    .then(
      () => {
        terminalFontReady = true;
      },
      () => {
        // Keep the terminal usable with its declared system-font fallbacks.
        terminalFontReady = true;
      },
    );
  return terminalFontLoadPromise;
}

export const TerminalPane = memo(function TerminalPane({
  historyTarget,
  databaseConnectionId,
  database,
  pane,
  separateWslPrompt = false,
  active,
  visible,
  onActivate,
  onNewTerminal,
  canCreateTerminal,
  onReconnect,
  onCwdChange,
  onSessionReady,
}: TerminalPaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const runtimeRef = useRef<TerminalRuntime | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const latestCwdRef = useRef<string | null>(pane.lastKnownCwd);
  const expectedSequenceRef = useRef(0);
  const inputQueueRef = useRef("");
  const outboundInputRef = useRef("");
  const writeInFlightRef = useRef(false);
  const inputOverflowWarnedRef = useRef(false);
  const inputTimerRef = useRef<number | null>(null);
  const [fontReady, setFontReady] = useState(terminalFontReady);
  const [capabilities, setCapabilities] = useState(FALLBACK_CAPABILITIES);
  const [pasteValue, setPasteValue] = useState("");
  const [pasteOpen, setPasteOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [searchMessage, setSearchMessage] = useState("");
  const [historyOpen, setHistoryOpen] = useState(false);
  const [hasSelection, setHasSelection] = useState(false);
  const [starting, setStarting] = useState(true);
  const [connected, setConnected] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const reconnectingRef = useRef(false);
  const menuSelectionRef = useRef("");
  const contextMenuOpenRef = useRef(false);
  const queryClient = useQueryClient();
  const history = useQuery({
    queryKey: RECENT_COMMANDS_KEY,
    queryFn: () => commandData(commands.listRecentTerminalCommands()),
    enabled: active && visible && historyOpen && !databaseConnectionId,
    staleTime: 0,
    retry: false,
  });
  const visibleRecentCommands = recentCommandsForShell(history.data ?? [], pane.shellKind);

  useEffect(() => {
    if (fontReady) return;
    let cancelled = false;
    void ensureTerminalFontLoaded().then(() => {
      if (!cancelled) setFontReady(true);
    });
    return () => {
      cancelled = true;
    };
  }, [fontReady]);

  const sendNow = useCallback((value: string) => {
    const sessionId = sessionIdRef.current;
    if (!sessionId || !value) return;
    const available = Math.max(0, MAX_PENDING_INPUT_CHARS - outboundInputRef.current.length);
    outboundInputRef.current += value.slice(0, available);
    if (value.length > available && !inputOverflowWarnedRef.current) {
      inputOverflowWarnedRef.current = true;
      runtimeRef.current?.writelnSystemMessage("\r\n终端输入积压已达上限，后续输入已丢弃");
    }
    if (writeInFlightRef.current) return;

    writeInFlightRef.current = true;
    void (async () => {
      try {
        while (sessionIdRef.current) {
          const chunk = outboundInputRef.current.slice(0, WRITE_CHUNK_CHARS);
          if (!chunk) break;
          outboundInputRef.current = outboundInputRef.current.slice(chunk.length);
          await commandData(commands.writeTerminalInput({ sessionId, data: chunk }));
        }
        if (outboundInputRef.current.length < MAX_PENDING_INPUT_CHARS / 2) {
          inputOverflowWarnedRef.current = false;
        }
      } catch (error) {
        outboundInputRef.current = "";
        runtimeRef.current?.writelnSystemMessage(`\r\n终端输入失败：${errorMessage(error)}`);
      } finally {
        writeInFlightRef.current = false;
      }
    })();
  }, []);

  const flushInput = useCallback(() => {
    if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
    inputTimerRef.current = null;
    // Shell output can arrive through the Channel just before the start command
    // returns its session id. Keep early keystrokes queued until that id exists.
    if (!sessionIdRef.current) return;
    const value = inputQueueRef.current;
    inputQueueRef.current = "";
    sendNow(value);
  }, [sendNow]);

  const queueInput = useCallback(
    (value: string) => {
      if (reconnectingRef.current) return;
      const available = Math.max(0, MAX_PENDING_INPUT_CHARS - inputQueueRef.current.length);
      inputQueueRef.current += value.slice(0, available);
      if (value.length > available && !inputOverflowWarnedRef.current) {
        inputOverflowWarnedRef.current = true;
        runtimeRef.current?.writelnSystemMessage("\r\n终端输入缓冲已达上限，后续输入已丢弃");
      }
      if (new TextEncoder().encode(inputQueueRef.current).byteLength >= 4 * 1024) {
        flushInput();
        return;
      }
      if (inputTimerRef.current === null) {
        inputTimerRef.current = window.setTimeout(flushInput, 8);
      }
    },
    [flushInput],
  );

  const insertText = useCallback(
    (value: string) => {
      runtimeRef.current?.focus();
      queueInput(value);
    },
    [queueInput],
  );

  const recordCommand = useCallback(
    (command: string | null) => {
      if (!command || databaseConnectionId) return;
      void commandData(commands.recordTerminalCommand({ shellKind: pane.shellKind, command }))
        .then(async () => {
          // A first read already in flight can predate the write, even with no cached data.
          await queryClient.cancelQueries({ queryKey: RECENT_COMMANDS_KEY });
          await queryClient.invalidateQueries({ queryKey: RECENT_COMMANDS_KEY });
        })
        .catch(() => toast.error("终端历史命令保存失败", { id: "terminal-history-save" }));
    },
    [pane.shellKind, queryClient, databaseConnectionId],
  );

  const handleStreamEvent = useCallback(
    (event: TerminalStreamEvent) => {
      if (event.sequence !== expectedSequenceRef.current + 1) {
        runtimeRef.current?.writeSystemMessage("\r\n终端事件序列不连续，部分输出可能缺失\r\n");
      }
      expectedSequenceRef.current = event.sequence;
      switch (event.type) {
        case "started":
          runtimeRef.current?.applyRendererTraits(event.rendererTraits);
          if (event.cwd && event.cwd !== latestCwdRef.current) {
            latestCwdRef.current = event.cwd;
            onCwdChange(event.cwd);
          }
          break;
        case "output":
          runtimeRef.current?.writeProcessData(event.sessionId, event.data);
          break;
        case "shellState":
          if (event.cwd && event.cwd !== latestCwdRef.current) {
            latestCwdRef.current = event.cwd;
            onCwdChange(event.cwd);
          }
          if (event.phase === "running" && pane.shellKind !== "powerShell7" && pane.shellKind !== "windowsPowerShell") {
            recordCommand(event.command);
          } else if (
            event.phase === "finished" &&
            (pane.shellKind === "powerShell7" || pane.shellKind === "windowsPowerShell")
          ) {
            recordCommand(event.command);
          }
          break;
        case "exited":
          runtimeRef.current?.writeSystemMessage(
            event.exitCode === null
              ? "\r\nShell 已退出\r\n"
              : `\r\nShell 已退出（${event.exitCode}）\r\n`,
          );
          break;
        case "failed":
          runtimeRef.current?.writeSystemMessage(
            `\r\n[${event.error.code}] ${event.error.message}\r\n`,
          );
          break;
      }
    },
    [onCwdChange, pane.shellKind, recordCommand],
  );

  useLayoutEffect(() => {
    if (!fontReady) return;
    const host = hostRef.current;
    if (!host) return;
    let cancelled = false;
    let startPromise: Promise<void> | null = null;
    expectedSequenceRef.current = 0;
    const surfaceStyle = window.getComputedStyle(host);
    let ended = false;
    let ownedSessionId: string | null = null;
    let resizing = false;
    let retryTimer: number | null = null;
    const cancelResizeRetry = () => {
      if (retryTimer !== null) window.clearTimeout(retryTimer);
      retryTimer = null;
    };
    // Keep ownership for the close barrier, but never use an exited session
    // for input or resize, even if the start response has not arrived yet.
    const endSession = () => {
      if (ended) return;
      ended = true;
      cancelResizeRetry();
      sessionIdRef.current = null;
      setConnected(false);
      onSessionReady(pane.id, null, null);
    };
    const syncGrid = async (retry = false) => {
      const sessionId = sessionIdRef.current;
      if (!sessionId || resizing || cancelled || ended || reconnectingRef.current) return;
      cancelResizeRetry();
      resizing = true;
      try {
        while (!cancelled && !ended && !reconnectingRef.current && !runtime.ptyResizeDeferred) {
          const { columns, rows } = runtime;
          try {
            await commandData(commands.resizeTerminalSession({ sessionId, columns, rows }));
          } catch (error) {
            if (cancelled || ended || reconnectingRef.current) return;
            const code = error instanceof AppCommandError ? error.detail.code : undefined;
            if (code === "terminal.closed" || code === "terminal.not_found") {
              endSession();
              return;
            }
            if (columns === runtime.columns && rows === runtime.rows) {
              // Applying a grid is idempotent. Retry a transient PTY failure once,
              // unless a new grid or the end of the session supersedes it.
              if (!retry && code === "terminal.resize_failed") {
                retryTimer = window.setTimeout(() => void syncGrid(true), RESIZE_RETRY_MS);
              } else {
                toast.error("终端尺寸同步失败", {
                  id: "terminal-resize",
                  description: error instanceof AppCommandError ? error.detail.message : undefined,
                });
              }
              return;
            }
          }
          if (columns === runtime.columns && rows === runtime.rows) break;
          retry = false;
        }
      } finally {
        resizing = false;
      }
    };
    const runtime: TerminalRuntime = new TerminalRuntime({
      host,
      ...(databaseConnectionId || host.closest(".terminal-assets-workspace") ? {
        scrollbarWidth: Number.parseFloat(surfaceStyle.getPropertyValue("--ui-scrollbar-size"))
          + Number.parseFloat(surfaceStyle.getPropertyValue("--ui-scrollbar-content-gap")),
      } : {}),
      theme: terminalTheme(host),
      visible,
      onData: (value) => {
        if (cancelled || ended) return;
        // onData also carries automatic terminal replies (for example CSI 6n).
        if (isMultilinePaste(value)) {
          setPasteValue(value);
          setPasteOpen(true);
          return;
        }
        queueInput(value);
      },
      onGridResize: () => void syncGrid(),
      acknowledgeOutput: (sessionId, charCount) =>
        commandData(commands.acknowledgeTerminalOutput({ sessionId, charCount })).then(
          () => undefined,
        ),
      onAcknowledgeError: (error) => {
        if (runtimeRef.current === runtime) {
          runtime.writelnSystemMessage(`\r\n终端输出确认失败：${errorMessage(error)}`);
        }
      },
    });
    runtimeRef.current = runtime;
    const selectionListener = runtime.terminal.onSelectionChange(() => {
      setHasSelection(runtime.terminal.hasSelection());
    });
    const themeObserver = new MutationObserver(() => {
      runtime.setTheme(terminalTheme(host));
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    const channel = new Channel<TerminalStreamEvent>();
    channel.onmessage = (event) => {
      if (cancelled) return;
      if (event.type === "exited" || event.type === "failed") endSession();
      if (separateWslPrompt && event.type === "shellState") runtime.handleWslPhase(event.phase);
      handleStreamEvent(event);
    };

    const start = async () => {
      try {
        const { columns, rows } = runtime;
        const result = await commandData(
          commands.startTerminalSession(
            {
              ...(databaseConnectionId ? { databaseConnectionId, databaseCliDatabase: database ?? null } : {}),
              paneId: pane.id,
              shellKind: pane.shellKind,
              startingDirectory: pane.lastKnownCwd,
              separateWslPrompt,
              terminalAssetId: pane.terminalAssetId ?? null,
              columns,
              rows,
            },
            channel,
          ),
        );
        if (cancelled) {
          await commandData(commands.closeTerminalSession({ sessionId: result.sessionId }));
          return;
        }
        ownedSessionId = result.sessionId;
        if (ended) return;
        sessionIdRef.current = result.sessionId;
        if (columns !== runtime.columns || rows !== runtime.rows) void syncGrid();
        setConnected(true);
        setCapabilities(result.capabilities);
        flushInput();
        if (result.initialCwd && result.initialCwd !== latestCwdRef.current) {
          latestCwdRef.current = result.initialCwd;
          onCwdChange(result.initialCwd);
        }
        onSessionReady(pane.id, result.sessionId, result.capabilities);
      } catch (error) {
        if (!cancelled) {
          runtime.writelnSystemMessage(`\r\n无法启动终端：${errorMessage(error)}`);
        }
      } finally {
        if (!cancelled) setStarting(false);
      }
    };
    const resizeObserver = new ResizeObserver(() => runtime.layout());
    resizeObserver.observe(host);
    startPromise = (async () => {
      await runtime.waitForInitialDimensions();
      if (cancelled) return;
      await waitForPaneRelease(pane.id);
      if (!cancelled) await start();
    })();

    return () => {
      cancelled = true;
      cancelResizeRetry();
      channel.onmessage = () => undefined;
      themeObserver.disconnect();
      resizeObserver.disconnect();
      selectionListener.dispose();
      if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
      const sessionId = ownedSessionId;
      sessionIdRef.current = null;
      if (!ended) onSessionReady(pane.id, null, null);
      inputQueueRef.current = "";
      outboundInputRef.current = "";
      runtime.dispose();
      if (runtimeRef.current === runtime) runtimeRef.current = null;
      if (pane.terminalAssetId) {
        // The pane id is also the backend owner while an SSH handshake is in
        // progress, before a session id exists for the normal close command.
        void commands.cancelTerminalConnectionTest(pane.id).catch(() => undefined);
      }
      if (sessionId) {
        const release = commandData(commands.closeTerminalSession({ sessionId }));
        trackPaneRelease(pane.id, release);
      } else if (startPromise) {
        // A cancelled start closes the just-created backend session before it resolves.
        trackPaneRelease(pane.id, startPromise);
      }
    };
    // Pane identity and shell are immutable; cwd updates must not recreate the PTY.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fontReady, pane.id, pane.shellKind, pane.terminalAssetId, separateWslPrompt, databaseConnectionId, database]);

  useEffect(() => {
    runtimeRef.current?.setVisible(visible);
  }, [visible]);

  useEffect(() => {
    if (!active || !visible) return;
    const frame = requestAnimationFrame(() => {
      if (!contextMenuOpenRef.current) runtimeRef.current?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [active, visible]);

  const paneClasses = `terminal-pane${active ? " is-active" : ""}${visible ? "" : " is-hidden"}`;

  const copySelection = async () => {
    const value = menuSelectionRef.current;
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
    } catch (error) {
      toast.error("复制失败", { description: errorMessage(error) });
    }
  };

  const pasteClipboard = async () => {
    const runtime = runtimeRef.current;
    if (!runtime || !connected || reconnectingRef.current) return;
    try {
      const value = await navigator.clipboard.readText();
      if (runtimeRef.current !== runtime || reconnectingRef.current) return;
      if (isMultilinePaste(value)) {
        setPasteValue(value);
        setPasteOpen(true);
      } else {
        runtime.focus();
        runtime.terminal.paste(value);
      }
    } catch (error) {
      toast.error("粘贴失败", { description: errorMessage(error) });
    }
  };

  const reconnect = async () => {
    if (starting || reconnectingRef.current) return;
    reconnectingRef.current = true;
    setReconnecting(true);
    const runtime = runtimeRef.current;
    try {
      const sessionId = sessionIdRef.current;
      // A replacement must only mount after close has acknowledged resource release.
      if (sessionId) await commandData(commands.closeTerminalSession({ sessionId }));
      if (runtimeRef.current === runtime) onReconnect();
    } catch (error) {
      if (runtimeRef.current !== runtime) return;
      reconnectingRef.current = false;
      setReconnecting(false);
      toast.error("重新连接失败", { description: errorMessage(error) });
    }
  };

  const onDrop = async (event: DragEvent<HTMLDivElement>) => {
    if (pane.terminalAssetId) return;
    const entryRef = takeTerminalEntryDrop(event);
    const sessionId = sessionIdRef.current;
    if (!entryRef || !sessionId) return;
    try {
      const result = await commandData(commands.formatEntryForTerminal({ entryRef, sessionId }));
      runtimeRef.current?.focus();
      queueInput(result.value);
    } catch (error) {
      runtimeRef.current?.writelnSystemMessage(
        `\r\n无法插入文件路径：${errorMessage(error)}`,
      );
    }
  };

  function searchOutput(backward = false) {
    const terminal = runtimeRef.current?.terminal;
    if (!terminal || !search) return;
    const selection = terminal.getSelectionPosition();
    const from = selection ? backward ? { row: selection.start.y, column: selection.start.x } : { row: selection.end.y, column: selection.end.x } : { row: terminal.buffer.active.viewportY, column: 0 };
    const match = findTerminalText(terminal.buffer.active, terminal.cols, search, from, backward);
    setSearchMessage(match ? "" : "没有匹配的终端输出");
    if (match) { terminal.select(match.column, match.row, match.length); terminal.scrollToLine(match.row); }
  }
  // Keep insertion bound to the active pane, even when its control lives in the toolbar.
  const historyMenu = active && !databaseConnectionId ? (
    <HoverCard.Root
      open={historyOpen}
      openDelay={180}
      closeDelay={120}
      onOpenChange={setHistoryOpen}
    >
      <HoverCard.Trigger asChild>
        <button
          className="icon-button"
          type="button"
          title="最近历史命令"
          aria-label="最近历史命令"
        >
          <History size={16} />
        </button>
      </HoverCard.Trigger>
      <HoverCard.Portal>
        <HoverCard.Content
          className="terminal-history-popover terminal-scroll-surface"
          align="end"
          sideOffset={6}
        >
          <div className="terminal-history-popover__heading">
            <strong>最近历史命令</strong>
            <span>{visibleRecentCommands.length} / 20</span>
          </div>
          <div className="terminal-history-popover__list">
            {visibleRecentCommands.map((item) => (
              <button
                key={item.id}
                type="button"
                title={item.command}
                onClick={() => {
                  insertText(encodeCommandInsertion(item.command, capabilities.bracketedPaste));
                  setHistoryOpen(false);
                }}
              >
                <code>{item.command}</code>
              </button>
            ))}
            {history.isError ? (
              <div className="empty-compact" role="alert">历史命令读取失败，请重新打开重试</div>
            ) : visibleRecentCommands.length === 0 && (
              <div className="empty-compact" role="status">
                {history.isPending ? "正在读取历史命令…" : "当前 Shell 暂无历史命令"}
              </div>
            )}
          </div>
        </HoverCard.Content>
      </HoverCard.Portal>
    </HoverCard.Root>
  ) : null;

  return (
    <section
      className={paneClasses}
      aria-label={`${databaseConnectionId ? "数据库命令行" : pane.terminalAssetId ? "SSH" : shellLabel(pane.shellKind)} 终端窗格`}
      onMouseDown={onActivate}
      onDragOver={(event) => { if (!pane.terminalAssetId && sessionIdRef.current) allowTerminalEntryDrop(event, "copy"); }}
      onDragLeave={leaveNativeDrop}
      onDrop={onDrop}
    >
      <div className="terminal-pane__surface">
        {active && databaseConnectionId && <div className="database-terminal-tools">
          {searchOpen && <form className="database-terminal-tools__search" onSubmit={(event) => { event.preventDefault(); searchOutput(); }}><label className="search-field"><Search size={16} aria-hidden="true" /><input autoFocus aria-label="搜索终端输出" placeholder="搜索终端输出" maxLength={256} value={search} onChange={(event) => { setSearch(event.target.value); setSearchMessage(""); }} onKeyDown={(event) => { if (event.key === "Escape") { setSearchOpen(false); runtimeRef.current?.focus(); } }} /></label><button type="button" className="icon-button" title="上一个匹配" aria-label="上一个终端匹配" disabled={!search} onClick={() => searchOutput(true)}><ArrowUp size={16} /></button><button type="submit" className="icon-button" title="下一个匹配" aria-label="下一个终端匹配" disabled={!search}><ArrowDown size={16} /></button><span role="status">{searchMessage}</span></form>}
          <button type="button" className="icon-button" title={searchOpen ? "关闭搜索" : "搜索终端输出"} aria-label={searchOpen ? "关闭终端搜索" : "搜索终端输出"} aria-expanded={searchOpen} onClick={() => { setSearchOpen(!searchOpen); if (searchOpen) runtimeRef.current?.focus(); }}>{searchOpen ? <X size={16} /> : <Search size={16} />}</button>
          <Popover><PopoverTrigger asChild><button type="button" className="icon-button" title="历史记录" aria-label="数据库命令历史"><History size={16} /></button></PopoverTrigger><PopoverContent align="end" className="database-terminal-history database-scroll-surface"><strong>历史记录</strong><p>使用数据库客户端自身的命令历史。</p><div><button type="button" className="button button--secondary" disabled={!connected} onClick={() => { insertText("\x1b[A"); runtimeRef.current?.focus(); }}><ArrowUp size={16} />上一条</button><button type="button" className="button button--secondary" disabled={!connected} onClick={() => { insertText("\x1b[B"); runtimeRef.current?.focus(); }}><ArrowDown size={16} />下一条</button></div></PopoverContent></Popover>
        </div>}

        {historyMenu && (historyTarget
          ? createPortal(historyMenu, historyTarget)
          : <div className="terminal-pane__history-float">{historyMenu}</div>)}
        <ContextMenu onOpenChange={(open) => {
          contextMenuOpenRef.current = open;
          if (open) {
            menuSelectionRef.current = runtimeRef.current?.terminal.getSelection() ?? "";
            setHasSelection(menuSelectionRef.current.length > 0);
            onActivate();
          }
        }}>
          <ContextMenuTrigger asChild>
            <div
              className="terminal-pane__xterm"
              ref={hostRef}
              onPaste={(event) => {
                const value = event.clipboardData.getData("text");
                if (!isMultilinePaste(value)) return;
                event.preventDefault();
                event.stopPropagation();
                setPasteValue(value);
                setPasteOpen(true);
              }}
            />
          </ContextMenuTrigger>
          <ContextMenuContent className="terminal-scroll-surface" onCloseAutoFocus={(event) => {
            event.preventDefault();
            if (visible) runtimeRef.current?.focus();
          }}>
            <ContextMenuItem disabled={!hasSelection} onSelect={() => void copySelection()}>
              <Copy size={14} aria-hidden="true" />复制
            </ContextMenuItem>
            <ContextMenuItem disabled={!connected || reconnecting} onSelect={() => void pasteClipboard()}>
              <ClipboardPaste size={14} aria-hidden="true" />粘贴
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem disabled={!canCreateTerminal} onSelect={onNewTerminal}>
              <SquarePlus size={14} aria-hidden="true" />新终端窗口
            </ContextMenuItem>
            <ContextMenuItem disabled={!fontReady || reconnecting} onSelect={() => runtimeRef.current?.terminal.clear()}>
              <Eraser size={14} aria-hidden="true" />清屏
            </ContextMenuItem>
            <ContextMenuItem disabled={starting || reconnecting} onSelect={() => void reconnect()}>
              <RotateCw size={14} aria-hidden="true" />{reconnecting ? "正在重新连接…" : "重新连接"}
            </ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>
      </div>
      <PastePreviewDialog
        open={pasteOpen}
        value={pasteValue}
        shellKind={pane.shellKind}
        capabilities={capabilities}
        onOpenChange={setPasteOpen}
        onConfirm={(decision) => {
          setPasteOpen(false);
          runtimeRef.current?.focus();
          queueInput(encodePaste(decision));
        }}
      />
    </section>
  );
});

export type PaneSessionState = {
  sessionId: string;
  capabilities: ShellCapabilities;
};

export function activeSession(
  sessions: Map<string, PaneSessionState>,
  paneId: string | undefined,
): PaneSessionState | null {
  return paneId ? sessions.get(paneId) ?? null : null;
}
