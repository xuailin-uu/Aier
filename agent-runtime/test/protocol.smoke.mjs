import assert from "node:assert/strict";
import test from "node:test";
import { configuration, diagnostic, FrameReader, errorCode, AgentFailure, RunControl, RESULT_LIMIT, TOOL_ARGUMENT_LIMIT } from "../dist/test-modules/protocol.js";
import { currentDatetime } from "../dist/test-modules/tools.js";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("model steps default to two hours and private overrides cannot extend the deadline", () => {
  const settings = config("http://127.0.0.1:1234");
  assert.equal(configuration.parse(settings).modelTimeoutMs, 7_200_000);
  assert.equal(configuration.safeParse({ ...settings, modelTimeoutMs: 7_200_001 }).success, false);
  assert.equal(configuration.safeParse({ ...settings, modelTimeoutMs: 0 }).success, false);
});

test("an invalid tool receipt reaches the next model step as a sanitized tool failure", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n === 1
    ? { calls: [{ id: "invalid-result", name: "execute", args: { command: "fixture" } }] }
    : { text: "Continued using verified evidence." }));
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url), {
    frame(event, { write }) {
      if (event.type === "sandboxRequest") {
        write({ sandboxResult: { id: event.id, output: "invalid-private-payload", isError: false } });
      }
    },
  });
  assert.equal(text, "Continued using verified evidence.");
  assert.equal(frames.at(-1).type, "done");
  const calls = frames.filter(f => f.type === "tool").map(f => f.call);
  assert.deepEqual(calls.map(c => c.status), ["running", "failed"]);
  assert.match(calls.at(-1).output, /^ai.agent_tool_result_invalid:/);
  assert.equal(server.requests.length, 2);
  assert.doesNotMatch(JSON.stringify(server.requests[1].body), /invalid-private-payload/);
});

test("UTF-8 split frames and coalesced controls", () => {
  const parsed = [], reader = new FrameReader();
  const bytes = Buffer.from('{"text":"🕰️"}\n{"paused":true}\n');
  for (const chunk of [bytes.subarray(0,11), bytes.subarray(11)]) reader.feed(chunk, v => parsed.push(v));
  assert.deepEqual(parsed, [{text:"🕰️"},{paused:true}]);
  assert.throws(() => reader.feed(Buffer.from([0xff,10]), () => {}));
});
test("date fields follow IANA daylight saving transitions", () => {
  assert.match(currentDatetime("America/New_York", new Date("2025-03-09T06:59:00Z")).iso8601,/01:59:00.000-05:00$/);
  assert.match(currentDatetime("America/New_York", new Date("2025-03-09T07:00:00Z")).iso8601,/03:00:00.000-04:00$/);
});
test("private diagnostics retain only allowed fields", async () => {
  const frames = [], error = Object.assign(new Error("secret"), {name:"untrusted-secret",status:1000});
  await diagnostic(async f => frames.push(f), "model","failed",1,performance.now(),error);
  assert.equal(frames[0].exception_kind,"unknown"); assert.equal(frames[0].http_status,null);
  assert.doesNotMatch(JSON.stringify(frames),/secret/);
  assert.equal(errorCode(Object.assign(new Error(), { code:"context_length_exceeded"})), "ai.context_length_exceeded");
});
test("wrapped SDK failures preserve the specific reason and HTTP status without the provider body", async () => {
  const outer = new Error("private prompt", { cause: { status: 429, error: { code: "insufficient_quota", message: "secret" } } });
  const frames = [];
  await diagnostic(async f => frames.push(f), "model", "failed", 6, performance.now(), outer);
  assert.equal(frames[0].error_code, "ai.insufficient_quota");
  assert.equal(frames[0].http_status, 429);
  assert.equal(frames[0].step, 6);
  assert.doesNotMatch(JSON.stringify(frames), /secret|private prompt/);
  assert.equal(errorCode(Object.assign(new Error(), { name: "context_length_exceeded" })), "ai.context_length_exceeded");
  assert.equal(errorCode({ error: { message: "Unsupported file type: secret.pdf" } }), "ai.unsupported_media");
  assert.equal(errorCode({ cause: { code: "ENOTFOUND" } }), "ai.model_dns_failed");
  const cycle = { cause: null, name: "APIConnectionError" };
  cycle.cause = cycle;
  assert.equal(errorCode(cycle), "ai.network_failed");
});

