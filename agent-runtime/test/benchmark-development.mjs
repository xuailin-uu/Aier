import assert from "node:assert/strict";
import path from "node:path";
import { config, runSidecar } from "./fixture.mjs";

const [distribution, source, windowsRuntime] = process.argv.slice(2);
if (process.platform !== "win32" || !distribution || !source?.startsWith("/") || !path.isAbsolute(windowsRuntime ?? "")) {
  throw Error("Expected Windows, WSL distribution, Linux repository path, and prepared Windows runtime directory");
}
const prefix = source + "/agent-runtime/";
const commands = {
  python: [path.join(process.env.SystemRoot, "System32/wsl.exe"), "-d", distribution, "--exec",
    prefix + ".venv/bin/python", "-I", "-u", prefix + "runtime.py", "--wsl-bridge"],
  ts: [path.join(windowsRuntime, "node.exe"), "--max-old-space-size=224", "--v8-pool-size=2", path.join(windowsRuntime, "runtime.mjs")],
};
for (let round = 1; round <= 3; round++) {
  for (const engine of round === 2 ? ["ts", "python"] : ["python", "ts"]) {
    const start = performance.now();
    let paused;
    const result = await runSidecar(config("http://127.0.0.1:9/fixture"), {
      command: commands[engine], initial: [{paused:true}],
      frame(f, {cancel}) { if (f.type === "state" && f.paused) { paused = performance.now(); cancel(); } },
    });
    assert.ok(paused && !result.frames.some(f => f.type === "done" || f.stage === "model"));
    console.log(JSON.stringify({engine, round, pid:result.pid, pausedMs:paused-start,
      cancelToExitMs:performance.now()-paused, ...result.timings}));
  }
}
