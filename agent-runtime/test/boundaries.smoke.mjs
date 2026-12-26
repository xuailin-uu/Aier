import assert from "node:assert/strict";
import test from "node:test";
import { TOOL_ARGUMENT_LIMIT } from "../dist/test-modules/protocol.js";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const mcp = "mcp__fixture__probe";
const clock = (id, timezone) => ({ id, name: "current_datetime", args: timezone ? { timezone } : {} });
const ask = (id, value) => ({ id, name: mcp, args: { value } });
async function fixture(t, respond) {
  const server = await provider(respond);
  t.after(() => server.close());
  return server;
}
const steps = frames => frames.filter(f => f.type === "tool").map(f => f.call);
const errorIn = frames => frames.find(f => f.type === "error")?.code;

test("an interrupted stream preserves a partial reply when retries are disabled", async t => {
  const server = await fixture(t, () => ({
    data: sse("chatCompletions", {text: "部分"}).data.split("\n\n")[0] + "\n\n",
  }));
  const { frames, text } = await runSidecar(config(server.url, { runtimeParameters: { MODEL_RETRIES: 0 } }));
  assert.equal(text, "部分");
  assert.equal(server.requests.length, 1);
  assert.ok(!frames.some(f => f.type === "textSnapshot"));
  assert.equal(errorIn(frames), "ai.agent_missing_end");
  assert.ok(!frames.some(f => f.type === "done"));
});
test("an Anthropic-compatible text stop without usage completes once", async t => {
  const format = "anthropicMessages";
  const server = await fixture(t, () => ({
    data: sse(format, { text: "完整的回复" }).data.replace(',"usage":{"output_tokens":3}', ""),
  }));
  const result = await runSidecar(config(server.url, { format, model: "gemini-fixture" }));
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(server.requests.length, 1);
  assert.equal(result.text, "完整的回复");
  assert.ok(!result.frames.some(f => f.type === "textSnapshot"));
});