for (const type of ["response.failed", "error"]) test("Responses " + type + " preserves the provider failure", async t => {
  const failure = { code: "insufficient_quota", message: "private provider body" };
  const event = type === "error" ? { type, ...failure } : { type, response: { status: "failed", error: failure } };
  const server = await provider(() => ({ data: "event: " + type + "\ndata: " + JSON.stringify(event) + "\n\n" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, { format: "responses" }));
  assert.deepEqual(frames.at(-1), { type: "error", code: "ai.insufficient_quota" });
  assert.ok(frames.some(f => f.stage === "model" && f.outcome === "failed" && f.step === 1 && f.error_code === "ai.insufficient_quota"));
  assert.doesNotMatch(JSON.stringify(frames), /private provider body/);
});
test("aborting a paused boundary uses its original timeout", async () => {
  const paused = Promise.withResolvers(), control = new RunControl(async () => paused.resolve());
  control.receive({paused:true});
  const boundary = control.boundary();
  await paused.promise; control.stop(new AgentFailure("ai.agent_timeout"));
  await assert.rejects(boundary,{code:"ai.agent_timeout"});
});
test("an oversized correlated broker reply becomes a tool error and leaves the next call usable", async () => {
  let frame;
  const control = new RunControl(async event => { frame = event; });
  assert.equal(RESULT_LIMIT, 200 * 1024 * 1024);
  const atLimit = control.callMcp("mcp__probe", {}, "at-limit");
  control.receive({ mcpResult: { id: frame.id, output: "x".repeat(RESULT_LIMIT), isError: false } });
  assert.equal((await atLimit).output.length, RESULT_LIMIT);
  const oversized = control.callMcp("mcp__probe", {}, "too-large");
  const oversizedId = frame.id;
  control.receive({ mcpResult: { id: oversizedId, output: "x".repeat(RESULT_LIMIT + 1), isError: false } });
  const receipt = await oversized;
  assert.equal(receipt.isError, true);
  assert.match(receipt.output, /^ai.agent_tool_result_too_large:/);

  const next = control.callMcp("mcp__probe", {}, "next");
  assert.throws(() => control.receive({ mcpResult: { id: oversizedId, output: "late", isError: false } }),
    { code: "ai.agent_protocol_error" });
  control.receive({ mcpResult: { id: frame.id, output: "ok", isError: false } });
  assert.equal((await next).output, "ok");
});
test("invalid clock arguments are corrected before dispatch without echoing the rejected input", async t => {
  const server = await provider((_r,n) => sse("chatCompletions", n === 1 ?
    {calls:[{id:"bad",name:"current_datetime",args:{timezone:"UTC",secret:"sensitive-validation-text"}}]} :
    n === 2 ? {calls:[{id:"fixed",name:"current_datetime",args:{timezone:"UTC"}}]} : {text:"done"}));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url));
  assert.equal(frames.at(-1).type, "done");
  assert.deepEqual(frames.filter(f => f.type === "tool").map(f => [f.call.id, f.call.status]),
    [["fixed", "running"], ["fixed", "completed"]]);
  assert.match(JSON.stringify(server.requests[1].body.messages), /registered schemas/);
  assert.doesNotMatch(JSON.stringify(server.requests.slice(1)), /sensitive-validation-text/);
});
test("repeated invalid proposals replan from confirmed receipts and dispatch independent work", async t => {
  const clock = (id, timezone) => ({ id, name: "current_datetime", args: { timezone } });
  const server = await provider((_request, step) => sse("chatCompletions", {
    1: { calls: [clock("original", "UTC")] },
    2: { calls: [clock("invalid-first", 123)] },
    3: { calls: [clock("界".repeat(43), "UTC")] },
    4: { calls: [clock("independent", "Asia/Shanghai")] },
    5: { text: "Independent work completed." },
  }[step]));
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url));
  assert.equal(frames.at(-1)?.type, "done");
  assert.equal(text, "Independent work completed.");
  assert.deepEqual(frames.filter(event => event.type === "tool" && event.call.status === "running")
    .map(event => event.call.id), ["original", "independent"]);
  for (const step of [2, 3, 4, 5]) {
    assert.equal(server.requests[step - 1].body.messages.filter(message => message.tool_call_id === "original").length, 1);
  }
  assert.match(server.requests[3].body.messages.at(-1).content, /Skip the rejected call/);
  assert.equal(server.requests[3].body.tool_choice, undefined);
});

