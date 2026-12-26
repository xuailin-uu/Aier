import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import test from "node:test";
import { bundled, config, provider, runSidecar, sse } from "./fixture.mjs";

test("a read-only project cannot jump directly to PowerShell on another drive", async t => {
  const cwd = "D:\\FixtureData";
  const args = {
    command: "Set-Content -LiteralPath 'D:\\FixtureData\\report.txt' -Value ready",
    runtime: "windows-powershell",
    cwd,
    description: "在 D 盘的 FixtureData 文件夹写入 report.txt。",
  };
  const server = await provider((_request, step) => sse("chatCompletions", step === 1
    ? { calls: [{ id: "write-report", name: "execute", args }] } : { text: "未写入文件。" }));
  t.after(() => server.close());
  let requests = 0;
  let steps = 0;
  const { frames } = await runSidecar(config(server.url, {
    project: { context: "Selected project at C:\\FixtureProject", writable: false, timezone: null, tempDirectory: tmpdir() },
    windowsShell: true,
    session: { thread: randomUUID(), task: randomUUID(), resume: false },
    messages: [{ role: "user", content: "把报告写到 D:\\FixtureData\\report.txt。" }],
  }), {
    command: [bundled[0], "--import", "data:text/javascript," + encodeURIComponent(
      'Object.defineProperty(process,"platform",{value:"win32"});'), ...bundled.slice(1)],
    frame(event, { write }) {
      if (event.type === "storage") {
        const value = event.request.op === "admit" ? ++steps : null;
        write({ storageResult: { id: event.id, value } });
      }
      if (event.type === "sandboxRequest") {
        requests++;
        assert.equal(event.name, "execute");
        assert.deepEqual(event.arguments, { operation: "runWindows", ...args });
        // The test broker acknowledges the request without executing the command.
        write({ sandboxResult: { id: event.id, isError: false,
          output: JSON.stringify({ output: "", exitCode: 0, truncated: false }) } });
      }
    },
  });
  assert.equal(frames.at(-1).type, "done", JSON.stringify(frames.slice(-4)));
  assert.equal(requests, 0);
  const first = server.requests[0].body;
  const names = first.tools.map(tool => tool.function.name);
  assert.ok(names.includes("execute"));
  assert.ok(!names.includes("write_file"));
  assert.match(first.messages[0].content, /The user's current request determines the target drive/);
});
