import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type DragEvent,
} from "react";
import { useQueryClient } from "@tanstack/react-query";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import { Channel } from "@tauri-apps/api/core";
import { History } from "lucide-react";
import { HoverCard } from "radix-ui";

import { commands } from "../../lib/ipc/bindings";
import type {
  RecentTerminalCommand,
  ShellCapabilities,
  TerminalPaneSnapshot,
  TerminalStreamEvent,
} from "../../lib/ipc/bindings";
import { terminalTheme } from "./CommandBlockList";
import { commandData, errorMessage } from "./ipc";
import { encodePaste, isMultilinePaste } from "./paste-policy";
import { encodeCommandInsertion, recentCommandsForShell } from "./recent-commands";
import { trackPaneRelease, waitForPaneRelease } from "./session-lifecycle";
import { PastePreviewDialog } from "./TerminalDialogs";
import { shellLabel } from "./workspace-model";

type TerminalPaneProps = {
  pane: TerminalPaneSnapshot;
  active: boolean;
  visible: boolean;
  recentCommands: RecentTerminalCommand[];
  onActivate: () => void;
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
const WRITE_CHUNK_CHARS = 4 * 1024;
const MIN_TERMINAL_FONT_SIZE = 9;
const MAX_TERMINAL_FONT_SIZE = 24;
const DEFAULT_TERMINAL_FONT_SIZE = 13;
const TERMINAL_FONT_FAMILY = '"JetBrains Mono Variable", "Microsoft YaHei UI", ui-monospace, monospace';

export function TerminalPane({
  pane,
  active,
  visible,
  recentCommands,
  onActivate,
  onCwdChange,
  onSessionReady,
}: TerminalPaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const latestCwdRef = useRef<string | null>(pane.lastKnownCwd);
  const expectedSequenceRef = useRef(0);
  const inputQueueRef = useRef("");
  const outboundInputRef = useRef("");
  const writeDrainRef = useRef<Promise<void>>(Promise.resolve());
  const writeInFlightRef = useRef(false);
  const inputOverflowWarnedRef = useRef(false);
  const inputTimerRef = useRef<number | null>(null);
  const resizeTimerRef = useRef<number | null>(null);
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
  const [status, setStatus] = useState<"starting" | "running" | "exited" | "failed">("starting");
  const [capabilities, setCapabilities] = useState(FALLBACK_CAPABILITIES);
  const [pasteValue, setPasteValue] = useState("");
  const [pasteOpen, setPasteOpen] = useState(false);
  const queryClient = useQueryClient();
  const visibleRecentCommands = recentCommandsForShell(recentCommands, pane.shellKind);

  const sendNow = useCallback((value: string) => {
    const sessionId = sessionIdRef.current;
    if (!sessionId || !value) return;
    const available = Math.max(0, MAX_PENDING_INPUT_CHARS - outboundInputRef.current.length);
    outboundInputRef.current += value.slice(0, available);
    if (value.length > available && !inputOverflowWarnedRef.current) {
      inputOverflowWarnedRef.current = true;
      terminalRef.current?.writeln("\r\n终端输入积压已达上限，后续输入已丢弃");
    }
    if (writeInFlightRef.current) return;

    writeInFlightRef.current = true;
    writeDrainRef.current = (async () => {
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
        setStatus("failed");
        terminalRef.current?.writeln(`\r\n终端输入失败：${errorMessage(error)}`);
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
      const available = Math.max(0, MAX_PENDING_INPUT_CHARS - inputQueueRef.current.length);
      inputQueueRef.current += value.slice(0, available);
      if (value.length > available && !inputOverflowWarnedRef.current) {
        inputOverflowWarnedRef.current = true;
        terminalRef.current?.writeln("\r\n终端输入缓冲已达上限，后续输入已丢弃");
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
      terminalRef.current?.focus();
      queueInput(value);
    },
    [queueInput],
  );

  const recordCommand = useCallback(
    (command: string | null) => {
      if (!command) return;
      void commandData(commands.recordTerminalCommand({ shellKind: pane.shellKind, command }))
        .then(() => queryClient.invalidateQueries({ queryKey: ["recent-terminal-commands"] }))
        .catch(() => undefined);
    },
    [pane.shellKind, queryClient],
  );

  const handleStreamEvent = useCallback(
    (event: TerminalStreamEvent) => {
      if (event.sequence !== expectedSequenceRef.current + 1) {
        terminalRef.current?.writeln("\r\n终端事件序列不连续，部分输出可能缺失");
      }
      expectedSequenceRef.current = event.sequence;
      switch (event.type) {
        case "started":
          setStatus("running");
          if (event.cwd && event.cwd !== latestCwdRef.current) {
            latestCwdRef.current = event.cwd;
            onCwdChange(event.cwd);
          }
          break;
        case "output":
          terminalRef.current?.write(event.data);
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
          setStatus("exited");
          terminalRef.current?.writeln(
            event.exitCode === null ? "\r\nShell 已退出" : `\r\nShell 已退出（${event.exitCode}）`,
          );
          break;
        case "failed":
          setStatus("failed");
          terminalRef.current?.writeln(`\r\n[${event.error.code}] ${event.error.message}`);
          break;
      }
    },
    [onCwdChange, pane.shellKind, recordCommand],
  );

  useLayoutEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    let cancelled = false;
    let startPromise: Promise<void> | null = null;
    const terminal = new Terminal({
      allowProposedApi: false,
      cursorBlink: true,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: DEFAULT_TERMINAL_FONT_SIZE,
      lineHeight: 1.25,
      minimumContrastRatio: 4.5,
      scrollback: 5_000,
      theme: terminalTheme(),
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(host);
    terminalRef.current = terminal;
    fitRef.current = fit;
    const themeObserver = new MutationObserver(() => {
      terminal.options.theme = terminalTheme();
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    const initialFitFrame = requestAnimationFrame(() => fit.fit());
    terminal.focus();

    const inputDisposable = terminal.onData((value) => {
      if (isMultilinePaste(value)) {
        setPasteValue(value);
        setPasteOpen(true);
        return;
      }
      queueInput(value);
    });
    const channel = new Channel<TerminalStreamEvent>();
    channel.onmessage = (event) => {
      if (!cancelled) handleStreamEvent(event);
    };

    const start = async () => {
      try {
        const result = await commandData(
          commands.startTerminalSession(
            {
              paneId: pane.id,
              shellKind: pane.shellKind,
              startingDirectory: pane.lastKnownCwd,
              columns: Math.max(2, terminal.cols),
              rows: Math.max(2, terminal.rows),
            },
            channel,
          ),
        );
        if (cancelled) {
          await commandData(commands.closeTerminalSession({ sessionId: result.sessionId }));
          return;
        }
        sessionIdRef.current = result.sessionId;
        setCapabilities(result.capabilities);
        flushInput();
        terminal.focus();
        if (result.initialCwd && result.initialCwd !== latestCwdRef.current) {
          latestCwdRef.current = result.initialCwd;
          onCwdChange(result.initialCwd);
        }
        onSessionReady(pane.id, result.sessionId, result.capabilities);
      } catch (error) {
        if (!cancelled) {
          setStatus("failed");
          terminal.writeln(`\r\n无法启动终端：${errorMessage(error)}`);
        }
      }
    };
    // React Strict Mode runs setup/cleanup once before the real development mount.
    // Deferring the side effect prevents that probe from spawning a disposable ConPTY.
    queueMicrotask(() => {
      if (cancelled) return;
      startPromise = (async () => {
        await waitForPaneRelease(pane.id);
        if (!cancelled) await start();
      })();
    });

    const scheduleResize = (delay = 60) => {
      if (!visibleRef.current || cancelled) return;
      if (resizeTimerRef.current !== null) window.clearTimeout(resizeTimerRef.current);
      resizeTimerRef.current = window.setTimeout(() => {
        resizeTimerRef.current = null;
        fit.fit();
        const sessionId = sessionIdRef.current;
        if (sessionId) {
          void commandData(
            commands.resizeTerminalSession({
              sessionId,
              columns: Math.max(2, terminal.cols),
              rows: Math.max(2, terminal.rows),
            }),
          ).catch(() => undefined);
        }
      }, delay);
    };
    void document.fonts
      .load(`${DEFAULT_TERMINAL_FONT_SIZE}px "JetBrains Mono Variable"`)
      .then(() => {
        if (!cancelled) scheduleResize(0);
      });
    const resizeObserver = new ResizeObserver(() => scheduleResize());
    resizeObserver.observe(host);
    const onFontZoom = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      const current = terminal.options.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE;
      const next = Math.min(
        MAX_TERMINAL_FONT_SIZE,
        Math.max(MIN_TERMINAL_FONT_SIZE, current + (event.deltaY < 0 ? 1 : -1)),
      );
      if (next === current) return;
      terminal.options.fontSize = next;
      scheduleResize(24);
    };
    host.addEventListener("wheel", onFontZoom, { passive: false });

    return () => {
      cancelled = true;
      channel.onmessage = () => undefined;
      inputDisposable.dispose();
      themeObserver.disconnect();
      resizeObserver.disconnect();
      host.removeEventListener("wheel", onFontZoom);
      cancelAnimationFrame(initialFitFrame);
      if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
      if (resizeTimerRef.current !== null) window.clearTimeout(resizeTimerRef.current);
      const sessionId = sessionIdRef.current;
      sessionIdRef.current = null;
      onSessionReady(pane.id, null, null);
      if (sessionId) {
        const release = writeDrainRef.current
          .catch(() => undefined)
          .then(() => commandData(commands.closeTerminalSession({ sessionId })));
        trackPaneRelease(pane.id, release);
      } else if (startPromise) {
        // A cancelled start closes the just-created backend session before it resolves.
        trackPaneRelease(pane.id, startPromise);
      }
      inputQueueRef.current = "";
      outboundInputRef.current = "";
      terminal.dispose();
      terminalRef.current = null;
      fitRef.current = null;
    };
    // Pane identity and shell are immutable; cwd updates must not recreate the PTY.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pane.id, pane.shellKind]);

  useEffect(() => {
    if (!visible) {
      terminalRef.current?.blur();
      return;
    }
    const frame = requestAnimationFrame(() => {
      fitRef.current?.fit();
      if (active) terminalRef.current?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [active, visible]);

  const statusClass = `terminal-pane__status terminal-pane__status--${status}`;
  const paneClasses = `terminal-pane${active ? " is-active" : ""}${visible ? "" : " is-hidden"}`;

  const onDrop = async (event: DragEvent) => {
    event.preventDefault();
    const entryRef = event.dataTransfer.getData("application/x-tools-entry-ref");
    const sessionId = sessionIdRef.current;
    if (!entryRef || !sessionId) return;
    try {
      const result = await commandData(commands.formatEntryForTerminal({ entryRef, sessionId }));
      queueInput(result.value);
      terminalRef.current?.focus();
    } catch (error) {
      terminalRef.current?.writeln(`\r\n无法插入文件路径：${errorMessage(error)}`);
    }
  };

  return (
    <section
      className={paneClasses}
      aria-label={`${shellLabel(pane.shellKind)} 终端窗格`}
      onMouseDown={onActivate}
      onDragOver={(event) => event.preventDefault()}
      onDrop={onDrop}
    >
      <header className="terminal-pane__header">
        <span className={statusClass} aria-hidden="true" />
        <strong>{shellLabel(pane.shellKind)}</strong>
        {pane.shellKind === "wslDefault" && <span className="badge badge--warning">原始模式</span>}
        <HoverCard.Root openDelay={180} closeDelay={120}>
          <HoverCard.Trigger asChild>
            <button
              className="icon-button"
              type="button"
              title="最近历史命令"
              aria-label="最近历史命令"
            >
              <History size={15} />
            </button>
          </HoverCard.Trigger>
          <HoverCard.Portal>
            <HoverCard.Content
              className="terminal-history-popover"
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
                    onClick={() =>
                      insertText(encodeCommandInsertion(item.command, capabilities.bracketedPaste))
                    }
                  >
                    <code>{item.command}</code>
                  </button>
                ))}
                {visibleRecentCommands.length === 0 && (
                  <div className="empty-compact">当前 Shell 暂无历史命令</div>
                )}
              </div>
            </HoverCard.Content>
          </HoverCard.Portal>
        </HoverCard.Root>
      </header>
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
      <PastePreviewDialog
        open={pasteOpen}
        value={pasteValue}
        shellKind={pane.shellKind}
        capabilities={capabilities}
        onOpenChange={setPasteOpen}
        onConfirm={(decision) => {
          setPasteOpen(false);
          queueInput(encodePaste(decision));
          terminalRef.current?.focus();
        }}
      />
    </section>
  );
}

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
