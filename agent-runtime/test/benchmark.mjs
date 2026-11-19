// Explicit Windows benchmark. A separately prepared, locked Python onedir build is the comparison subject.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createHash } from "node:crypto";
import { readFile, readdir, stat } from "node:fs/promises";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { bundled, config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

if (process.platform !== "win32" || !path.isAbsolute(process.argv[2] ?? "")) throw Error("Windows onedir Python baseline required");
const python = [process.argv[2]];
const release = process.argv[3] ?? path.dirname(bundled[0]);
if (!path.isAbsolute(release)) throw Error("Absolute TypeScript resource directory required");
const ts = [path.join(release, "node.exe"), ...bundled.slice(1,-1), path.join(release, "runtime.mjs")];
const kinds = ["plain", "clock", "two-mcp", "large-result", "concurrent-pair", "cancel-paused", "cancel-pending"];
const script = fileURLToPath(new URL("sample-process.ps1", import.meta.url));
async function monitor() {
  const process = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script],
    { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] });
  const lines = createInterface({ input: process.stdout })[Symbol.asyncIterator]();
  const closed = once(process, "close");
  assert.equal((await lines.next()).value, "ready");
  return { start(pid) { process.stdin.write(pid + "\n"); },
    async result() { return JSON.parse((await lines.next()).value); },
    async close() { process.stdin.end(); await closed; } };
}
async function measure(command, scenario, observer) {
  const mcp = ["mcp__one__read","mcp__two__read"];
  const resultValue = scenario === "large-result" ? "x".repeat(128 * 1024) : "returned-value";
  const server = await provider((_r, n) => {
    let calls = [];
    if (n === 1 && scenario === "clock") calls = [{ id: "clock-id", name: "current_datetime", args: { timezone: "UTC" } }];
    if (n === 1 && ["two-mcp","large-result","cancel-pending"].includes(scenario)) {
      calls = (scenario === "two-mcp" ? mcp : mcp.slice(0,1)).map((name, i) => ({ id: "call-" + i, name, args: { value: i } }));
    }
    return sse("chatCompletions", calls.length ? { calls } : { text: "固定回复🕰️" });
  });
  let cancelAt;
  let observed;
  const durations = new Map();
  const options = { contextLimit: 16000, mcpTools: ["two-mcp","large-result","cancel-pending"].includes(scenario) ? mcp.map(toolDef) : [] };
  try {
    const { text, timings, frames, pid } = await runSidecar(config(server.url, options), {
      command, initial: scenario === "cancel-paused" ? [{ paused: true }] : [],
      onSpawn(pid) { observer.start(pid); observed = observer.result(); observed.catch(() => {}); },
      frame(f, {write,cancel}) {
        if (f.type === "tool" && f.call.status === "running") durations.set(f.call.id, performance.now());
        else if (f.type === "tool") durations.set(f.call.id, performance.now() - durations.get(f.call.id));
        if (f.type === "mcpRequest") {
          if (scenario === "cancel-pending") { cancelAt = performance.now(); cancel(); }
          else write({ mcpResult: { id: f.id, output: resultValue, isError: false } });
        }
        if (f.type === "state" && f.paused) { cancelAt = performance.now(); cancel(); }
      } });
    const observedExit = performance.now();
    const resources = await observed;
    assert.equal(resources.pid, pid); assert.ok(resources.exited);
    if (cancelAt !== undefined) {
      assert.equal(server.requests.length, scenario === "cancel-paused" ? 0 : 1);
      assert.ok(!frames.some(f => f.type === "done"));
    }
    else {
      assert.equal(text, "固定回复🕰️"); assert.equal(frames.at(-1).type, "done");
      assert.equal(server.requests.length, ["plain","concurrent-pair"].includes(scenario) ? 1 : 2);
      if (scenario === "two-mcp") assert.equal(durations.size,2);
    }
    return { ...timings, resources, toolMs: cancelAt === undefined ? [...durations.values()] : [], modelCalls: server.requests.length,
      toolCalls: durations.size, inputTokens: frames.at(-1)?.input_tokens, outputTokens: frames.at(-1)?.output_tokens,
      replyBytes: Buffer.byteLength(text), cancelToExitMs: cancelAt === undefined ? undefined : observedExit - cancelAt };
  } finally { await server.close(); await observed; }
}
async function treeSize(dir) {
  let bytes = 0;
  for (const file of await readdir(dir, { withFileTypes: true })) {
    const p = path.join(dir, file.name); bytes += file.isDirectory() ? await treeSize(p) : (await stat(p)).size;
  }
  return bytes;
}
const windows = await Promise.all([monitor(), monitor()]);
try {
  const fingerprints = {};
  for (const file of [python[0],ts[0],ts.at(-1)]) fingerprints[path.basename(file)] = createHash("sha256").update(await readFile(file)).digest("hex");
  console.log(JSON.stringify({ metadata: { fingerprints, bytes: { python: await treeSize(path.dirname(python[0])), ts: await treeSize(release) },
    platform: process.platform, arch: process.arch, monitorPeriodMs: 25 } }));
  for (const scenario of kinds) {
    for (let round = 0; round < 3; round++) {
      for (const engine of round % 2 ? ["ts","python"] : ["python","ts"]) {
        const count = scenario === "concurrent-pair" ? 2 : 1;
        const joined = await Promise.allSettled(windows.slice(0,count).map(observer =>
          measure(engine === "ts" ? ts : python, scenario, observer)));
        for (const result of joined) {
          console.log(JSON.stringify({ scenario, round: round+1, engine, ...(result.status === "fulfilled" ?
            { sample: result.value } : { failure: String(result.reason) }) }));
          if (result.status === "rejected") process.exitCode = 1;
        }
      }
    }
  }
} finally { await Promise.all(windows.map(observer => observer.close())); }
