import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type DragEvent,
} from "react";
import { useQueryClient } from "@tanstack/react-query";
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
import {
  DEFAULT_TERMINAL_FONT_SIZE,
  TerminalRuntime,
} from "./terminal-runtime";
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
  pane,
  active,
  visible,
  recentCommands,
  onActivate,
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
  const [historyOpen, setHistoryOpen] = useState(false);
  const queryClient = useQueryClient();
  const visibleRecentCommands = recentCommandsForShell(recentCommands, pane.shellKind);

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
    const runtime = new TerminalRuntime({
      host,
      theme: terminalTheme(),
      visible,
      onData: (value) => {
        // onData also carries automatic terminal replies (for example CSI 6n).
        if (isMultilinePaste(value)) {
          setPasteValue(value);
          setPasteOpen(true);
          return;
        }
        queueInput(value);
      },
      onGridResize: (columns, rows) => {
        const sessionId = sessionIdRef.current;
        if (!sessionId) return;
        void commandData(
          commands.resizeTerminalSession({ sessionId, columns, rows }),
        ).catch(() => undefined);
      },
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
    const themeObserver = new MutationObserver(() => {
      runtime.setTheme(terminalTheme());
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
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
              terminalAssetId: pane.terminalAssetId ?? null,
              columns: Math.max(2, runtime.columns),
              rows: Math.max(2, runtime.rows),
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
        if (result.initialCwd && result.initialCwd !== latestCwdRef.current) {
          latestCwdRef.current = result.initialCwd;
          onCwdChange(result.initialCwd);
        }
        onSessionReady(pane.id, result.sessionId, result.capabilities);
      } catch (error) {
        if (!cancelled) {
          runtime.writelnSystemMessage(`\r\n无法启动终端：${errorMessage(error)}`);
        }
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
      channel.onmessage = () => undefined;
      themeObserver.disconnect();
      resizeObserver.disconnect();
      if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
      const sessionId = sessionIdRef.current;
      sessionIdRef.current = null;
      onSessionReady(pane.id, null, null);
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
  }, [fontReady, pane.id, pane.shellKind, pane.terminalAssetId]);

  useEffect(() => {
    runtimeRef.current?.setVisible(visible);
    if (!visible) return;
    const frame = requestAnimationFrame(() => {
      runtimeRef.current?.layout(true);
    });
    return () => cancelAnimationFrame(frame);
  }, [visible]);

  useEffect(() => {
    if (!active || !visible) return;
    const frame = requestAnimationFrame(() => {
      runtimeRef.current?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [active, visible]);

  const paneClasses = `terminal-pane${active ? " is-active" : ""}${visible ? "" : " is-hidden"}`;

  const onDrop = async (event: DragEvent) => {
    if (pane.terminalAssetId) return;
    event.preventDefault();
    const entryRef = event.dataTransfer.getData("application/x-tools-entry-ref");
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

  return (
    <section
      className={paneClasses}
      aria-label={`${pane.terminalAssetId ? "SSH" : shellLabel(pane.shellKind)} 终端窗格`}
      onMouseDown={onActivate}
      onDragOver={(event) => { if (!pane.terminalAssetId) event.preventDefault(); }}
      onDrop={onDrop}
    >
      <div className="terminal-pane__surface">
        {active && (
          <div className="terminal-pane__history-float">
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
                        title={item.command}
                        onClick={() => {
                          insertText(encodeCommandInsertion(item.command, capabilities.bracketedPaste));
                          setHistoryOpen(false);
                        }}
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
          </div>
        )}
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
