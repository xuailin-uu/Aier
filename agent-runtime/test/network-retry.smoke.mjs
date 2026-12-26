import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";
import { retryDelay } from "../dist/test-modules/network-retry.js";

test("F6 retry-after dates, exponential intervals and deadline", () => {
  assert.deepEqual([1, 2, 3, 4].map(n => retryDelay(n, null, 16000)), [500, 1000, 2000, null]);
  assert.equal(retryDelay(5, null, 16000, 0, 5), 8000);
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

test("Messages retries a 529 reply before streaming with the same request", async t => {
  const server = await provider((_request, attempt) => attempt === 1
    ? { status: 529, data: JSON.stringify({ type: "error", error: { type: "overloaded_error", message: "fixture" } }) }
    : sse("anthropicMessages", { text: "已恢复" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format: "anthropicMessages" }));
  assert.equal(result.text, "已恢复");
  assert.equal(server.requests.length, 2);
  assert.deepEqual(server.requests[0].body, server.requests[1].body);
  assert.deepEqual(result.frames.filter(frame => frame.type === "reconnecting").map(frame => frame.attempt), [1, 0]);
});

test("F6 long Retry-After does not dispatch and F4 cancellation releases a pending wait", async t => {
  for (const after of [7201, 1]) {
    const server = await provider(() => ({ status: 429, headers: { "retry-after": String(after) }, data: "{}" }));
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url), { frame(event, { cancel }) {
      if (event.type === "reconnecting") cancel();
    } });
    assert.equal(server.requests.length, 1);
    assert.deepEqual(frames.filter(f => ["done", "error"].includes(f.type)).map(f => f.code), after === 7201 ? ["ai.rate_limited"] : []);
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
    const { frames } = await runSidecar(config(server.url, { mcpTools: partial ? [toolDef(name)] : [], runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 }, messages: [{ role: "user", content: "只生成草稿" }] }));
    assert.equal(frames.at(-1).type, "error");
    assert.ok(!frames.some(f => ["tool", "mcpRequest", "done"].includes(f.type)));
    assert.deepEqual(frames.filter(f => f.type === "reconnecting").map(f => f.attempt), partial ? [1, 0] : []);
    assert.equal(server.requests.length, partial ? 2 : 14);
    if (!partial) assert.equal(server.requests.at(-1).body.tools?.length ?? 0, 0);
  }
});

test("F8 repeated reads without new evidence allow a verified final report", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n < 5
    ? { calls: [{ id: "r" + n, name: "read_file", args: { file_path: "/work/a.txt" } }] } : { text: "Verified the available evidence." }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, { runtimeParameters: { STALLED_READ_ROUNDS: 3 } }), { frame(event, { write }) {
    if (event.type === "sandboxRequest") write({ sandboxResult: { id: event.id, output: JSON.stringify(event.arguments.operation === "download" ? { error: null, data: Buffer.from("unchanged").toString("base64") } : { output: "unchanged", exitCode: 0, truncated: false }), isError: false } });
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(server.requests.length, 5);
  assert.match(JSON.stringify(server.requests[3].body.messages), /produced no new evidence/);
  assert.equal(frames.filter(f => f.type === "tool" && f.call.status === "completed").length, 4);
});

test("an interrupted command resumes from a read without dispatching the command again", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n <= 2
    ? { calls: [{ id: "cmd-" + n, name: "execute", args: { command: "fixture" } }] }
    : n === 3 ? { calls: [{ id: "check", name: "read_file", args: { file_path: "/work/check.txt" } }] }
    : { text: "Verified the existing file." }));
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    const output = event.name === "execute" ? { output: "Could not resolve host", exitCode: 6, truncated: false,
      receipt: { exitCode: 6, stderr: "curl: (6) Could not resolve host: fixture" } }
            : event.arguments.operation === "download"
        ? { error: null, data: Buffer.from("still present").toString("base64") }
        : { output: "still present", exitCode: 0, truncated: false };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(output), isError: false } });
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(text, "Verified the existing file.");
  assert.deepEqual(frames.filter(f => f.type === "sandboxRequest").map(f => f.name), ["execute", "read_file"]);
  assert.match(JSON.stringify(server.requests[1].body.messages.at(-1)), /ai.agent_command_network_interrupted/);
  assert.match(JSON.stringify(server.requests[2].body.messages.at(-1)), /ai.agent_operation_uncertain/);
  assert.match(JSON.stringify(server.requests[3].body.messages.at(-1)), /still present/);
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
  assert.equal(frames.at(-1).type, "done");
  if (persistent) assert.match(JSON.stringify(server.requests.at(-1).body.messages.at(-1)), /ai.agent_probe_unreachable/);
  assert.equal(frames.filter(f => f.type === "tool" && f.call.status === "running").length, 1);
});

test("runtime preferences change the next request timeout and retry policy", async t => {
  const server = await provider(async (_, n) => {
    if (n === 1) return { status: 503, data: "{}" };
    await new Promise(resolve => setTimeout(resolve, 1500));
    return sse("chatCompletions", { text: "on time" });
  });
  t.after(() => server.close());
  const noRetry = await runSidecar(config(server.url, { runtimeParameters: { MODEL_RETRIES: 0 } }));
  assert.equal(server.requests.length, 1);
  assert.equal(noRetry.frames.at(-1).type, "error");
  const limited = await runSidecar(config(server.url, { runtimeParameters: { MODEL_TIMEOUT_S: 1 } }));
  assert.equal(limited.frames.at(-1).code, "ai.agent_model_timeout");
  const next = await runSidecar(config(server.url, { runtimeParameters: { MODEL_TIMEOUT_S: 4 } }));
  assert.equal(next.text, "on time");
  assert.equal(server.requests.length, 3);
});
