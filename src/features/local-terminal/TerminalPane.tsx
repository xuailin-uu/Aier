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
import { SerializeAddon } from "@xterm/addon-serialize";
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
import { isLayoutDragActive, onLayoutDragEnd } from "../../lib/layout-drag";
import { terminalTheme } from "./CommandBlockList";
import { commandData, errorMessage } from "./ipc";
import { encodePaste, isMultilinePaste } from "./paste-policy";
import { encodeCommandInsertion, recentCommandsForShell } from "./recent-commands";
import { trackPaneRelease, waitForPaneRelease } from "./session-lifecycle";
import { PastePreviewDialog } from "./TerminalDialogs";
import { nativeScrollbackSequence, TerminalNormalHistory } from "./terminal-normal-history";
import { TerminalScreenHistory } from "./terminal-screen-history";
import {
  shouldHandleTerminalHistoryWheel,
  terminalHistoryScrollLines,
} from "./terminal-wheel";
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
const TERMINAL_SCROLLBAR_WIDTH = 6;
// Bound every pane independently: MAX_SESSIONS is 8 on the backend, so normal
// terminal history can retain at most 40,000 rendered lines application-wide.
const TERMINAL_SCROLLBACK_LINES = 5_000;
const TERMINAL_FONT_FAMILY = '"JetBrains Mono Variable", "Microsoft YaHei UI", ui-monospace, monospace';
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
  const scheduleTerminalResizeRef = useRef<((delay?: number) => void) | null>(null);
  const terminalOutputWriterRef = useRef<((data: string) => void) | null>(null);
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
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
      const writeOutput = (data: string) => {
        const writer = terminalOutputWriterRef.current;
        if (writer) writer(data);
        else terminalRef.current?.write(data);
      };
      if (event.sequence !== expectedSequenceRef.current + 1) {
        writeOutput("\r\n终端事件序列不连续，部分输出可能缺失\r\n");
      }
      expectedSequenceRef.current = event.sequence;
      switch (event.type) {
        case "started":
          if (event.cwd && event.cwd !== latestCwdRef.current) {
            latestCwdRef.current = event.cwd;
            onCwdChange(event.cwd);
          }
          break;
        case "output":
          writeOutput(event.data);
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
          writeOutput(
            event.exitCode === null
              ? "\r\nShell 已退出\r\n"
              : `\r\nShell 已退出（${event.exitCode}）\r\n`,
          );
          break;
        case "failed":
          writeOutput(`\r\n[${event.error.code}] ${event.error.message}\r\n`);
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
    const terminal = new Terminal({
      allowProposedApi: false,
      cursorBlink: true,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: DEFAULT_TERMINAL_FONT_SIZE,
      lineHeight: 1.25,
      minimumContrastRatio: 4.5,
      // xterm 6 derives its custom vertical scrollbar width from this option.
      overviewRuler: { width: TERMINAL_SCROLLBAR_WIDTH },
      scrollback: TERMINAL_SCROLLBACK_LINES,
      theme: terminalTheme(),
    });
    const fit = new FitAddon();
    const serializer = new SerializeAddon();
    terminal.loadAddon(fit);
    terminal.loadAddon(serializer);
    terminal.open(host);
    terminalRef.current = terminal;
    fitRef.current = fit;
    const redrawHistory = new TerminalScreenHistory();
    let normalHistory: TerminalNormalHistory | undefined;
    let pixelWheelRemainder = 0;
    const serializeLine = (line: number) => serializer.serialize({
      range: { start: line, end: line },
      excludeModes: true,
    });
    const writeRaw = (data: string) => new Promise<void>((resolve) => terminal.write(data, resolve));
    const appendToNativeScrollback = async (
      lines: readonly string[],
      replace: boolean,
      viewportAnchor: number | null,
    ) => {
      if ((!replace && lines.length === 0) || terminal.buffer.active.type !== "normal") return;
      const liveState = serializer.serialize({ scrollback: 0, excludeAltBuffer: true });
      const sequence = nativeScrollbackSequence(lines, terminal.rows, liveState, replace);
      normalHistory?.suspend();
      try {
        await writeRaw(sequence);
        if (viewportAnchor !== null) {
          terminal.scrollToLine(Math.min(viewportAnchor, terminal.buffer.active.baseY));
        }
      } finally {
        normalHistory?.resumeAfterNativeAppend();
      }
    };
    let outputWriteTail = Promise.resolve();
    const enqueueOutput = (data: string) => {
      outputWriteTail = outputWriteTail.then(async () => {
        if (cancelled) return;
        const buffer = terminal.buffer.active;
        const viewportAnchor =
          buffer.type === "normal" && buffer.viewportY < buffer.baseY
            ? buffer.viewportY
            : null;
        await writeRaw(data);
        await new Promise<void>((resolve) => queueMicrotask(resolve));
        if (cancelled) return;
        const update = normalHistory?.takeNativeHistoryUpdate();
        if (update) {
          await appendToNativeScrollback(update.lines, update.replace, viewportAnchor);
        }
      });
    };
    terminalOutputWriterRef.current = enqueueOutput;
    const themeObserver = new MutationObserver(() => {
      terminal.options.theme = terminalTheme();
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    terminal.focus();

    const inputDisposable = terminal.onData((value) => {
      // onData also carries automatic terminal replies (for example CSI 6n).
      // A renderer querying cursor position must not dismiss history reading.
      if (isMultilinePaste(value)) {
        setPasteValue(value);
        setPasteOpen(true);
        return;
      }
      queueInput(value);
    });
    const bufferDisposable = terminal.buffer.onBufferChange(() => {
      pixelWheelRemainder = 0;
      normalHistory?.reset();
    });
    const terminalResizeDisposable = terminal.onResize(() => {
      normalHistory?.reset();
    });
    normalHistory = new TerminalNormalHistory(
      terminal,
      redrawHistory,
      serializeLine,
    );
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
          terminal.writeln(`\r\n无法启动终端：${errorMessage(error)}`);
        }
      }
    };
    let resizeDeferredByDrag = false;
    const scheduleResize = (delay = 60) => {
      if (!visibleRef.current || cancelled) return;
      if (isLayoutDragActive()) {
        resizeDeferredByDrag = true;
        return;
      }
      resizeDeferredByDrag = false;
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
    scheduleTerminalResizeRef.current = scheduleResize;
    const releaseDragEndListener = onLayoutDragEnd(() => {
      if (resizeDeferredByDrag) scheduleResize(0);
    });
    const resizeObserver = new ResizeObserver(() => scheduleResize());
    resizeObserver.observe(host);
    // React Strict Mode cleans up its probe before this frame. Waiting for the
    // real layout also gives both xterm and ConPTY the correct initial grid.
    const initialFitFrame = requestAnimationFrame(() => {
      if (cancelled) return;
      fit.fit();
      startPromise = (async () => {
        await waitForPaneRelease(pane.id);
        if (!cancelled) await start();
      })();
    });
    const onTerminalWheel = (event: WheelEvent) => {
      if (event.ctrlKey) {
        if (event.deltaY === 0) return true;
        pixelWheelRemainder = 0;
        event.preventDefault();
        event.stopPropagation();
        const current = terminal.options.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE;
        const next = Math.min(
          MAX_TERMINAL_FONT_SIZE,
          Math.max(MIN_TERMINAL_FONT_SIZE, current + (event.deltaY < 0 ? 1 : -1)),
        );
        if (next !== current) {
          terminal.options.fontSize = next;
          scheduleResize(24);
        }
        return false;
      }
      const buffer = terminal.buffer.active;
      const deltaState = {
        rows: terminal.rows,
        deltaY: event.deltaY,
        deltaMode: event.deltaMode,
        pixelLineHeight:
          (terminal.options.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE) *
          (terminal.options.lineHeight ?? 1),
      };
      const scrolledBack = buffer.viewportY < buffer.baseY;
      if (
        !shouldHandleTerminalHistoryWheel({
          bufferType: buffer.type,
          deltaY: event.deltaY,
          historyOpen: false,
          mouseTracking: terminal.modes.mouseTrackingMode !== "none",
          scrolledBack,
          shiftKey: event.shiftKey,
        })
      ) {
        pixelWheelRemainder = 0;
        return true;
      }
      const decision = terminalHistoryScrollLines(
        {
          bufferType: buffer.type,
          baseY: buffer.baseY,
          viewportY: buffer.viewportY,
          ...deltaState,
        },
        pixelWheelRemainder,
      );
      pixelWheelRemainder = decision.pixelRemainder;
      if (decision.lines === null) return true;
      event.preventDefault();
      event.stopPropagation();
      if (decision.lines !== 0) terminal.scrollLines(decision.lines);
      return false;
    };
    terminal.attachCustomWheelEventHandler(onTerminalWheel);

    return () => {
      cancelled = true;
      channel.onmessage = () => undefined;
      inputDisposable.dispose();
      bufferDisposable.dispose();
      terminalResizeDisposable.dispose();
      normalHistory?.dispose();
      themeObserver.disconnect();
      resizeObserver.disconnect();
      releaseDragEndListener();
      cancelAnimationFrame(initialFitFrame);
      if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
      if (resizeTimerRef.current !== null) window.clearTimeout(resizeTimerRef.current);
      const sessionId = sessionIdRef.current;
      sessionIdRef.current = null;
      onSessionReady(pane.id, null, null);
      if (pane.terminalAssetId) {
        // The pane id is also the backend owner while an SSH handshake is in
        // progress, before a session id exists for the normal close command.
        void commands.cancelTerminalConnectionTest(pane.id).catch(() => undefined);
      }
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
      if (terminalOutputWriterRef.current === enqueueOutput) terminalOutputWriterRef.current = null;
      if (scheduleTerminalResizeRef.current === scheduleResize) {
        scheduleTerminalResizeRef.current = null;
      }
      redrawHistory.clear();
      terminal.dispose();
      terminalRef.current = null;
      fitRef.current = null;
    };
    // Pane identity and shell are immutable; cwd updates must not recreate the PTY.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fontReady, pane.id, pane.shellKind, pane.terminalAssetId]);

  useEffect(() => {
    if (!visible) {
      terminalRef.current?.blur();
      return;
    }
    const frame = requestAnimationFrame(() => {
      scheduleTerminalResizeRef.current?.(0);
    });
    return () => cancelAnimationFrame(frame);
  }, [visible]);

  useEffect(() => {
    if (!active || !visible) return;
    const frame = requestAnimationFrame(() => {
      terminalRef.current?.focus();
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
      terminalRef.current?.focus();
      queueInput(result.value);
    } catch (error) {
      terminalRef.current?.writeln(`\r\n无法插入文件路径：${errorMessage(error)}`);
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
          terminalRef.current?.focus();
          queueInput(encodePaste(decision));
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
