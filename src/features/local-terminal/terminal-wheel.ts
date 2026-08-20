export interface TerminalWheelState {
  bufferType: "normal" | "alternate";
  baseY: number;
  viewportY: number;
  rows: number;
  deltaY: number;
  deltaMode: number;
  pixelLineHeight: number;
}

export interface TerminalWheelDeltaState {
  rows: number;
  deltaY: number;
  deltaMode: number;
  pixelLineHeight: number;
}

export interface TerminalWheelDecision {
  lines: number | null;
  pixelRemainder: number;
}

export interface TerminalHistoryWheelIntent {
  bufferType: "normal" | "alternate";
  deltaY: number;
  historyOpen: boolean;
  mouseTracking: boolean;
  scrolledBack: boolean;
  shiftKey: boolean;
}

export function shouldHandleTerminalHistoryWheel(state: TerminalHistoryWheelIntent): boolean {
  if (state.deltaY === 0) return false;
  if (state.bufferType === "alternate") {
    return state.historyOpen || (state.shiftKey && state.deltaY < 0);
  }
  return !state.mouseTracking || state.scrolledBack || state.shiftKey;
}

export function terminalHistoryScrollLines(
  state: TerminalWheelState,
  previousPixelRemainder = 0,
): TerminalWheelDecision {
  const scrolledBack = state.viewportY < state.baseY;
  if (
    state.bufferType !== "normal" ||
    state.baseY === 0 ||
    (state.deltaY > 0 && !scrolledBack)
  ) {
    return { lines: null, pixelRemainder: 0 };
  }

  return terminalWheelDeltaLines(state, previousPixelRemainder);
}

export function terminalWheelDeltaLines(
  state: TerminalWheelDeltaState,
  previousPixelRemainder = 0,
): TerminalWheelDecision {
  if (state.deltaY === 0) {
    return { lines: null, pixelRemainder: 0 };
  }

  if (state.deltaMode === 0) {
    const lineHeight = Number.isFinite(state.pixelLineHeight)
      ? Math.max(1, state.pixelLineHeight)
      : 1;
    const trackpadScale = Math.abs(state.deltaY) < 50 ? 0.3 : 1;
    const rawLines = (state.deltaY / lineHeight) * trackpadScale;
    const directionChanged =
      previousPixelRemainder !== 0 && Math.sign(previousPixelRemainder) !== Math.sign(rawLines);
    const accumulated = (directionChanged ? 0 : previousPixelRemainder) + rawLines;
    const lines = Math.trunc(accumulated);
    const boundedLines = lines === 0 ? 0 : Math.sign(lines) * Math.min(state.rows, Math.abs(lines));
    return {
      lines: boundedLines,
      pixelRemainder: accumulated - lines,
    };
  }

  const rawLines = state.deltaMode === 2 ? state.deltaY * state.rows : state.deltaY;
  return {
    lines:
      Math.sign(rawLines) * Math.max(1, Math.min(state.rows, Math.round(Math.abs(rawLines)))),
    pixelRemainder: 0,
  };
}
