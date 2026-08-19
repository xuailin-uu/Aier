import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type DragEvent,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import { Channel } from "@tauri-apps/api/core";
import { CircleStop, History, X } from "lucide-react";

import { commands } from "../../lib/ipc/bindings";
import type {
  CommandBlock,
  ShellCapabilities,
  TerminalPaneSnapshot,
  TerminalStreamEvent,
} from "../../lib/ipc/bindings";
import { CommandBlockList, terminalTheme } from "./CommandBlockList";
import { commandData, errorMessage } from "./ipc";
import { encodePaste, isMultilinePaste } from "./paste-policy";
import { trackPaneRelease, waitForPaneRelease } from "./session-lifecycle";
import { PastePreviewDialog } from "./TerminalDialogs";
import { shellLabel } from "./workspace-model";

type TerminalPaneProps = {
  pane: TerminalPaneSnapshot;
  active: boolean;
  visible: boolean;
  canClose: boolean;
  onActivate: () => void;
  onClose: () => void;
  onCwdChange: (cwd: string | null) => void;
  onSessionReady: (
    paneId: string,
    sessionId: string | null,
    capabilities: ShellCapabilities | null,
  ) => void;
  onBlocksChange: (paneId: string, blocks: CommandBlock[]) => void;
  registerWriter: (paneId: string, writer: ((value: string) => void) | null) => void;
};

const FALLBACK_CAPABILITIES: ShellCapabilities = {
  commandBlocks: false,
  cwdTracking: false,
  exitCode: false,
  bracketedPaste: false,
};

const MAX_HISTORY_BLOCKS = 50;
const MAX_LIVE_BLOCK_OUTPUT_CHARS = 128 * 1024;
const MAX_PENDING_INPUT_CHARS = 16 * 1024;
const WRITE_CHUNK_CHARS = 4 * 1024;

function uuid(): string {
  return globalThis.crypto?.randomUUID?.() ?? `request-${Date.now()}-${Math.random()}`;
}