test("exact MCP argument budget and 31 tools are usable", async t => {
  assert.equal(TOOL_ARGUMENT_LIMIT, 2 * 1024 * 1024);
  const name = "mcp__probe0";
  const overhead = Buffer.byteLength(JSON.stringify({ value: "" }));
  const args = { value: "x".repeat(TOOL_ARGUMENT_LIMIT - overhead) };
  const server = await provider((_request, step) => sse("chatCompletions", step === 1
    ? { calls: [{ id: "ok", name, args }] } : { text: "done" }));
  t.after(() => server.close());
  const defs = Array.from({ length: 31 }, (_, i) => ({
    ...toolDef("mcp__probe" + i),
    inputSchema: { type: "object", properties: { value: { type: "string" } }, required: ["value"] },
  }));
  // Leave room for the full argument, registered tool schemas and the follow-up model request.
  const { frames } = await runSidecar(config(server.url, { mcpTools: defs, contextLimit: 1_000_000 }), {
    frame(event, { write }) {
      if (event.type === "mcpRequest") write({ mcpResult: { id: event.id, output: "ok", isError: false } });
    },
  });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(server.requests[0].body.tools.length, 32);
  const dispatched = frames.filter(event => event.type === "mcpRequest");
  assert.equal(dispatched.length, 1);
  assert.equal(Buffer.byteLength(JSON.stringify(dispatched[0].arguments)), TOOL_ARGUMENT_LIMIT);
  const history = server.requests[1].body.messages;
  assert.equal(history.find(message => message.tool_call_id === "ok")?.content, "ok");
  assert.match(JSON.stringify(history), /Large historical tool arguments were omitted/);
  assert.doesNotMatch(JSON.stringify(history), /x{100}/);
});

