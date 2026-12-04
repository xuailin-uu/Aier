import assert from "node:assert/strict";
import test from "node:test";
import { ToolMessage } from "@langchain/core/messages";
import { run } from "../dist/test-modules/agent.js";
import { diagnostic, FrameReader, FRAME_LIMIT, errorCode, AgentFailure, RunControl } from "../dist/test-modules/protocol.js";
import { currentDatetime } from "../dist/test-modules/tools.js";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("an invalid SDK tool result reports the failed call before stopping", async t => {
  const server = await provider(() => sse("chatCompletions", {
    calls: [{id:"invalid-result", name:"current_datetime", args:{timezone:"UTC"}}],
  }));
  t.after(() => server.close());
  const isToolMessage = ToolMessage.isInstance.bind(ToolMessage);
  t.mock.method(ToolMessage, "isInstance", message =>
    message?.tool_call_id === "invalid-result" ? false : isToolMessage(message));
  const frames = [];
  const control = new RunControl(async frame => { frames.push(frame); });
  await assert.rejects(run(config(server.url, {mcpTools: []}), control));
  assert.equal(errorCode(control.abort.signal.reason), "ai.agent_tool_result_invalid");
  const calls = frames.filter(f => f.type === "tool").map(f => f.call);
  assert.deepEqual(calls.map(c => c.status), ["running", "failed"]);
  assert.equal(calls.at(-1).output, "工具执行失败");
  assert.equal(server.requests.length, 1);
});

test("UTF-8 split frames and coalesced controls", () => {
  const parsed = [], reader = new FrameReader();
  const bytes = Buffer.from('{"text":"🕰️"}\n{"paused":true}\n');
  for (const chunk of [bytes.subarray(0,11), bytes.subarray(11)]) reader.feed(chunk, v => parsed.push(v));
  assert.deepEqual(parsed, [{text:"🕰️"},{paused:true}]);
  assert.throws(() => reader.feed(Buffer.from([0xff,10]), () => {}));
});
test("unterminated FrameReader input has a hard byte bound", () => {
  const reader = new FrameReader(), chunk = Buffer.alloc(1024 * 1024, 32);
  for (let size = chunk.length; size < FRAME_LIMIT; size += chunk.length) reader.feed(chunk, assert.fail);
  assert.throws(() => reader.feed(chunk, assert.fail), { code: "ai.agent_protocol_error" });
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
test("late or oversized broker replies cannot settle the next call", async () => {
  const request = Promise.withResolvers(), control = new RunControl(async f => request.resolve(f));
  const result = control.callMcp("mcp__probe", {});
  const f = await request.promise;
  assert.throws(() => control.receive({mcpResult:{id:f.id,output:"x".repeat(10*1024*1024+1),isError:false}}));
  control.receive({mcpResult:{id:f.id,output:"ok",isError:false}}); assert.equal((await result).output,"ok");
  assert.throws(() => control.receive({mcpResult:{id:f.id,output:"late",isError:false}}));
});
test("invalid clock arguments fail without serializing schema exception", async t => {
  const server = await provider((_r,n) => sse("chatCompletions", n === 1 ?
    {calls:[{id:"bad",name:"current_datetime",args:{timezone:"UTC",secret:"sensitive-validation-text"}}]} : {text:"done"}));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url));
  const last = frames.filter(f => f.type === "tool").at(-1).call;
  assert.equal(last.status,"failed"); assert.doesNotMatch(last.output,/sensitive-validation-text/);
});
test("exact MCP argument budget and 31 tools are usable", async t => {
  const name="mcp__probe0";
  const args={value:""}; args.value = "x".repeat(16384 - Buffer.byteLength(JSON.stringify(args)));
  const server=await provider((_r,n)=>sse("chatCompletions", n === 1 ? {calls:[{id:"ok",name,args}]} : {text:"done"}));
  t.after(()=>server.close());
  const defs=Array.from({length:31},(_,i)=>({...toolDef("mcp__probe"+i), inputSchema:{type:"object", properties:{value:{type:"string"}}}}));
  // Leave room for the full argument, registered tool schemas and the follow-up model request.
  const { frames }=await runSidecar(config(server.url,{mcpTools:defs,contextLimit:32768}), {frame(f,{write}){
    if(f.type==="mcpRequest") write({mcpResult:{id:f.id,output:"ok",isError:false}});
  }});
  assert.equal(frames.at(-1).type,"done"); assert.equal(server.requests[0].body.tools.length,32);
  assert.equal(frames.filter(f=>f.type==="mcpRequest").length,1);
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
