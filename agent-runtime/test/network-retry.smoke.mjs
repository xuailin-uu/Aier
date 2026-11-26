import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";
import { retryDelay } from "../dist/test-modules/network-retry.js";

test("F6 retry-after dates, exponential intervals and deadline", () => {
  assert.deepEqual([1, 2, 3, 4, 5, 6].map(n => retryDelay(n, null, 16000)), [500, 1000, 2000, 4000, 8000, null]);
  assert.equal(retryDelay(1, "30", 8000), null);
  assert.equal(retryDelay(1, new Date(3000).toUTCString(), 8000, 0), 3000);
});

test("F6 actual outgoing requests observe Retry-After and retain the original request", async t => {
  const times = [];
  const server = await provider((_request, n) => {
    times.push(performance.now());
    return n === 1 ? { status: 429, headers: { "retry-after": "3" }, data: "{}" } : sse("chatCompletions", { text: "恢复" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url));
  assert.equal(result.text, "恢复");
  assert.equal(times.length, 2);
  assert.ok(times[1] - times[0] >= 3000);
  assert.deepEqual(server.requests[0].body.messages, server.requests[1].body.messages);
  assert.deepEqual(result.frames.filter(f => f.type === "reconnecting").map(f => f.attempt), [1, 0]);
});

test("F6 long Retry-After does not dispatch and F4 cancellation releases a pending wait", async t => {
  for (const after of [300, 1]) {
    const server = await provider(() => ({ status: 429, headers: { "retry-after": String(after) }, data: "{}" }));
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url), { frame(event, { cancel }) {
      if (event.type === "reconnecting") cancel();
    } });
    assert.equal(server.requests.length, 1);
    assert.deepEqual(frames.filter(f => ["done", "error"].includes(f.type)).map(f => f.code), after === 300 ? ["ai.rate_limited"] : []);
    assert.equal(frames.some(f => f.type === "reconnecting"), after === 1);
  }
});

test("F4 cancel after dispatch of A leaves B and C unsent", async t => {
  const name = "mcp__fixture__update";
  const server = await provider(() => sse("chatCompletions", { calls: ["A", "B", "C"].map((id, value) => ({ id, name, args: { value } })) }));
  t.after(() => server.close());
  const submitted = [];
  const { frames } = await runSidecar(config(server.url, { mcpTools: [toolDef(name)] }), { frame(event, { cancel }) {
    if (event.type === "mcpRequest") { submitted.push(event.callId); cancel(); }
  } });
  assert.deepEqual(submitted, ["A"]);
  assert.ok(!frames.some(f => f.type === "done"));
});

test("F7 incomplete tool arguments and unregistered sending have zero dispatches", async t => {
  const name = "mcp__fixture__send";
  for (const partial of [true, false]) {
    const server = await provider(() => partial ? { data: 'data: ' + JSON.stringify({ id: "m", object: "chat.completion.chunk", choices: [{
      index: 0, delta: { role: "assistant", tool_calls: [{ index: 0, id: "s", type: "function", function: { name, arguments: '{"value":' } }] }, finish_reason: null,
    }] }) + '\n\n' } : sse("chatCompletions", { calls: [{ id: "s", name, args: { value: 1 } }] }));
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url, { mcpTools: partial ? [toolDef(name)] : [], messages: [{ role: "user", content: "只生成草稿" }] }));
    assert.equal(frames.at(-1).type, "error");
    assert.ok(!frames.some(f => ["tool", "mcpRequest", "done", "reconnecting"].includes(f.type)));
    assert.equal(server.requests.length, 1);
  }
});

test("F8 repeated reads without new evidence terminate with their receipts", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n < 6
    ? { calls: [{ id: "r" + n, name: "read_file", args: { file_path: "/work/a.txt" } }] } : { text: "unexpected" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type === "sandboxRequest") write({ sandboxResult: { id: event.id, output: JSON.stringify(event.arguments.operation === "download" ? { error: null, data: Buffer.from("unchanged").toString("base64") } : { output: "unchanged", exitCode: 0, truncated: false }), isError: false } });
  } });
  assert.equal(frames.at(-1).code, "ai.agent_no_new_evidence");
  assert.equal(server.requests.length, 3);
  assert.equal(frames.filter(f => f.type === "tool" && f.call.status === "completed").length, 3);
});

test("an interrupted command reports the network cause and is never executed twice", async t => {
  const server = await provider(() => sse("chatCompletions", { calls: [{ id: "cmd", name: "execute", args: { command: "fixture" } }] }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type === "sandboxRequest") write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "Could not resolve host", exitCode: 6, truncated: false,
      receipt: { exitCode: 6, stderr: "curl: (6) Could not resolve host: fixture" } }), isError: false } });
  } });
  assert.equal(frames.at(-1).code, "ai.agent_command_network_interrupted");
  assert.equal(frames.filter(f => f.type === "sandboxRequest").length, 1);
});

for (const persistent of [false, true]) test("read-only HTTPS probe retries the same call, persistent=" + persistent, async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n === 1
    ? { calls: [{ id: "url", name: "execute", args: { command: "/usr/bin/curl -q -fsS https://example.test/guide" } }] } : { text: "恢复" }));
  t.after(() => server.close());
  const ids = [];
  const { frames } = await runSidecar(config(server.url), { timeoutMs: 45000, frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    ids.push(event.callId);
    const retryableProbe = persistent || ids.length === 1;
    const receipt = { stdout: retryableProbe ? "" : "guide", stderr: "", exitCode: retryableProbe ? 6 : 0, retryableProbe };
    write({ sandboxResult: { id: event.id, isError: false, output: JSON.stringify({
      retryableProbe, receipt, output: receipt.stdout, exitCode: receipt.exitCode, truncated: false,
    }) } });
  } });
  assert.deepEqual(ids, Array(persistent ? 6 : 2).fill("url"));
  assert.equal(frames.at(-1).type, persistent ? "error" : "done");
  if (persistent) assert.equal(frames.at(-1).code, "ai.agent_probe_unreachable");
  assert.equal(frames.filter(f => f.type === "tool" && f.call.status === "running").length, 1);
});
