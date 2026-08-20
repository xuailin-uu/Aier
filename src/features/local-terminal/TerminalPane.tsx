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
import { History, ScrollText } from "lucide-react";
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
  TerminalScreenHistory,
  terminalScreenLines,
  type TerminalScreenHistoryWindow,
} from "./terminal-screen-history";
import {
  shouldHandleTerminalHistoryWheel,
  terminalHistoryScrollLines,
  terminalWheelDeltaLines,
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

type TerminalHistoryView = TerminalScreenHistoryWindow & {
  fontSize: number;
  lineHeight: number;
};

type TerminalHistoryControls = {
  close: () => void;
  oldest: () => void;
  open: () => void;
  scroll: (lines: number) => void;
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
const VISIBLE_SCREEN_CAPTURE_INTERVAL_MS = 100;
const HIDDEN_SCREEN_CAPTURE_INTERVAL_MS = 1_000;
// Bound every pane independently: MAX_SESSIONS is 8 on the backend, so normal
// terminal history can retain at most 40,000 rendered lines application-wide.
const TERMINAL_SCROLLBACK_LINES = 5_000;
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
  const scheduleTerminalResizeRef = useRef<((delay?: number) => void) | null>(null);
  const screenHistoryOffsetRef = useRef<number | null>(null);
  const screenHistoryHostRef = useRef<HTMLDivElement>(null);
  const screenHistoryControlsRef = useRef<TerminalHistoryControls | null>(null);
  const terminalWheelHandlerRef = useRef<((event: WheelEvent) => boolean) | null>(null);
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
  const [status, setStatus] = useState<"starting" | "running" | "exited" | "failed">("starting");
  const [capabilities, setCapabilities] = useState(FALLBACK_CAPABILITIES);
  const [pasteValue, setPasteValue] = useState("");
  const [pasteOpen, setPasteOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [screenHistoryAvailable, setScreenHistoryAvailable] = useState(false);
  const [terminalHistoryView, setTerminalHistoryView] = useState<TerminalHistoryView | null>(null);
  const terminalHistoryVisible = terminalHistoryView !== null;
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
      const historyControls = screenHistoryControlsRef.current;
      if (historyControls) historyControls.close();
      else terminalRef.current?.focus();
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
      scrollback: TERMINAL_SCROLLBACK_LINES,
      theme: terminalTheme(),
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(host);
    terminalRef.current = terminal;
    fitRef.current = fit;
    const alternateHistory = new TerminalScreenHistory();
    let pixelWheelRemainder = 0;
    let lastScreenCaptureAt = Number.NEGATIVE_INFINITY;
    let confirmedScrollSinceParsed = false;
    let confirmedScrollSeen = false;
    let flowWarmupLineFeeds = 0;
    let screenCaptureTimer: number | null = null;
    let screenHistoryIsAvailable = false;
    const syncScreenHistoryAvailability = () => {
      const next = alternateHistory.hasScrollableHistory(terminal.rows);
      if (next === screenHistoryIsAvailable) return;
      screenHistoryIsAvailable = next;
      if (!cancelled) setScreenHistoryAvailable(next);
    };
    const closeTerminalHistory = () => {
      screenHistoryOffsetRef.current = null;
      if (!cancelled) setTerminalHistoryView(null);
    };
    const returnToLiveTerminal = () => {
      closeTerminalHistory();
      terminal.focus();
    };
    const focusCurrentSurface = () => {
      if (screenHistoryOffsetRef.current !== null) {
        screenHistoryHostRef.current?.focus({ preventScroll: true });
        return;
      }
      terminal.focus();
    };
    const clearTerminalHistory = () => {
      alternateHistory.clear();
      confirmedScrollSinceParsed = false;
      confirmedScrollSeen = false;
      flowWarmupLineFeeds = 0;
      screenHistoryIsAvailable = false;
      if (!cancelled) setScreenHistoryAvailable(false);
      closeTerminalHistory();
    };
    const captureAlternateScreen = () => {
      const buffer = terminal.buffer.active;
      if (buffer.type !== "alternate") return null;
      const now = window.performance.now();
      const captureInterval = visibleRef.current
        ? VISIBLE_SCREEN_CAPTURE_INTERVAL_MS
        : HIDDEN_SCREEN_CAPTURE_INTERVAL_MS;
      if (now - lastScreenCaptureAt < captureInterval) return null;
      lastScreenCaptureAt = now;
      const appendedLines = alternateHistory.capture(terminalScreenLines(buffer, terminal.rows));
      syncScreenHistoryAvailability();
      return appendedLines;
    };
    const recordConfirmedScroll = (appendedLines: number) => {
      confirmedScrollSinceParsed = true;
      if (appendedLines > 0) confirmedScrollSeen = true;
      syncScreenHistoryAvailability();
      const offset = screenHistoryOffsetRef.current;
      if (offset !== null && appendedLines > 0) {
        screenHistoryOffsetRef.current = offset + appendedLines;
      }
    };
    const renderTerminalHistory = (requestedOffset: number) => {
      if (!alternateHistory.hasScrollableHistory(terminal.rows)) {
        syncScreenHistoryAvailability();
        closeTerminalHistory();
        return false;
      }
      const view = alternateHistory.window(terminal.rows, requestedOffset);
      if (view.offset === 0) {
        closeTerminalHistory();
        return false;
      }
      screenHistoryOffsetRef.current = view.offset;
      if (!cancelled) {
        setTerminalHistoryView({
          ...view,
          fontSize: terminal.options.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE,
          lineHeight: terminal.options.lineHeight ?? 1,
        });
      }
      return true;
    };
    const scrollTerminalHistory = (lines: number) => {
      const appendedLines = captureAlternateScreen() ?? 0;
      const offset = screenHistoryOffsetRef.current;
      const anchoredOffset = (offset ?? 0) + (offset === null ? 0 : appendedLines);
      const requestedOffset = anchoredOffset - lines;
      const historyIsOpen = renderTerminalHistory(requestedOffset);
      if (!historyIsOpen && requestedOffset <= 0) {
        terminal.focus();
      }
      return historyIsOpen;
    };
    const historyControls: TerminalHistoryControls = {
      close: returnToLiveTerminal,
      oldest: () => {
        captureAlternateScreen();
        if (!renderTerminalHistory(Number.MAX_SAFE_INTEGER)) terminal.focus();
      },
      open: () => {
        captureAlternateScreen();
        if (!renderTerminalHistory(Math.max(1, terminal.rows - 1))) terminal.focus();
      },
      scroll: scrollTerminalHistory,
    };
    screenHistoryControlsRef.current = historyControls;
    const scheduleTrailingScreenCapture = () => {
      if (screenCaptureTimer !== null || cancelled) return;
      const captureInterval = visibleRef.current
        ? VISIBLE_SCREEN_CAPTURE_INTERVAL_MS
        : HIDDEN_SCREEN_CAPTURE_INTERVAL_MS;
      const delay = Math.max(0, captureInterval - (window.performance.now() - lastScreenCaptureAt));
      screenCaptureTimer = window.setTimeout(() => {
        screenCaptureTimer = null;
        if (cancelled || terminal.buffer.active.type !== "alternate") return;
        const appendedLines = captureAlternateScreen();
        if (appendedLines === null) {
          scheduleTrailingScreenCapture();
          return;
        }
        const offset = screenHistoryOffsetRef.current;
        if (offset !== null) renderTerminalHistory(offset + appendedLines);
      }, delay);
    };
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
      closeTerminalHistory();
      if (isMultilinePaste(value)) {
        setPasteValue(value);
        setPasteOpen(true);
        return;
      }
      queueInput(value);
    });
    const bufferDisposable = terminal.buffer.onBufferChange((buffer) => {
      pixelWheelRemainder = 0;
      clearTerminalHistory();
      if (buffer.type === "alternate") {
        alternateHistory.setScrollRegion(0, terminal.rows, terminal.rows);
        captureAlternateScreen();
      }
    });
    const terminalResizeDisposable = terminal.onResize(() => {
      clearTerminalHistory();
      if (terminal.buffer.active.type === "alternate") {
        alternateHistory.setScrollRegion(0, terminal.rows, terminal.rows);
        captureAlternateScreen();
      }
    });
    const lineFeedDisposable = terminal.onLineFeed(() => {
      if (
        terminal.buffer.active.type !== "alternate" ||
        confirmedScrollSeen ||
        flowWarmupLineFeeds >= terminal.rows
      ) {
        return;
      }
      flowWarmupLineFeeds += 1;
      alternateHistory.observeLineFeed(terminal.buffer.active, terminal.rows);
    });
    const scrollDisposable = terminal.onScroll(() => {
      if (terminal.buffer.active.type !== "alternate") return;
      const appendedLines = alternateHistory.captureConfirmedScroll(
        terminal.buffer.active,
        terminal.rows,
      );
      if (!alternateHistory.hasConfirmedScrollRegion) return;
      recordConfirmedScroll(appendedLines);
    });
    const csiParameter = (value: number | number[] | undefined, fallback: number) => {
      const parameter = Array.isArray(value) ? value[0] : value;
      return typeof parameter === "number" && parameter > 0 ? parameter : fallback;
    };
    const scrollRegionDisposable = terminal.parser.registerCsiHandler(
      { final: "r" },
      (parameters) => {
        if (terminal.buffer.active.type !== "alternate") return false;
        const top = csiParameter(parameters[0], 1);
        const bottom = Math.min(csiParameter(parameters[1], terminal.rows), terminal.rows);
        // Match xterm's DECSTBM validation: an invalid region leaves the
        // previously active margins unchanged.
        if (bottom > top) alternateHistory.setScrollRegion(top - 1, bottom, terminal.rows);
        return false;
      },
    );
    const explicitScrollDisposable = terminal.parser.registerCsiHandler(
      { final: "S" },
      (parameters) => {
        if (terminal.buffer.active.type !== "alternate") return false;
        // This runs before xterm applies CSI S, so the outgoing rows are still
        // available. Returning false preserves xterm's built-in handler.
        const appendedLines = alternateHistory.captureExplicitScroll(
          terminal.buffer.active,
          terminal.rows,
          csiParameter(parameters[0], 1),
        );
        recordConfirmedScroll(appendedLines);
        return false;
      },
    );
    const parsedDisposable = terminal.onWriteParsed(() => {
      if (terminal.buffer.active.type !== "alternate") return;
      if (confirmedScrollSinceParsed) {
        confirmedScrollSinceParsed = false;
        if (screenCaptureTimer !== null) {
          window.clearTimeout(screenCaptureTimer);
          screenCaptureTimer = null;
        }
        lastScreenCaptureAt = window.performance.now();
        alternateHistory.synchronize(
          terminalScreenLines(terminal.buffer.active, terminal.rows),
        );
        syncScreenHistoryAvailability();
        const offset = screenHistoryOffsetRef.current;
        if (offset !== null) renderTerminalHistory(offset);
        return;
      }
      const appendedLines = captureAlternateScreen();
      if (appendedLines === null) {
        scheduleTrailingScreenCapture();
        return;
      }
      const offset = screenHistoryOffsetRef.current;
      if (offset !== null) renderTerminalHistory(offset + appendedLines);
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
        focusCurrentSurface();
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
    scheduleTerminalResizeRef.current = scheduleResize;
    void document.fonts
      .load(`${DEFAULT_TERMINAL_FONT_SIZE}px "JetBrains Mono Variable"`)
      .then(() => {
        if (!cancelled) scheduleResize(0);
      });
    const resizeObserver = new ResizeObserver(() => scheduleResize());
    resizeObserver.observe(host);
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
      const historyWasOpen = screenHistoryOffsetRef.current !== null;
      const scrolledBack = buffer.viewportY < buffer.baseY;
      if (
        !shouldHandleTerminalHistoryWheel({
          bufferType: buffer.type,
          deltaY: event.deltaY,
          historyOpen: historyWasOpen,
          mouseTracking: terminal.modes.mouseTrackingMode !== "none",
          scrolledBack,
          shiftKey: event.shiftKey,
        })
      ) {
        return true;
      }
      if (buffer.type === "alternate") {
        const decision = terminalWheelDeltaLines(deltaState, pixelWheelRemainder);
        pixelWheelRemainder = decision.pixelRemainder;
        if (decision.lines === null) return true;
        if (!historyWasOpen && decision.lines >= 0) return true;
        if (decision.lines !== 0) {
          const historyIsOpen = scrollTerminalHistory(decision.lines);
          if (!historyWasOpen && !historyIsOpen) return true;
        }

        event.preventDefault();
        event.stopPropagation();
        return false;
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
    terminalWheelHandlerRef.current = onTerminalWheel;
    terminal.attachCustomWheelEventHandler(onTerminalWheel);

    return () => {
      cancelled = true;
      channel.onmessage = () => undefined;
      inputDisposable.dispose();
      bufferDisposable.dispose();
      terminalResizeDisposable.dispose();
      lineFeedDisposable.dispose();
      scrollDisposable.dispose();
      scrollRegionDisposable.dispose();
      explicitScrollDisposable.dispose();
      parsedDisposable.dispose();
      themeObserver.disconnect();
      resizeObserver.disconnect();
      cancelAnimationFrame(initialFitFrame);
      if (inputTimerRef.current !== null) window.clearTimeout(inputTimerRef.current);
      if (resizeTimerRef.current !== null) window.clearTimeout(resizeTimerRef.current);
      if (screenCaptureTimer !== null) window.clearTimeout(screenCaptureTimer);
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
      screenHistoryOffsetRef.current = null;
      if (terminalWheelHandlerRef.current === onTerminalWheel) {
        terminalWheelHandlerRef.current = null;
      }
      if (screenHistoryControlsRef.current === historyControls) {
        screenHistoryControlsRef.current = null;
      }
      if (scheduleTerminalResizeRef.current === scheduleResize) {
        scheduleTerminalResizeRef.current = null;
      }
      alternateHistory.clear();
      terminal.dispose();
      terminalRef.current = null;
      fitRef.current = null;
    };
    // Pane identity and shell are immutable; cwd updates must not recreate the PTY.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pane.id, pane.shellKind]);

  useEffect(() => {
    if (!terminalHistoryVisible) return;
    const historyHost = screenHistoryHostRef.current;
    if (!historyHost) return;
    const onHistoryWheel = (event: WheelEvent) => {
      const shouldContinue = terminalWheelHandlerRef.current?.(event);
      if (shouldContinue === false) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    historyHost.addEventListener("wheel", onHistoryWheel, { passive: false });
    historyHost.focus({ preventScroll: true });
    return () => historyHost.removeEventListener("wheel", onHistoryWheel);
  }, [terminalHistoryVisible]);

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
      if (terminalHistoryVisible) {
        screenHistoryHostRef.current?.focus({ preventScroll: true });
      } else {
        terminalRef.current?.focus();
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [active, terminalHistoryVisible, visible]);

  const statusClass = `terminal-pane__status terminal-pane__status--${status}`;
  const paneClasses = `terminal-pane${active ? " is-active" : ""}${visible ? "" : " is-hidden"}`;

  const onDrop = async (event: DragEvent) => {
    event.preventDefault();
    const entryRef = event.dataTransfer.getData("application/x-tools-entry-ref");
    const sessionId = sessionIdRef.current;
    if (!entryRef || !sessionId) return;
    try {
      const result = await commandData(commands.formatEntryForTerminal({ entryRef, sessionId }));
      const historyControls = screenHistoryControlsRef.current;
      if (historyControls) historyControls.close();
      else terminalRef.current?.focus();
      queueInput(result.value);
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
        {screenHistoryAvailable && (
          <button
            className="icon-button"
            type="button"
            title="查看只读屏幕捕获（Shift + 滚轮）"
            aria-label="查看只读屏幕捕获"
            aria-pressed={terminalHistoryVisible}
            onClick={() => screenHistoryControlsRef.current?.open()}
          >
            <ScrollText size={15} />
          </button>
        )}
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
      </header>
      <div className="terminal-pane__surface">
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
        {terminalHistoryView && (
          <div
            ref={screenHistoryHostRef}
            className="terminal-screen-history"
            role="region"
            aria-label="终端只读屏幕捕获"
            tabIndex={0}
            onKeyDown={(event) => {
              const controls = screenHistoryControlsRef.current;
              if (!controls) return;
              const page = Math.max(1, terminalHistoryView.lines.length - 1);
              let handled = true;
              switch (event.key) {
                case "Escape":
                case "End":
                  controls.close();
                  break;
                case "Home":
                  controls.oldest();
                  break;
                case "ArrowUp":
                  controls.scroll(-1);
                  break;
                case "ArrowDown":
                  controls.scroll(1);
                  break;
                case "PageUp":
                  controls.scroll(-page);
                  break;
                case "PageDown":
                  controls.scroll(page);
                  break;
                case " ":
                  controls.scroll(event.shiftKey ? -page : page);
                  break;
                default:
                  handled = false;
              }
              if (handled) {
                event.preventDefault();
                event.stopPropagation();
              }
            }}
          >
            <pre
              style={{
                fontSize: terminalHistoryView.fontSize,
                lineHeight: terminalHistoryView.lineHeight,
              }}
            >
              {terminalHistoryView.lines.join("\n")}
            </pre>
            <button
              className="terminal-screen-history__status"
              type="button"
              onClick={() => screenHistoryControlsRef.current?.close()}
            >
              屏幕捕获（尽力） · 距实时 {terminalHistoryView.offset} 行 · 返回实时
            </button>
          </div>
        )}
      </div>
      <PastePreviewDialog
        open={pasteOpen}
        value={pasteValue}
        shellKind={pane.shellKind}
        capabilities={capabilities}
        onOpenChange={setPasteOpen}
        onConfirm={(decision) => {
          setPasteOpen(false);
          const historyControls = screenHistoryControlsRef.current;
          if (historyControls) historyControls.close();
          else terminalRef.current?.focus();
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
