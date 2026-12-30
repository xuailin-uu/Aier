import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const page = { action: "check", port: 8392, command: "python3 app.py", path: "/board",
  steps: [{ action: "fill", selector: "#name", value: "纪南" }, { action: "click", selector: "button" },
    { action: "expectText", selector: "li", value: "纪南" },
    { action: "reload" }, { action: "expectText", selector: "li", value: "纪南" },
    { action: "restart" }, { action: "expectText", selector: "li", value: "纪南" }] };

async function run(t, input, reply, writable = true) {
  const server = await provider((_, n) => sse("chatCompletions", n === 1
    ? { calls: [{ name: "project", id: "describe", args: { op: "describe", target: "preview" } }] }
    : n === 2 ? { calls: [{ name: "project", id: "browser", args: { op: "call", target: "preview", input } }] }
    : { text: "记录了检查结果。" }));
  t.after(() => server.close());
  const requests = [], counts = { model: 0, tool: 0 };
  const result = await runSidecar(config(server.url, {
    toolProtocol: undefined, project: { context: "project", timezone: "UTC", writable, tempDirectory: "/tmp" },
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    } else if (event.type === "sandboxRequest") {
      requests.push(event.arguments);
      write({ sandboxResult: { id: event.id, output: JSON.stringify(reply), isError: false } });
    }
  } });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
  assert.match(JSON.stringify(server.requests[1].body.messages), /expectText/);
  return { requests, result, next: JSON.stringify(server.requests[2].body.messages) };
}

test("preview check forwards only a scoped service and ordered page actions", async t => {
  const { requests, next } = await run(t, page, { status: "passed", verified: true, screenshot: "/work/browser-test.png" });
  const { action, ...params } = page;
  assert.deepEqual(requests, [{ operation: action, ...params }]);
  assert.match(next, /browser-test\.png/);
});

test("restart without a service command never reaches the host", async t => {
  const { requests } = await run(t, { action: "check", port: page.port, steps: [{ action: "restart" }] }, {});
  assert.deepEqual(requests, []);
});

test("an unavailable browser stays failed even when its diagnostic was reused", async t => {
  const { result, next } = await run(t, { action: "check", port: 8188 },
    { status: "environment_unavailable", verified: false, executed: false, reused: true }, false);
  assert.match(next, /environment_unavailable/);
  assert.ok(result.frames.some(e => e.type === "tool" && e.call.name === "web_preview" && e.call.status === "failed"));
});

test("neither a foreign URL nor a read-only custom service reaches the host", async t => {
  for (const [input, writable] of [[{ ...page, path: "//outside" }, true], [page, false]]) {
    assert.deepEqual((await run(t, input, {}, writable)).requests, []);
  }
});

test("an authorized independent reviewer can check one isolated copy but has no publishing tools", async t => {
  for (const enabled of [true, false]) {
    const server = await provider((_, n) => sse("chatCompletions", n === 1 && enabled
      ? { calls: [{ name: "web_preview", id: "check", args: page }] }
      : { text: "检查结果。" }));
    t.after(() => server.close());
    const requests = [], counts = { model: 0, tool: 0 };
    const result = await runSidecar(config(server.url, {
      toolProtocol: undefined, teamRead: true, teamPageReview: enabled, planModePrompt: "核对网页。",
      project: { context: "project", timezone: "UTC", writable: true, tempDirectory: "/tmp" },
      session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    }), { frame(event, { write }) {
      if (event.type === "storage") {
        write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
      } else if (event.type === "sandboxRequest") {
        requests.push(event.arguments);
        write({ sandboxResult: { id: event.id, output: JSON.stringify({
          status: "passed", verified: true, reviewBasis: "review", screenshot: "/work/test.png",
        }), isError: false } });
      }
    } });
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
    const tools = server.requests[0].body.tools.map(tool => tool.function);
    assert.deepEqual(tools.map(tool => tool.name).sort(), [
      "ask_user_question", "glob", "grep", "ls", "read_evidence", "read_file", ...(enabled ? ["web_preview"] : []),
    ]);
    const { action, ...params } = page;
    assert.deepEqual(requests, enabled ? [{ operation: action, ...params }] : []);
    if (enabled) {
      const call = result.frames.find(e => e.type === "tool" && e.call.status === "completed" && e.call.name === "web_preview")?.call;
      assert.equal(JSON.parse(call.arguments).action, "check");
      assert.equal(JSON.parse(call.output).reviewBasis, "review");
      assert.doesNotMatch(JSON.stringify(tools.find(tool => tool.name === "web_preview").parameters.properties.action), /open|stop/);
    }
  }
});