for (const [format, marker] of [["anthropicMessages", "event: message_stop"], ["responses", "event: response.completed"]]) {
  test(format + " resumes a draft after an EOF before the terminal event", async t => {
    const server = await fixture(t, (_request, n) => {
      const response = sse(format, { text: n === 1 ? "保留原文" : "保留原文并续写。" });
      assert.ok(response.data.includes(marker));
      return n === 1 ? { data: response.data.split(marker)[0] } : response;
    });
    const result = await runSidecar(config(server.url, { format, runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(result.frames.at(-1).type, "done");
    assert.equal(server.requests.length, 2);
    assert.equal(result.text, "保留原文并续写。");
    assert.deepEqual(result.frames.filter(frame => frame.type === "reconnecting").map(frame => frame.attempt), [1, 0]);
  });
}

for (const recovers of [false, true]) test("an unclassified stream error continues only the Anthropic draft, recovers=" + recovers, async t => {
  const format = "anthropicMessages";
  const server = await fixture(t, (_, n) => n === 2 && recovers ? sse(format, { text: "保留原文并续写。" }) : ({
    data: sse(format, { text: "保留原文" }).data.split("event: message_delta")[0]
      + 'event: error\ndata: {"type":"error","error":{"type":"unknown"}}\n\n',
  }));
  const result = await runSidecar(config(server.url, { format, runtimeParameters: { RETRY_BASE_MS: 100 } }));
  assert.equal(result.frames.at(-1).type, recovers ? "done" : "error");
  assert.equal(server.requests.length, recovers ? 2 : 4);
  for (const { body } of server.requests.slice(1)) {
    assert.ok(!body.tools?.length);
    assert.ok(body.messages.some(m => m.role === "assistant" && JSON.stringify(m.content).includes("保留原文")));
  }
  assert.equal(result.text, recovers ? "保留原文并续写。" : "保留原文");
});

test("image rejection returns a specific safe error without replay", async t => {
  const server = await fixture(t, () => ({ status: 400, data: JSON.stringify({ type: "error", error: {
    type: "invalid_request_error", message: "messages.6.content.1.image.source.base64: image exceeds 10 MB maximum: 10913716 bytes > 10485760 bytes",
  } }) }));
  const result = await runSidecar(config(server.url, { format: "anthropicMessages" }));
  assert.equal(errorIn(result.frames), "ai.image_payload_too_large");
  assert.equal(server.requests.length, 1);
});

test("visible output survives a delta above the former 2 MiB limit", async t => {
  const server = await fixture(t, () => sse("chatCompletions", {text: "x".repeat(2 * 1024 * 1024 + 1)}));
  const { frames, text } = await runSidecar(config(server.url));
  assert.equal(frames.at(-1).type, "done");
  assert.equal(text.length, 2 * 1024 * 1024 + 1);
});

for (const format of ["chatCompletions", "responses", "anthropicMessages"]) test(format + " partial result and truncation", async t => {
  const server = await fixture(t, () => sse(format, { text: "部分", truncated: true }));
  const result = await runSidecar(config(server.url, { format }));
  assert.equal(result.text, "部分");
  assert.equal(errorIn(result.frames), "ai.agent_output_limit");
  assert.ok(!result.frames.some(f => f.type === "done"));
});
for (const format of ["chatCompletions", "responses", "anthropicMessages"]) {
  test(format + " continues only from a verified text boundary", async t => {
    const server = await fixture(t, (_request, n) => sse(format, n === 1
      ? { text: "已验证的正文。\n代码", truncated: true } : { text: "代码如下。" }));
    const result = await runSidecar(config(server.url, { format }));
    assert.equal(result.text, "已验证的正文。\n代码如下。");
    assert.equal(result.frames.at(-1).type, "done");
    assert.ok(result.frames.some(frame => frame.type === "textSnapshot" && frame.text === "已验证的正文。\n代码如下。"));
    assert.equal(server.requests.length, 2);
  });
}
for (const [status, expected] of [[401, "authentication_failed"], [403, "authentication_failed"], [429, "rate_limited"],
  [500, "provider_unavailable"], [400, "request_rejected"]]) test("HTTP " + status + " is sanitized and uses its retry policy", async t => {
  const server = await fixture(t, () => ({ status, data: JSON.stringify({ error: { message: "provider-secret-marker" } }) }));
  const { frames } = await runSidecar(config(server.url));
  assert.equal(errorIn(frames), "ai." + expected);
  const retry = status === 429 || status === 500;
  assert.equal(server.requests.length, retry ? 4 : 1);
  assert.deepEqual(frames.filter(f => f.type === "reconnecting").map(f => f.attempt), retry ? [1,2,3,0] : []);
  assert.equal(frames.filter(f => f.type === "error" || f.type === "done").length, 1);
  assert.ok(frames.some(f => f.type === "diagnostic" && f.http_status === status && f.outcome === "failed"));
  assert.doesNotMatch(JSON.stringify(frames), /test-secret|provider-secret-marker/);
});
test("redirect cannot forward test credentials", async t => {
  const target = await fixture(t, () => sse("chatCompletions", { text: "unexpected" }));
  const server = await fixture(t, () => ({ status: 307, data: "{}", headers: { location: target.url } }));
  const { frames } = await runSidecar(config(server.url));
  assert.ok(errorIn(frames));
  assert.equal(target.requests.length, 0);
  assert.equal(server.requests.length, 1);
});
test("empty response is a distinct failure", async t => {
  const server = await fixture(t, () => sse("chatCompletions"));
  assert.equal(errorIn((await runSidecar(config(server.url))).frames), "ai.agent_empty_response");
});
for (const name of ["task", "delete", "mcp__unselected", "mcp__task_bash", "mcp__task_writeback", "mcp__project_write_file"]) test("deny " + name, async t => {
  const server = await fixture(t, () => sse("chatCompletions", { calls: [{ id: "denied", name, args: {} }] }));
  const { frames } = await runSidecar(config(server.url));
  assert.equal(errorIn(frames), "ai.agent_tool_not_allowed");
  const leaf = frames.find(frame => frame.stage === "model" && frame.outcome === "failed");
  assert.deepEqual([leaf.input_tokens, leaf.output_tokens], [12, 3]);
  assert.ok(!frames.some(f => f.type === "mcpRequest" || f.type === "tool"));
});
test("time zones and serial calls in a single model step", async t => {
  const zones = [undefined, "UTC", "America/New_York", "Invalid/Timezone"];
  const server = await fixture(t, (_r, n) => sse("chatCompletions", n === 1 ?
    { calls: zones.map((z, i) => clock("clock-" + i, z)) } : { text: "完毕" }));
  const systemZone = "America/Los_Angeles";
  const { frames } = await runSidecar(config(server.url), { environment: { ...process.env, TZ: systemZone } });
  assert.equal(frames.at(-1).type, "done");
  const calls = steps(frames);
  assert.deepEqual(calls.map(c => c.status), zones.flatMap(() => ["running", "completed"]));
  for (let i = 0; i < zones.length; i++) {
    const v = JSON.parse(calls[i * 2 + 1].output);
    if (i === 3) assert.equal(v.error, "invalid_timezone");
    else {
      assert.equal(v.timezone, zones[i] ?? systemZone);
      assert.equal(Math.floor(Date.parse(v.iso8601) / 1000), v.unixSeconds);
      assert.match(v.weekday, /day$/);
    }
  }
});
test("pause at next boundary and resume without replay", async t => {
  const server = await fixture(t, (_r, n) => sse("chatCompletions", n === 1 ? { calls: [ask("one", 1)] } : { text: "done" }));
  let effects = 0, pauses = 0;
  const { frames } = await runSidecar(config(server.url, { mcpTools: [toolDef(mcp)] }), {
    initial: [{ paused: true }, { paused: true }],
    async frame(f, { write }) {
      if (f.type === "state" && f.paused) {
        assert.equal(server.requests.length, pauses++);
        write({ paused: false }); write({ paused: false });
      } else if (f.type === "mcpRequest") {
        effects++; write({ paused: true }); write({ mcpResult: { id: f.id, output: "ok", isError: false } });
      }
    } });
  assert.equal(frames.at(-1).type, "done"); assert.equal(effects, 1); assert.equal(pauses, 2);
});
test("EOF while paused cancels the run", async t => {
  const server = await fixture(t, () => sse("chatCompletions", { text: "unexpected" }));
  const { frames } = await runSidecar(config(server.url), { initial: [{ paused: true }],
    frame(f, { cancel }) { if (f.type === "state" && f.paused) cancel(); } });
  assert.equal(server.requests.length, 0); assert.ok(!frames.some(f => ["done","error"].includes(f.type)));
});
for (const mode of ["cancel", "wrong-id", "malformed-result"]) test(mode + " with pending MCP call", async t => {
  const server = await fixture(t, () => sse("chatCompletions", { calls: [ask("call", 1)] }));
  const { frames } = await runSidecar(config(server.url, { mcpTools: [toolDef(mcp)] }), {
    frame(f, { write, cancel }) {
      if (f.type !== "mcpRequest") return;
      if (mode === "cancel") cancel();
      else write({ mcpResult: { id: mode === "wrong-id" ? "other" : f.id, output: mode === "wrong-id" ? "" : 1, isError: false } });
    } });
  assert.equal(server.requests.length, 1);
  assert.ok(!frames.some(f => f.type === "done"));
  if (mode !== "cancel") assert.equal(errorIn(frames), "ai.agent_protocol_error");
});
test("correct a tool-level error with changed arguments", async t => {
  const server = await fixture(t, (r, n) => sse("chatCompletions", n === 1 ? { calls: [ask("big", 100)] } :
    n === 2 && JSON.stringify(r.body.messages).includes("Narrow the query") ? { calls: [ask("small", 1)] } : { text: "done" }));
  const seen = [];
  const { frames } = await runSidecar(config(server.url, { mcpTools: [toolDef(mcp)] }), { frame(f, { write }) {
    if (f.type !== "mcpRequest") return;
    seen.push(f.arguments.value);
    write({ mcpResult: { id: f.id, output: seen.length === 1 ? "mcp_plugin.tool_result_too_large: 200 MiB" : "42", isError: seen.length === 1 } });
  } });
  assert.deepEqual(seen, [100, 1]); assert.deepEqual(steps(frames).map(c => c.status), ["running","failed","running","completed"]);
  assert.equal(frames.at(-1).type, "done");
});
test("10 MiB escaped MCP result remains in history and only model input is shortened", async t => {
  const size = 10 * 1024 * 1024;
  const server = await fixture(t, (_r, n) => sse("chatCompletions", n === 1 ? { calls: [ask("one", 1)] } : { text: "done" }));
  const { frames } = await runSidecar(config(server.url, { mcpTools: [toolDef(mcp)] }), { frame(f, { write }) {
    if (f.type === "mcpRequest") write({ mcpResult: { id: f.id, output: "\x01".repeat(size), isError: false } });
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(steps(frames).at(-1).output.length, size);
  const input = server.requests[1].body.messages.at(-1);
  assert.equal(input.tool_call_id, "one"); assert.match(input.content, /Narrow the query/);
});
test("MCP arguments one UTF-8 byte over 2 MiB are refused before dispatch", async t => {
  const textBytes = TOOL_ARGUMENT_LIMIT + 1 - Buffer.byteLength(JSON.stringify({ value: "" }));
  const value = "界".repeat(Math.floor(textBytes / 3)) + "x".repeat(textBytes % 3);
  const def = toolDef(mcp);
  def.inputSchema.properties.value.type = "string";
  const server = await fixture(t, () => sse("chatCompletions", { calls: [ask("big", value)] }));
  const { frames } = await runSidecar(config(server.url, { mcpTools: [def] }));
  assert.equal(errorIn(frames), "ai.agent_tool_arguments_too_large");
  assert.ok(!frames.some(event => event.type === "mcpRequest"));
  assert.equal(server.requests.length, 13);
  assert.equal(server.requests.at(-1).body.tools?.length ?? 0, 0);
});
test("the complete request reserves system, tool and output tokens before dispatch", async t => {
  const server = await fixture(t, () => sse("chatCompletions", { text: "unexpected" }));
  for (const options of [
    { contextLimit: 2048 },
    { project: { context: "项".repeat(16000), timezone: null, tempDirectory: process.cwd() } },
    { mcpTools: [{ ...toolDef(mcp), description: "规则".repeat(9000) }] },
    { messages: [{ role: "user", content: "x".repeat(40000) }] },
  ]) {
    assert.equal(errorIn((await runSidecar(config(server.url, options))).frames), "ai.context_length_exceeded");
  }
  assert.equal(server.requests.length, 0);
});
for (const [label, defs, expected] of [["duplicate", [toolDef(mcp),toolDef(mcp)],"ai.agent_protocol_error"],
  ["out of namespace", [toolDef("execute")],"ai.agent_protocol_error"]]) test(label, async () => {
  const { frames } = await runSidecar(config("http://127.0.0.1:1", { mcpTools: defs }));
  assert.equal(errorIn(frames), expected);
});
test("a graph completes after 40 model-tool rounds, including corrective retries", async t => {
  const server = await fixture(t, (_r, n) => sse("chatCompletions",
    n <= 40 ? { calls: [ask("call-" + n, n)] } : { text: "finished" }));
  const { frames, text } = await runSidecar(config(server.url, { mcpTools: [toolDef(mcp)] }), { frame(f, { write }) {
    if (f.type === "mcpRequest") write({ mcpResult: { id: f.id, output: "try next", isError: true } });
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(text, "finished");
  assert.equal(server.requests.length, 41);
  assert.equal(frames.filter(f => f.type === "mcpRequest").length, 40);
});

test("Anthropic keeps a prepared large historical image in one outgoing request", async t => {
  const data = "A".repeat(9_613_384);
  const server = await fixture(t, () => sse("anthropicMessages", { text: "ok" }));
  const result = await runSidecar(config(server.url, {
    format: "anthropicMessages", contextLimit: 1_000_000, supportsVision: true,
    messages: [
      { role: "user", content: [{ type: "text", text: "image" },
        { type: "image_url", image_url: { url: "data:image/jpeg;base64," + data } }] },
      { role: "assistant", content: "received" },
      { role: "user", content: "next" },
    ],
  }));
  assert.equal(result.frames.at(-1).type, "done", JSON.stringify(result.frames.at(-1)));
  assert.equal(server.requests.length, 1);
  const source = server.requests[0].body.messages[0].content[1].source;
  assert.equal(source.media_type, "image/jpeg");
  assert.equal(source.data.length, data.length);
});

test("301 tool calls complete unless an explicit batch budget rejects them", async t => {
  for (const budget of [undefined, 300]) {
    const count = 301;
    const server = await fixture(t, (_,n) => sse("chatCompletions",n === 1
      ? { calls:Array.from({length:count},(_,i)=>clock("clock"+i,"UTC")) }
      : { text:"done" }));
    const result = await runSidecar(config(server.url,{contextLimit:1000000, runtimeParameters: { MAX_TOOL_BATCH: budget }}));
    assert.equal(result.frames.at(-1).type,"done");
    assert.equal(steps(result.frames).filter(call=>call.status==="completed").length,budget === undefined ? 301 : 0);
    if (budget !== undefined) assert.ok(result.frames.some(f=>f.error_code==="ai.agent_tool_batch_limit"));
  }
});

test("MCP directory describes and calls a tool beyond the former catalog capacity", async t => {
  const definitions = Array.from({ length: 187 }, (_, index) => ({
    name: "mcp__directory_" + index, description: "deferred tool " + index, inputSchema: {}, deferred: true,
  }));
  const target = definitions.at(-1).name;
  const server = await fixture(t, ({ body }, turn) => {
    assert.ok(body.tools.length <= 32);
    assert.ok(!body.tools.some(tool => tool.function.name === target));
    if (turn === 1) return sse("chatCompletions", {
      calls: [{ id: "definition", name: "lookup_mcp", args: { id: target } }],
    });
    if (turn === 2) {
      assert.match(JSON.stringify(body.messages), /LOOKUP_ARGUMENT/);
      return sse("chatCompletions", { calls: [{ id: "invoke", name: "selected_mcp",
        args: { request: { target, input: { LOOKUP_ARGUMENT: "value" } } } }] });
    }
    assert.match(JSON.stringify(body.messages), /DEFERRED_RECEIPT/);
    return sse("chatCompletions", { text: "done" });
  });
  const dispatched = [];
  const result = await runSidecar(config(server.url, { mcpTools: definitions }), { frame(event, { write }) {
    if (event.type === "sandboxRequest" && event.name === "lookup_mcp") {
      assert.equal(event.arguments.tool, target);
      write({ sandboxResult: { id: event.id, isError: false, output: JSON.stringify({
        type: "object", properties: { LOOKUP_ARGUMENT: { type: "string" } },
      }) } });
    } else if (event.type === "mcpRequest") {
      dispatched.push([event.name, event.arguments]);
      write({ mcpResult: { id: event.id, isError: false, output: "DEFERRED_RECEIPT" } });
    }
  } });
  assert.equal(result.text, "done");
  assert.deepEqual(dispatched, [[target, { LOOKUP_ARGUMENT: "value" }]]);
});