test("a full selection dispatches the grouped tool with its original call ID", async t => {
  const defs = Array.from({ length: 31 }, (_, i) => toolDef("mcp__read" + String(i).padStart(2, "0")));
  const target = defs.at(-1).name;

  const server = await provider((_request, n) => sse("chatCompletions", n === 1
    ? { calls: [{ id: "r31", name: "selected_mcp", args: { request: { target, input: { value: 31 } } } }] }
    : { text: "done" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, { mcpTools: defs }), { frame(event, { write }) {
    if (event.type === "mcpRequest") {
      assert.equal(event.callId, "r31");
      assert.equal(event.name, target);
      write({ mcpResult: { id: event.id, output: "31", isError: false } });
    }
  } });
  assert.equal(server.requests[0].body.tools.length,32);
  assert.ok(server.requests[0].body.tools.some(tool => tool.function.name === "execute"));
  assert.equal(frames.filter(frame => frame.type === "mcpRequest").length, 1);
  assert.equal(frames.at(-1).type, "done");
});


for (const format of ["responses", "anthropicMessages"]) {
  test(format + " reports native web search without dispatching a local tool", async t => {
    const server = await provider(() => sse(format, { text: "done", serverSearch: true }));
    t.after(() => server.close());
    const hostedTools = format === "responses" ? [{ type: "web_search" }] : undefined;
    const { frames } = await runSidecar(config(server.url, { format, mcpTools: [], hostedTools }));
    assert.equal(frames.at(-1).type, "done");
    if (hostedTools) assert.ok(server.requests[0].body.include.includes("web_search_call.action.sources"));
    const activity = frames.filter(frame => frame.type === "providerActivity");
    assert.ok(activity.every(frame => frame.name === "web_search" && frame.id === "ws"));
    assert.equal(activity[0].status, "running");
    const last = activity.at(-1);
    assert.equal(last.status, "completed");
    const args = format === "responses" ? last.search.input
      : JSON.parse(activity.map(frame => frame.search?.inputDelta ?? "").join(""));
    assert.equal(args.query, "fixtures");
    assert.equal(last.search.results[0].url, "https://example.org/");
    assert.ok(!JSON.stringify(activity).includes("encrypted_content"));
    assert.ok(!frames.some(frame => frame.type === "tool" || frame.type === "mcpRequest"));
  });
}

test("parallel boundaries share one pause transition and resume or cancel together", async () => {
  for (const cancel of [false, true]) {
    const states = [];
    const control = new RunControl(async event => states.push(event.paused));
    control.receive({ paused: true });
    const waiters = [control.boundary(), control.boundary()];
    assert.deepEqual(states, [true]);
    if (cancel) control.stop(new AgentFailure("ai.cancelled"));
    else control.receive({ paused: false });
    const results = await Promise.allSettled(waiters);
    assert.deepEqual(results.map(result => result.status), Array(2).fill(cancel ? "rejected" : "fulfilled"));
    assert.deepEqual(states, cancel ? [true] : [true, false]);
  }
});

test("runtime parameter defaults, bounds and incompatible routing thresholds", async () => {
  const { runtimeParameters } = await import("../dist/test-modules/protocol.js");
  const defaults = runtimeParameters.parse({});
  assert.equal(defaults.MAX_SUBAGENTS, undefined);
  assert.equal(runtimeParameters.parse({ MAX_SUBAGENTS: 100, MAX_PARALLEL_SUBAGENTS: 50 }).MAX_PARALLEL_SUBAGENTS, 50);
  assert.equal(defaults.MODEL_TIMEOUT_S, 7200);
  for (const patch of [{ NOT_SUPPORTED: 1 }, { MAX_SUBAGENTS: 101 }, { MAX_PARALLEL_SUBAGENTS: 51 }, { SUBAGENT_TIMEOUT_S: 1 }, { MAX_PARALLEL_READS: 0 },
    { MODEL_TIMEOUT_S: "60" }, { MODEL_RETRIES: -1 }, { STANDARD_TASK_CHARS: 48, ADVANCED_TASK_CHARS: 32 }]) {
    assert.equal(runtimeParameters.safeParse(patch).success, false);
  }
});

test("unexpected SDK failures retain only the safe exception category", async () => {
  const frames = [];
  const error = new AgentFailure("ai.agent_model_interrupted", undefined, { cause: new TypeError("private sdk data") });
  await diagnostic(async f => frames.push(f), "model", "failed", 1, performance.now(), error);
  assert.equal(frames[0].exception_kind, "TypeError");
  assert.equal(frames[0].error_code, "ai.agent_model_interrupted");
  assert.doesNotMatch(JSON.stringify(frames), /private sdk data/);
});

for(const format of ["chatCompletions","anthropicMessages","responses"]) {
  test(format+" exhausts parameter repairs without aborting the agent",async t=>{
    const server=await provider((_r,n)=>sse(format,n<=13?
      {calls:[{id:"bad"+n,name:"current_datetime",args:{timezone:123,secret:"private-rejected-value"}}]}:
      n===14?{calls:[{id:"valid",name:"current_datetime",args:{timezone:"UTC"}}]}:{text:"finished"}));
    t.after(()=>server.close());
    const result=await runSidecar(config(server.url,{format}));
    assert.equal(result.text,"finished",JSON.stringify(result.frames.slice(-3)));
    assert.equal(result.frames.at(-1).type,"done");
    assert.match(JSON.stringify(server.requests[1].body),/current_datetime.timezone.*string.*number/);
    assert.match(JSON.stringify(server.requests[13].body),/Not dispatched/);
    assert.doesNotMatch(JSON.stringify(server.requests.slice(1)),/private-rejected-value/);
    assert.deepEqual(result.frames.filter(f=>f.type==="tool"&&f.call.status==="completed").map(f=>f.call.id),["valid"]);
  });
}

test("MCP JSON Schema rejects only the invalid sibling with zero correction budget", async t => {
  const name = "mcp__fixture_read";
  const def = toolDef(name);
  def.inputSchema.properties.value.maximum = 5;
  const server = await provider((_r,n) => sse("chatCompletions",n===1 ? {calls:[
    {id:"denied",name,args:{value:6}}, {id:"accepted",name,args:{value:4}},
  ]} : {text:"ok"}));
  t.after(()=>server.close());
  const {frames,text} = await runSidecar(config(server.url,{mcpTools:[def],runtimeParameters:{TOOL_CORRECTIONS:0}}),{
    frame(event,{write}) {
      if(event.type==="mcpRequest") write({mcpResult:{id:event.id,output:"value=4",isError:false}});
    },
  });
  assert.equal(text,"ok");
  assert.deepEqual(frames.filter(f=>f.type==="mcpRequest").map(f=>f.callId),["accepted"]);
  assert.match(JSON.stringify(server.requests[1].body.messages),/value: maximum 5/);
});

test("an invalid envelope with no repair budget permits only a verified text report",async t=>{
  const call={name:"current_datetime",id:"duplicate",args:{}};
  const server=await provider((_r,n)=>sse("chatCompletions",n===1?{calls:[call,call]}:{text:"No time verified."}));
  t.after(()=>server.close());
  const {frames,text}=await runSidecar(config(server.url,{runtimeParameters:{TOOL_CORRECTIONS:0}}));
  assert.equal(text,"No time verified.");
  assert.equal(frames.at(-1).type,"done");
  assert.equal(server.requests.at(-1).body.tools?.length??0,0);
  assert.ok(!frames.some(f=>f.type==="tool"));
});

test("persistent schema failures finish with a report instead of an endless tool loop",async t=>{
  const server=await provider(({body},n)=>sse("chatCompletions",body.tools?.length
    ? {calls:[{name:"current_datetime",id:"invalid"+n,args:{timezone:false}}]}
    : {text:"Unable to verify time."}));
  t.after(()=>server.close());
  const {frames,text}=await runSidecar(config(server.url,{runtimeParameters:{TOOL_CORRECTIONS:0,STALLED_READ_ROUNDS:2}}));
  assert.equal(text,"Unable to verify time.");
  assert.equal(frames.at(-1).type,"done");
  assert.equal(server.requests.length,3);
  assert.ok(!frames.some(f=>f.type==="tool"));
});
