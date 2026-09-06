import { performance } from "node:perf_hooks";
import headless from "@xterm/headless";

const { Terminal } = headless;

const SESSION_COUNT = 8;
const SCROLLBACK_LINES = 5_000;
const VIEWPORT_ROWS = 30;
const TOTAL_LINES = SCROLLBACK_LINES + VIEWPORT_ROWS;

if (typeof global.gc !== "function") {
  throw new Error("run with node --expose-gc");
}

global.gc();
const baselineHeap = process.memoryUsage().heapUsed;
let terminals = Array.from(
  { length: SESSION_COUNT },
  () =>
    new Terminal({
      cols: 120,
      rows: VIEWPORT_ROWS,
      scrollback: SCROLLBACK_LINES,
    }),
);
let payload = Array.from(
  { length: TOTAL_LINES },
  (_, index) => `${String(index).padStart(5, "0")} ${"x".repeat(92)}`,
).join("\r\n");
const payloadBytes = Buffer.byteLength(payload);
const startedAt = performance.now();

for (const terminal of terminals) {
  await new Promise((resolve) => terminal.write(payload, resolve));
}
global.gc();
const writeMs = performance.now() - startedAt;
const retainedHeap = process.memoryUsage().heapUsed - baselineHeap;
const bufferedLines = terminals.map((terminal) => terminal.buffer.active.length);
if (bufferedLines.some((lines) => lines !== TOTAL_LINES)) {
  for (const terminal of terminals) terminal.dispose();
  throw new Error(`expected ${TOTAL_LINES} buffered lines per session, received ${bufferedLines}`);
}

for (const terminal of terminals) terminal.dispose();
terminals = [];
payload = "";
global.gc();
const heapAfterDispose = process.memoryUsage().heapUsed - baselineHeap;
console.log(
  JSON.stringify({
    sessionCount: SESSION_COUNT,
    scrollbackLinesPerSession: SCROLLBACK_LINES,
    totalBufferedLines: bufferedLines.reduce((sum, lines) => sum + lines, 0),
    payloadBytesPerSession: payloadBytes,
    writeMs: Number(writeMs.toFixed(1)),
    retainedHeapMiB: Number((retainedHeap / 1024 / 1024).toFixed(2)),
    heapAfterDisposeMiB: Number((heapAfterDispose / 1024 / 1024).toFixed(2)),
  }),
);