export function TerminalPane({
  pane,
  active,
  visible,
  canClose,
  onActivate,
  onClose,
  onCwdChange,
  onSessionReady,
  onBlocksChange,
  registerWriter,
}: TerminalPaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const capabilitiesRef = useRef<ShellCapabilities>(FALLBACK_CAPABILITIES);
  const runningBlockRef = useRef<CommandBlock | null>(null);
  const runningOutputRef = useRef("");
  const runningOutputTruncatedRef = useRef(false);
  const interruptRequestedRef = useRef(false);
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
  const [showBlocks, setShowBlocks] = useState(false);
  const queryClient = useQueryClient();

  const historyQuery = useQuery({
    queryKey: ["terminal-command-blocks", pane.id],
    queryFn: () =>
      commandData(commands.listTerminalCommandBlocks({ paneId: pane.id, limit: MAX_HISTORY_BLOCKS })),
  });
  const [blocks, setBlocks] = useState<CommandBlock[]>([]);
  const sequenceRef = useRef(0);

  useEffect(() => {
    if (!historyQuery.data) return;
    setBlocks(historyQuery.data);
    sequenceRef.current = historyQuery.data.at(-1)?.sequence ?? 0;
  }, [historyQuery.data]);

  useEffect(() => onBlocksChange(pane.id, blocks), [blocks, onBlocksChange, pane.id]);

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

  useEffect(() => {
    registerWriter(pane.id, insertText);
    return () => registerWriter(pane.id, null);
  }, [insertText, pane.id, registerWriter]);

  const finishBlock = useCallback(
    (event: TerminalStreamEvent, interrupted = false) => {
      if (!capabilitiesRef.current.commandBlocks) return;
      const now = new Date();
      const base = runningBlockRef.current ?? {
        id: uuid(),
        paneId: pane.id,
        sequence: ++sequenceRef.current,
        shellKind: pane.shellKind,
        state: "running" as const,
        command: null,
        cwd: latestCwdRef.current,
        startedAt: now.toISOString(),
        finishedAt: null,
        durationMs: null,
        exitCode: null,
        snapshot: null,
        truncated: false,
        requestId: event.taskId,
      };
      const exitCode = event.type === "shellState" ? event.exitCode : null;
      const command = event.type === "shellState" ? event.command : base.command;
      const finishedAt = now.toISOString();
      const wasInterrupted = interrupted || interruptRequestedRef.current;
      interruptRequestedRef.current = false;
      const block: CommandBlock = {
        ...base,
        state: wasInterrupted
          ? "interrupted"
          : exitCode === null
            ? "completedUnknown"
            : exitCode === 0
              ? "succeeded"
              : "failed",
        command: command ?? base.command,
        cwd: latestCwdRef.current,
        finishedAt,
        durationMs: Math.max(0, now.getTime() - new Date(base.startedAt).getTime()),
        exitCode,
        snapshot: runningOutputRef.current || null,
        truncated: base.truncated || runningOutputTruncatedRef.current,
      };
      runningBlockRef.current = null;
      runningOutputRef.current = "";
      runningOutputTruncatedRef.current = false;
      setBlocks((current) =>
        [...current.filter((item) => item.id !== block.id), block].slice(-MAX_HISTORY_BLOCKS),
      );
      void commandData(commands.saveTerminalCommandBlocks({ block }))
        .then((stored) => {
          setBlocks((current) => current.map((item) => (item.id === stored.id ? stored : item)));
          return queryClient.invalidateQueries({ queryKey: ["recent-terminal-commands"] });
        })
        .catch(() => {
          terminalRef.current?.writeln("\r\n临时模式：命令块仅保留在当前窗口");
        });
    },
    [pane.id, pane.shellKind, queryClient],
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
          if (runningBlockRef.current && !runningOutputTruncatedRef.current) {
            const remaining = MAX_LIVE_BLOCK_OUTPUT_CHARS - runningOutputRef.current.length;
            if (event.data.length > remaining) {
              runningOutputRef.current += event.data.slice(0, Math.max(0, remaining));
              runningOutputTruncatedRef.current = true;
            } else {
              runningOutputRef.current += event.data;
            }
          }
          break;
        case "shellState":
          if (event.cwd && event.cwd !== latestCwdRef.current) {
            latestCwdRef.current = event.cwd;
            onCwdChange(event.cwd);
          }
          if (
            event.phase === "running" &&
            capabilitiesRef.current.commandBlocks &&
            !runningBlockRef.current
          ) {
            const block: CommandBlock = {
              id: uuid(),
              paneId: pane.id,
              sequence: ++sequenceRef.current,
              shellKind: pane.shellKind,
              state: "running",
              command: event.command,
              cwd: latestCwdRef.current,
              startedAt: new Date().toISOString(),
              finishedAt: null,
              durationMs: null,
              exitCode: null,
              snapshot: null,
              truncated: false,
              requestId: event.taskId,
            };
            runningBlockRef.current = block;
            runningOutputRef.current = "";
            runningOutputTruncatedRef.current = false;
            setBlocks((current) => [...current, block].slice(-MAX_HISTORY_BLOCKS));
          }
          if (
            event.phase === "finished" &&
            (runningBlockRef.current !== null || event.command !== null)
          ) {
            finishBlock(event);
          }
          break;
        case "exited":
          if (runningBlockRef.current) finishBlock(event, true);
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
    [finishBlock, onCwdChange, pane.id, pane.shellKind],
  );

  useLayoutEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    let cancelled = false;
    let startPromise: Promise<void> | null = null;
    const terminal = new Terminal({
      allowProposedApi: false,
      cursorBlink: true,
      fontFamily: '"Cascadia Code", "Cascadia Mono", ui-monospace, monospace',
      fontSize: 13,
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
        capabilitiesRef.current = result.capabilities;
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

    const resizeObserver = new ResizeObserver(() => {
      if (!visibleRef.current || cancelled) return;
      if (resizeTimerRef.current !== null) window.clearTimeout(resizeTimerRef.current);
      resizeTimerRef.current = window.setTimeout(() => {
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
      }, 60);
    });
    resizeObserver.observe(host);

    return () => {
      cancelled = true;
      channel.onmessage = () => undefined;
      inputDisposable.dispose();
      themeObserver.disconnect();
      resizeObserver.disconnect();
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
    if (!visible) return;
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
        <button
          className={showBlocks ? "icon-button is-active" : "icon-button"}
          type="button"
          title="查看命令与输出历史"
          aria-label="查看命令与输出历史"
          aria-pressed={showBlocks}
          disabled={!capabilities.commandBlocks}
          onClick={() => {
            setShowBlocks((value) => {
              if (value) requestAnimationFrame(() => terminalRef.current?.focus());
              return !value;
            });
          }}
        >
          <History size={15} />
        </button>
        {status === "running" && (
          <button
            className="icon-button"
            type="button"
            title="发送 Ctrl+C"
            onClick={() => {
              const sessionId = sessionIdRef.current;
              if (sessionId) {
                interruptRequestedRef.current = runningBlockRef.current !== null;
                void commandData(commands.interruptTerminalCommand({ sessionId })).catch((error) => {
                  interruptRequestedRef.current = false;
                  terminalRef.current?.writeln(`\r\n无法发送 Ctrl+C：${errorMessage(error)}`);
                });
              }
            }}
          >
            <CircleStop size={15} />
          </button>
        )}
        {canClose && (
          <button className="icon-button" type="button" title="关闭窗格" onClick={onClose}>
            <X size={15} />
          </button>
        )}
      </header>
      {showBlocks && capabilities.commandBlocks && (
        <div className="terminal-pane__history" role="region" aria-label="命令与输出历史">
          <div className="terminal-pane__history-label">
            <History size={13} />
            <strong>命令与输出历史</strong>
            <span>{blocks.length} 条</span>
            <button
              className="icon-button"
              type="button"
              aria-label="关闭命令历史"
              onClick={() => {
                setShowBlocks(false);
                requestAnimationFrame(() => terminalRef.current?.focus());
              }}
            >
              <X size={14} />
            </button>
          </div>
          <CommandBlockList blocks={blocks} />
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
