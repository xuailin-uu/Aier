import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { dirname } from "node:path";
import test from "node:test";
import { TOOL_ARGUMENT_LIMIT } from "../dist/test-modules/protocol.js";
import { bundled, config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const delegate = { id: "call_parent", name: "task", args: {
  description: "Inspect the supplied receipt and summarize the relevant facts.", subagent_type: "context-reader",
} };
const source = "52f393ca-647d-48ad-a5a9-72c9bd68318c";

function sandboxReply(write, id, output = "") {
  write({ sandboxResult: { id, output: JSON.stringify({ output, exitCode: 0, truncated: false }), isError: false } });
}

async function run(t, format, replies, overrides = {}, onFrame) {
  const server = await provider((_request, index) => replies[index - 1]
    ? sse(format, replies[index - 1]) : { status: 400, data: "{}" });
  t.after(() => server.close());
  const resultReports = new Map();
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(config(server.url, {
    format, session: { thread: randomUUID(), task: source, resume: false }, ...overrides,
  }), { frame(event, { write }) {
    onFrame?.(event, write);
    if (event.type === "tool" && event.call.name === "task" && event.call.status === "completed") {
      resultReports.set(event.call.id, event.call.output);
    }
    if (event.type !== "storage") return;
    const r = event.request;
    const saved = resultReports.get(r.call);
    const value = r.op === "admit" ? ++counts[r.kind] : r.op === "readEvidence" ? { text: "PRIVATE_RECEIPT" }
      : r.op === "putEvidence" && saved ? Array.from(saved).slice(0, 512).join("") : null;
    write({ storageResult: { id: event.id, value } });
  } });
  return { ...result, requests: server.requests.map(request => request.body), counts };
}

for (const format of ["responses", "anthropicMessages"]) {
  test(format + " keeps reader results and provider call IDs inside the child and bounds the final report", async t => {
    const parameters = format === "responses" ? { instructions: "PARENT_ONLY_INSTRUCTIONS", max_tokens: 128 } : undefined;
    const result = await run(t, format, [
      { calls: [delegate] },
      { calls: [{ id: "call_inner", name: "read_evidence", args: { source, call: "file", offset: 0 } }] },
      { text: "😀".repeat(3200) },
      { text: "done" },
    ], parameters ? { parameters } : {});
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-3)));
    assert.deepEqual(result.counts, { model: 4, tool: 2 });
    assert.equal(result.text, "done");
    const completed = result.frames.filter(frame => frame.type === "tool" && frame.call.status === "completed");
    assert.deepEqual(completed.map(frame => frame.call.name), ["read_evidence", "task"]);
    assert.match(completed[0].call.id, /^context-reader:[0-9a-f-]{36}$/);
    const report = completed[1].call.output;
    assert.equal(Array.from(report).length, 3200);
    const child = result.requests[2], parent = result.requests[3];
    if (format === "responses") {
      assert.ok(child.input.some(item => item.type === "function_call_output" && item.call_id === "call_inner"));
      assert.ok(parent.input.some(item => item.type === "function_call_output" && item.call_id === "call_parent"));
      assert.ok(parent.instructions.includes("PARENT_ONLY_INSTRUCTIONS"));
      assert.ok(!child.instructions.includes("PARENT_ONLY_INSTRUCTIONS"));
    } else {
      const outputs = request => request.messages.flatMap(message => message.content).filter(block => block.type === "tool_result");
      assert.ok(outputs(child).some(block => block.tool_use_id === "call_inner"));
      assert.ok(outputs(parent).some(block => block.tool_use_id === "call_parent"));
    }
    assert.match(JSON.stringify(child), /PRIVATE_RECEIPT/);
    assert.doesNotMatch(JSON.stringify(parent), /PRIVATE_RECEIPT|call_inner/);
    assert.ok(!JSON.stringify(parent).includes(report));
    assert.match(JSON.stringify(parent), /read_evidence/);
  });
}

test("research delegation runs beyond the old 360 graph steps", async t => {
  const readCount = 186;
  const reads = Array.from({ length: readCount }, (_, index) => ({
    calls: [{ id: "long-read-" + index, name: "read_evidence",
      args: { source, call: "receipt-" + index, offset: 0 } }],
  }));
  const researcher = { ...delegate, args: { ...delegate.args, subagent_type: "researcher" } };
  const result = await run(t, "chatCompletions", [
    { calls: [researcher] }, ...reads, { text: "Research receipts complete." }, { text: "done" },
  ], { contextLimit: 128000 });
  assert.equal(result.text, "done", JSON.stringify(result.frames.slice(-4)));
  assert.equal(result.frames.filter(frame => frame.type === "tool" &&
    frame.call.name === "read_evidence" && frame.call.status === "completed").length, readCount);
});

test("context-reader completes long investigations past the previous graph step limit", async t => {
  const reads = Array.from({ length: 20 }, (_, index) => ({
    calls: [{ id: "read-" + index, name: "read_evidence", args: { source, call: "file-" + index, offset: 0 } }],
  }));
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] }, ...reads, { text: "Reviewed all twenty receipts." }, { text: "done" },
  ]);
  assert.equal(result.text, "done");
  assert.deepEqual(result.counts, { model: 23, tool: 21 });
});

test("a repeated listing cannot interrupt a fresh file read in the same verifier batch", async t => {
  const list = id => ({ id, name: "ls", args: { path: "/work" } });
  let completedListings = 0;
  let pendingRead;
  const result = await run(t, "chatCompletions", [
    { calls: [{ ...delegate, args: { ...delegate.args, subagent_type: "verifier" } }] },
    { calls: [list("first")] },
    { calls: [list("second")] },
    { calls: [list("third"), { id: "new", name: "read_file",
      args: { file_path: "/project/package-lock.json", offset: 0, limit: 8 } }] },
    { text: "Verified the lockfile." },
    { text: "Continued after verification." },
  ], { project: { context: "Fixture", timezone: null, tempDirectory: ".", writable: false } }, (event, write) => {
    if (event.type === "sandboxRequest") {
      if (event.arguments.command.includes("/project/package-lock.json")) pendingRead = event.id;
      else sandboxReply(write, event.id);
    }
    if (event.type === "tool" && event.call.name === "ls" && event.call.status === "completed") completedListings++;
    // Force the duplicate result to arrive before the new evidence, regardless of tool scheduling.
    if (completedListings === 3 && pendingRead) {
      sandboxReply(write, pendingRead, "NEW_LOCKFILE_EVIDENCE");
      pendingRead = undefined;
    }
  });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-4)));
  assert.equal(result.text, "Continued after verification.");
  assert.equal(result.requests.length, 6);
  assert.match(JSON.stringify(result.requests[4].messages), /NEW_LOCKFILE_EVIDENCE/);
  assert.match(JSON.stringify(result.requests[5].messages), /Verified the lockfile/);
});

test("a child that cannot find new evidence after re-planning returns a verified report to the parent", async t => {
  const read = id => ({ id, name: "read_evidence", args: { source, call: "file", offset: 0 } });
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] },
    { calls: [read("first")] },
    { calls: [read("second")] },
    { calls: [read("third")] },
    { calls: [read("fourth")] },
    { text: "Checked remaining sources." },
    { text: "Continued with the available evidence." },
  ], { runtimeParameters: { STALLED_READ_ROUNDS: 3 } });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-4)));
  assert.equal(result.text, "Continued with the available evidence.");
  assert.deepEqual(result.counts, { model: 7, tool: 5 });
  assert.match(JSON.stringify(result.requests[4].messages), /produced no new evidence/);
  assert.match(JSON.stringify(result.requests[6].messages), /Checked remaining sources/);
  assert.ok(!JSON.stringify(result.requests[6].messages).includes("PRIVATE_RECEIPT"));
  const tools = result.frames.filter(frame => frame.type === "tool").map(frame => frame.call);
  assert.equal(tools.filter(call => call.name === "read_evidence" && call.status === "completed").length, 4);
  assert.match(tools.find(call => call.name === "task" && call.status === "completed")?.output,
    /Checked remaining sources/);
});

test("a child may list its default workspace with the root shortcut", async t => {
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] },
    { calls: [{ id: "list", name: "ls", args: { path: "/" } }] },
    { text: "Workspace listing complete." }, { text: "done" },
  ], {}, (event, write) => {
    if (event.type === "sandboxRequest") sandboxReply(write, event.id);
  });
  assert.equal(result.text, "done");
  const child = result.frames.find(frame => frame.type === "tool" && frame.call.name === "ls");
  assert.equal(JSON.parse(child.call.arguments).path, "/work");
  assert.equal(result.frames.filter(frame => frame.type === "sandboxRequest").length, 1);
});

test("rejects provider IDs in the host's private reader receipt namespace", async t => {
  const invalid = { calls: [{ ...delegate, id: "context-reader:" + randomUUID() }] };
  const result = await run(t, "chatCompletions", Array(14).fill(invalid));
  assert.deepEqual(result.frames.at(-1), { type: "error", code: "ai.agent_tool_arguments_invalid" });
  assert.equal(result.counts.tool, 0);
  assert.equal(result.requests.length, 14);
});

test("delegation stays registered when MCP tools fill the remaining slots", async t => {
  for (const count of [14, 15, 16, 17, 18, 20]) {
    const definitions = Array.from({ length: count }, (_, index) => toolDef("mcp__read_" + String(index).padStart(2, "0")));
    const result = await run(t, "chatCompletions", [{ text: "done" }], { mcpTools: definitions });
    assert.equal(result.text, "done");
    const names = result.requests[0].tools.map(item => item.function.name);
    const grouped = count > 16;
    assert.equal(names.length, 16 + Math.min(count, 16));
    assert.ok(names.includes("task"));
    assert.ok(names.includes("current_datetime"));
    assert.ok(!names.includes("render_chart") && !names.includes("render_ui"));
    assert.ok(names.includes("background_task") && names.includes("read_batch"));
    assert.equal(names.includes("selected_mcp"), grouped);
    assert.equal(names.includes("lookup_mcp"), grouped);
    const direct = definitions.slice(0, grouped ? 14 : count).map(definition => definition.name);
    assert.deepEqual(names.filter(name => name.startsWith("mcp__")).sort(), direct);
  }
});

test("explicit 使用多智能体 runs independent child graphs even with a full MCP selection", async t => {
  const requests = [
    { id: "parallel-research", name: "task", args: { subagent_type: "researcher", description: "Survey public sources about dashboards." } },
    { id: "parallel-verify", name: "task", args: { subagent_type: "verifier", description: "Verify the fixture evidence." } },
  ];
  let parentCalls = 0;
  let assertion;
  const server = await provider(({ body }) => {
    try {
      const names = (body.tools ?? []).map(item => item.function.name);
      const prompt = body.messages.find(message => message.role === "system")?.content ?? "";
      const previous = body.messages.at(-1);
      if (prompt.includes("Desktop Agent instructions")) {
        parentCalls++;
        if (parentCalls < 3) {
          assert.deepEqual(names, ["task"]);
          assert.equal(body.tool_choice, "required");
          return sse("chatCompletions", parentCalls === 1 ? { text: "Premature final answer." } : { calls: requests });
        }
        assert.equal(names.length, 32);
        assert.ok(names.includes("task") && names.includes("selected_mcp"));
        assert.match(body.tools.find(item => item.function.name === "selected_mcp").function.description, /lookup_mcp/);
        const input = JSON.stringify(body.messages);
        assert.match(input, /Research report/);
        assert.match(input, /Verification report/);
        assert.doesNotMatch(input, /RAW_SEARCH_RESULT|RAW_FILE_RESULT|premature final answer/i);
        return sse("chatCompletions", { text: "Integrated reports." });
      }
      assert.doesNotMatch(JSON.stringify(body.messages), /PARENT_HISTORY/);
      const research = prompt.includes("You are the researcher");
      assert.equal(names.includes("search_web"), research);
      assert.ok(!names.some(name => ["task", "execute", "write_file", "selected_mcp"].includes(name)));
      if (previous.role === "tool") {
        assert.match(JSON.stringify(previous.content), research ? /RAW_SEARCH_RESULT/ : /RAW_FILE_RESULT/);
        return sse("chatCompletions", { text: research ? "Research report." : "Verification report." });
      }
      return sse("chatCompletions", { calls: [research
        ? { id: "child-shared-id", name: "search_web", args: { query: "dashboard documentation" } }
        : { id: "child-shared-id", name: "read_file", args: { file_path: "/project/evidence.txt" } }] });
    } catch (error) {
      assertion = error;
      return { status: 400, data: "{}" };
    }
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const pending = [];
  const result = await runSidecar(config(server.url, {
    session: { thread: randomUUID(), task: source, resume: false },
    project: { context: "Fixture", timezone: null, writable: false, tempDirectory: "." },
    delegationWebSearch: true,
    windowsShell: true,
    mcpTools: Array.from({ length: 31 }, (_, index) => toolDef("mcp__read_" + String(index).padStart(2, "0"))),
    messages: [{ role: "user", content: "PARENT_HISTORY" }, { role: "assistant", content: "Ready." },
      { role: "user", content: "使用多智能体对项目进行分析检查" }],
  }), { timeoutMs: 12000, frame(event, { write }) {
    if (event.type === "storage") {
      const { request, id } = event;
      write({ storageResult: { id, value: request.op === "admit" ? ++counts[request.kind] : null } });
    }
    if (event.type !== "sandboxRequest") return;
    pending.push(event);
    // Release both reads together. Serial child graphs could never reach this barrier.
    if (pending.length === 2) {
      for (const request of pending) {
        const output = request.name === "search_web" ? JSON.stringify([{ title: "RAW_SEARCH_RESULT" }])
          : JSON.stringify({ output: "RAW_FILE_RESULT", exitCode: 0, truncated: false });
        write({ sandboxResult: { id: request.id, output, isError: false } });
      }
    }
  } });
  if (assertion) throw assertion;
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-5)));
  assert.equal(result.text, "Integrated reports.");
  const tools = result.frames.filter(frame => frame.type === "tool").map(frame => frame.call);
  const parents = tools.filter(call => call.name === "task" && call.status === "running");
  const children = tools.filter(call => call.parentCallId && call.status === "running");
  assert.equal(new Set(parents.map(call => call.id)).size, 2);
  assert.equal(new Set(children.map(call => call.id)).size, 2);
  for (const child of children) {
    const parent = parents.find(call => call.id === child.parentCallId);
    assert.equal(JSON.parse(parent.arguments).subagent_type, child.name === "search_web" ? "researcher" : "verifier");
    assert.ok(pending.some(request => request.callId === child.id));
  }
  const firstParentResult = tools.findIndex(call => call.name === "task" && call.status === "completed");
  assert.ok(tools.lastIndexOf(children[1]) < firstParentResult);
});

test("使用多智能体 still requires delegation after the first child reports", async t => {
  const second = { id: "verify", name: "task", args: { subagent_type: "verifier", description: "Check the report independently." } };
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] }, { text: "First report." },
    { text: "Premature final answer." }, { calls: [second] }, { text: "Second report." },
    { text: "Integrated reports." },
  ], { messages: [{ role: "user", content: "使用多智能体对项目进行分析检查" }] });
  assert.equal(result.text, "Integrated reports.");
  for (const index of [0, 2, 3]) {
    assert.deepEqual(result.requests[index].tools.map(item => item.function.name), ["task"]);
    assert.equal(result.requests[index].tool_choice, "required");
  }
  assert.equal(result.frames.filter(frame => frame.type === "tool" && frame.call.name === "task"
    && frame.call.status === "completed").length, 2);
});

test("questions and negative instructions about multiple agents leave delegation optional", async t => {
  for (const content of ["使用多智能体会增加模型开销吗？", "不要使用多智能体，直接检查项目。", "使用智能体分析项目。"]) {
    const result = await run(t, "chatCompletions", [{ text: "done" }], { messages: [{ role: "user", content }] });
    assert.equal(result.text, "done");
    assert.notEqual(result.requests[0].tool_choice, "required");
    assert.equal(result.frames.some(frame => frame.type === "tool" && frame.call.name === "task"), false);
  }
});

test("one empty subagent report is marked failed while the sibling result reaches the parent", async t => {
  const server = await provider(({ body }) => {
    const prompt = body.messages.find(message => message.role === "system")?.content ?? "";
    if (prompt.includes("You are the researcher")) return sse("chatCompletions", {});
    if (prompt.includes("You are the verifier")) return sse("chatCompletions", { text: "Verified evidence." });
    if (body.messages.at(-1).role === "tool") {
      const input = JSON.stringify(body.messages);
      assert.match(input, /Subagent failed/);
      assert.match(input, /Verified evidence/);
      return sse("chatCompletions", { text: "Verified; research incomplete." });
    }
    return sse("chatCompletions", { calls: ["researcher", "verifier"].map(role => ({
      id: role, name: "task", args: { subagent_type: role, description: "Fixture " + role },
    })) });
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(config(server.url, {
    session: { thread: randomUUID(), task: source, resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") write({ storageResult: {
      id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null,
    } });
  } });
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(result.text, "Verified; research incomplete.");
  assert.deepEqual(result.frames.filter(frame => frame.type === "tool" && frame.call.status !== "running")
    .map(frame => frame.call.status).sort(), ["completed", "failed"]);
});

for (const invalid of ["json", "scope", "tool", "size", "id"]) for (const corrects of [true, false]) {
  test(`market research isolates child call validation (${invalid}), correction succeeds=${corrects}`, async t => {
    const delegates = ["researcher", "verifier"].map(role => ({
      id: role, name: "task", args: { subagent_type: role, description: "Investigate " + role + " evidence." },
    }));
    const search = { id: "search", name: "search_web", args: { query: "public market evidence" } };
    const toolReply = sse("chatCompletions", { calls: [search] });
    const invalidReply = {
      json: { data: toolReply.data.replace(JSON.stringify(JSON.stringify(search.args)), JSON.stringify('{"query":"DO_NOT_REPLAY"]')) },
      scope: sse("chatCompletions", { calls: [{ id: "invalid-scope", name: "read_file", args: { file_path: "/conversation/messages/DO_NOT_REPLAY.txt" } }] }),
      tool: sse("chatCompletions", { calls: [{ id: "unregistered", name: "execute", args: { command: "DO_NOT_REPLAY" } }] }),
      size: sse("chatCompletions", { calls: [{ id: "oversized", name: "grep", args: { path: "/work", pattern: "DO_NOT_REPLAY".repeat(Math.ceil(TOOL_ARGUMENT_LIMIT / 13)) } }] }),
      id: sse("chatCompletions", { calls: [{ ...search, id: "subagent:DO_NOT_REPLAY" }] }),
    }[invalid];
    assert.notEqual(invalidReply.data, toolReply.data);
    const useParentMcp = invalid === "tool" && !corrects;
    const marketTool = "mcp__fixture_market";
    let parentQueries = 0;
    let attempts = 0;
    let searched = 0;
    const server = await provider(({ body }) => {
      const prompt = body.messages.find(message => message.role === "system")?.content ?? "";
      if (prompt.includes("Desktop Agent instructions")) {
        const last = body.messages.at(-1);
        if (last.role !== "tool") return sse("chatCompletions", { calls: delegates });
        if (useParentMcp && last.tool_call_id !== "parent-evidence") {
          return sse("chatCompletions", { calls: [{ id: "parent-evidence", name: marketTool, args: { value: 1 } }] });
        }
        return sse("chatCompletions", { text: "Integrated verified evidence." });
      }
      if (prompt.includes("You are the verifier")) return sse("chatCompletions", { text: "Independent evidence." });
      attempts++;
      if (JSON.stringify(body.messages).includes("DO_NOT_REPLAY")) return { status: 400, data: "{}" };
      if (body.messages.at(-1).role === "tool") return sse("chatCompletions", { text: "Research evidence." });
      return attempts === 1 || !corrects ? invalidReply : toolReply;
    });
    t.after(() => server.close());
    const counts = { model: 0, tool: 0 };
    const project = { context: "Fixture project", timezone: null, writable: false };
    const payload = config(server.url, {
      session: { thread: randomUUID(), task: source, resume: false },
      project: { ...project, tempDirectory: "." },
      delegationWebSearch: !useParentMcp,
      mcpTools: useParentMcp ? [toolDef(marketTool)] : [],
      messages: [{ role: "user", content: "使用多智能体研究最近几个月半导体和科技以及整个市场行情下跌严重" }],
    });
    const runtime = [...bundled.slice(0, -1), "--permission", "--allow-fs-read=" + dirname(bundled[0]), bundled.at(-1)];
    const { text, frames } = await runSidecar(payload, {
      command: [...runtime, "--prewarm-project"],
      writeInitial(pipe) { pipe.write(JSON.stringify({ ...project, mcpTools: [] }) + "\n"); },
      frame(event, { write }) {
        if (event.prepared) write(payload);
        if (event.type === "storage") write({ storageResult: {
          id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null,
        } });
        if (event.type === "sandboxRequest") {
          searched++;
          assert.equal(event.name, search.name);
          assert.deepEqual(event.arguments, search.args);
          write({ sandboxResult: { id: event.id, output: "Public search result.", isError: false } });
        }
        if (event.type === "mcpRequest") {
          parentQueries++;
          assert.equal(event.name, marketTool);
          assert.equal(event.callId, "parent-evidence");
          write({ mcpResult: { id: event.id, output: "MCP public market evidence.", isError: false } });
        }
      },
    });
    assert.ok(frames.some(frame => frame.prepared === true));
    assert.equal(frames.at(-1)?.type, "done", JSON.stringify(frames.slice(-4)));
    assert.equal(text, "Integrated verified evidence.");
    assert.equal(searched, corrects ? 1 : 0);
    assert.equal(parentQueries, useParentMcp ? 1 : 0);
    assert.equal(attempts, corrects ? 3 : 7);
    assert.ok(!frames.some(frame => frame.type === "tool" && frame.call.arguments.includes("DO_NOT_REPLAY")));
    const receipts = frames.filter(frame => frame.type === "tool" && frame.call.name === "task" && frame.call.status !== "running")
      .map(frame => [JSON.parse(frame.call.arguments).subagent_type, frame.call.status]).sort();
    assert.deepEqual(receipts, [["researcher", corrects ? "completed" : "failed"], ["verifier", "completed"]]);
    assert.match(JSON.stringify(server.requests.at(-1).body.messages), /Independent evidence/);
  });
}

test("per-assignment routing uses the configured provider, protocol, budget and user instructions", async t => {
  const child = await provider(() => sse("responses", { text: "verified by child" }));
  t.after(() => child.close());
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] }, { text: "parent delivered" },
  ], {
    callSlot: 0, userInstructions: "USER_RULE_123",
    delegationModels: {
      light: { callSlot: 1, model: "small-reader", format: "responses", baseUrl: child.url, apiKey: "child-fixture",
        parameters: { max_output_tokens: 300, instructions: "UNTRUSTED", previous_response_id: "private-id" },
        contextLimit: 32000, supportsVision: false },
    },
  });
  assert.equal(result.text, "parent delivered", JSON.stringify(result.frames.slice(-3)));
  assert.equal(result.requests.length, 2);
  assert.ok(result.requests.every(body => body.model === "fixture-model" && body.messages[0].content.includes("USER_RULE_123")));
  assert.equal(child.requests.length, 1);
  assert.deepEqual(result.frames.filter(f => f.type === "modelCall").map(f => f.report.slot), [0, 1, 0]);
  const { body } = child.requests[0];
  assert.equal(body.model, "small-reader");
  assert.equal(body.max_output_tokens, 300);
  assert.match(body.instructions, /USER_RULE_123/);
  assert.doesNotMatch(JSON.stringify(body), /UNTRUSTED|private-id|child-fixture/);
  assert.doesNotMatch(JSON.stringify(result.frames), /child-fixture|USER_RULE_123/);
});

test("routing distinguishes role, effort and workload and leaves unconfigured tiers on the main model", async t => {
  const { delegationTier } = await import("../dist/test-modules/context-reader.js");
  const { runtimeParameters } = await import("../dist/test-modules/protocol.js");
  assert.equal(delegationTier("context-reader", "读取一个文件"), "light");
  assert.equal(delegationTier("researcher", "比较两个来源"), "standard");
  assert.equal(delegationTier("context-reader", "分析死锁根因"), "advanced");
  assert.equal(delegationTier("verifier", "验证所有模块"), "advanced");
  assert.equal(delegationTier("context-reader", "查".repeat(1800)), "light");
  const explicit = runtimeParameters.parse({ ADVANCED_TASK_CHARS: 1600 });
  assert.equal(delegationTier("context-reader", "查".repeat(1800), explicit), "advanced");
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] }, { text: "main at work" }, { text: "done" },
  ], { delegationModels: {} });
  assert.equal(result.text, "done");
  assert.equal(result.requests[1].model, "fixture-model");
});

test("parallel assignments select different tiers without changing the parent model or sharing history", async t => {
  const standard = await provider(() => sse("chatCompletions", { text: "sources compared" }));
  t.after(() => standard.close());
  const advanced = await provider(() => sse("anthropicMessages", { text: "root cause checked" }));
  t.after(() => advanced.close());
  const result = await run(t, "responses", [
    { calls: [
      { id: "call_sources", name: "task", args: { subagent_type: "researcher", description: "比较两个来源 SOURCE_ONLY" } },
      { id: "call_review", name: "task", args: { subagent_type: "verifier", description: "分析并发问题的根因 REVIEW_ONLY" } },
    ] },
    { text: "both reports received" },
  ], {
    userInstructions: "BOTH_READERS",
    delegationModels: {
      standard: { model: "research-medium", format: "chatCompletions", baseUrl: standard.url,
        apiKey: "standard-key", parameters: { max_tokens: 450 }, contextLimit: 32000 },
      advanced: { model: "review-large", format: "anthropicMessages", baseUrl: advanced.url,
        apiKey: "advanced-key", parameters: { max_tokens: 900 }, contextLimit: 64000 },
    },
  });
  assert.equal(result.text, "both reports received", JSON.stringify(result.frames.slice(-3)));
  assert.deepEqual(result.requests.map(body => body.model), ["fixture-model", "fixture-model"]);
  assert.deepEqual(standard.requests.map(({ body }) => [body.model, body.max_tokens]), [["research-medium", 450]]);
  assert.deepEqual(advanced.requests.map(({ body }) => [body.model, body.max_tokens]), [["review-large", 900]]);
  for (const [server, own, other] of [[standard, /SOURCE_ONLY/, /REVIEW_ONLY/], [advanced, /REVIEW_ONLY/, /SOURCE_ONLY/]]) {
    const payload = JSON.stringify(server.requests[0].body);
    assert.match(payload, own);
    assert.match(payload, /BOTH_READERS/);
    assert.doesNotMatch(payload, other);
  }
  const finalInput = JSON.stringify(result.requests[1].input);
  assert.match(finalInput, /sources compared/);
  assert.match(finalInput, /root cause checked/);
  assert.doesNotMatch(JSON.stringify(result.frames), /standard-key|advanced-key|BOTH_READERS/);
});

test("runtime preferences disable delegation and cap the next run even for an explicit request", async t => {
  const messages = [{ role: "user", content: "请使用两个子智能体分析" }];
  const disabled = await run(t, "chatCompletions", [{ text: "solo" }],
    { messages, runtimeParameters: { MAX_SUBAGENTS: 0 } });
  assert.equal(disabled.text, "solo");
  assert.ok(!disabled.requests[0].tools.some(tool => tool.function.name === "task"));
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] }, { text: "一".repeat(500) }, { text: "single report" },
  ], { messages, runtimeParameters: { MAX_SUBAGENTS: 1, READER_REPORT_CHARS: 87 } });
  assert.equal(result.text, "single report");
  assert.deepEqual(result.requests[0].tools.map(tool => tool.function.name), ["task"]);
  assert.ok(!result.requests.at(-1).tools.some(tool => tool.function.name === "task"));
  assert.equal(result.frames.find(f => f.call?.name === "task" && f.call.status === "completed").call.output.length, 500);
  assert.match(JSON.stringify(result.requests.at(-1)), /read_evidence/);
  assert.ok(!JSON.stringify(result.requests.at(-1)).includes("一".repeat(88)));
});

test("a serial delegation preference queues two independent assignments", async t => {
  let active = 0, peak = 0;
  const child = await provider(async () => {
    peak = Math.max(peak, ++active);
    await new Promise(resolve => setTimeout(resolve, 100));
    active--;
    return sse("chatCompletions", { text: "verified" });
  });
  t.after(() => child.close());
  const result = await run(t, "chatCompletions", [
    { calls: [delegate, { ...delegate, id: "second", args: { ...delegate.args, description: "Read the project README." } }] },
    { text: "joined" },
  ], { runtimeParameters: { MAX_PARALLEL_SUBAGENTS: 1 },
    delegationModels: { light: { model: "reader", format: "chatCompletions", baseUrl: child.url, apiKey: "test",
      parameters: {}, contextLimit: 32000 } } });
  assert.equal(result.text, "joined");
  assert.equal(child.requests.length, 2);
  assert.equal(peak, 1);
});

test("runtime preferences enforce model and tool budgets before dispatch", async t => {
  const model = await run(t, "chatCompletions", [
    { calls: [{ id: "clock", name: "current_datetime", args: {} }] }, { text: "over budget" },
  ], { runtimeParameters: { MAX_MODEL_CALLS: 1 } });
  assert.equal(model.requests.length, 1);
  assert.equal(model.frames.at(-1).code, "ai.agent_step_limit");
  const tools = await run(t, "chatCompletions", [
    { calls: ["a", "b"].map(id => ({ id, name: "current_datetime", args: {} })) },
  ], { runtimeParameters: { MAX_TOOL_CALLS: 1 } });
  assert.equal(tools.frames.filter(f => f.call?.status === "running").length, 1);
  assert.equal(tools.frames.at(-1).code, "ai.agent_step_limit");
});

for (const parameters of [{}, { max_completion_tokens: 789, frequency_penalty: 0, presence_penalty: 0.2 }]) {
  test("main and delegated calls share generation settings " + JSON.stringify(parameters), async t => {
    const result = await run(t, "chatCompletions", [
      { calls: [delegate] }, { text: "verified" }, { text: "parent delivered" },
    ], { parameters });
    assert.equal(result.text, "parent delivered");
    assert.equal(result.requests.length, 3);
    for (const body of result.requests) {
      assert.equal(body.max_tokens, undefined);
      assert.equal(body.max_output_tokens, undefined);
      assert.equal(body.max_completion_tokens, parameters.max_completion_tokens);
      assert.equal(body.frequency_penalty, parameters.frequency_penalty);
      assert.equal(body.presence_penalty, parameters.presence_penalty);
    }
  });
}

test("100 delegated calls run in two waves of 50 without losing graph sends", async t => {
  let peak = 0, active = 0;
  let release = Promise.withResolvers();
  const child = await provider(async () => {
    const wave = release;
    peak = Math.max(peak, ++active);
    if (active === 50) {
      release = Promise.withResolvers();
      wave.resolve();
    }
    const timer = setTimeout(wave.resolve, 5000);
    await wave.promise;
    clearTimeout(timer);
    active--;
    return sse("chatCompletions", { text: "verified" });
  });
  t.after(() => child.close());
  const wave = offset => ({ calls: Array.from({ length: 50 }, (_, i) => ({
    ...delegate, id: "wave_" + (offset + i), args: { ...delegate.args, description: "Read item " + (offset + i) + "." },
  })) });
  const result = await run(t, "chatCompletions", [wave(0), wave(50), { text: "joined" }], {
    runtimeParameters: { MAX_SUBAGENTS: 100, MAX_PARALLEL_SUBAGENTS: 50 }, contextLimit: 128000,
    delegationModels: { light: { model: "reader", format: "chatCompletions", baseUrl: child.url,
      apiKey: "test", parameters: {}, contextLimit: 32000 } },
  });
  assert.equal(result.text, "joined", JSON.stringify(result.frames.slice(-3)));
  assert.equal(child.requests.length, 100);
  assert.equal(peak, 50);
  assert.ok(!result.requests.at(-1).tools.some(tool => tool.function.name === "task"));
});

test("child may spend longer than one model deadline waiting for a tool", async t => {
  const result = await run(t, "chatCompletions", [
    { calls: [delegate] },
    { calls: [{ id: "read_inside_child", name: "ls", args: { path: "/work" } }] },
    { text: "child completed after waiting" }, { text: "joined" },
  ], { modelTimeoutMs: 2000 }, (event, write) => {
    if (event.type === "sandboxRequest") {
      setTimeout(() => sandboxReply(write, event.id), 2150);
    }
  });
  const report = result.frames.find(f => f.call?.name === "task" && f.call.status === "completed");
  assert.equal(report?.call.output, "child completed after waiting");
});

test("Gemini oversized page hints preserve the requested end and use host-sized pages", async t => {
  const limits = [100000,65536,100000,50000,65536,100000];
  const result = await run(t, "anthropicMessages", [
    ...limits.map((limit,i) => ({calls:[{name:"read_evidence",id:"read-"+i,
      args:{source,call:"file-"+i,offset:0,limit,target:{kind:"end"}}}]})), {text:"done"},
  ], {}, undefined);
  const reads = result.frames.filter(f => f.type === "storage" && f.request.op === "readEvidence");
  assert.equal(reads.length, limits.length);
  for (const {request} of reads) {
    assert.equal(request.limit,2048);
    assert.deepEqual(request.target,{kind:"end"});
  }
  assert.match(result.requests[0].tools.find(t => t.name==="read_evidence").description,/4\.\.2048/);
  assert.equal(result.frames.at(-1).type,"done");
});

test("invalid evidence offsets never reach Rust and a valid sibling can finish", async t => {
  const read = (id,offset,limit) => ({id,name:"read_evidence",args:{source,call:"file",offset,limit}});
  const result = await run(t,"chatCompletions",[
    {calls:[read("overflow",2**32,4),read("negative",-1,2048),read("zero",0,0),read("ok",0,4)]},
    {text:"done"},
  ]);
  assert.equal(result.counts.tool,1);
  assert.equal(result.frames.at(-1).type,"done");
  const replies=result.requests[1].messages.filter(m=>m.role==="tool");
  assert.equal(replies.length,4);
  assert.match(replies.find(m=>m.tool_call_id==="overflow").content,/offset.*4294967295/);
  assert.match(replies.find(m=>m.tool_call_id==="zero").content,/limit.*4/);
  assert.match(replies.find(m=>m.tool_call_id==="ok").content,/PRIVATE_RECEIPT/);
});

test("child argument repair exhaustion remains local and permits independent evidence",async t=>{
  const bad = id=>({calls:[{id,name:"read_evidence",args:{source,call:"file",offset:0,limit:-1}}]});
  const result=await run(t,"chatCompletions",[
    {calls:[delegate]},...Array.from({length:7},(_,i)=>bad("bad"+i)),
    {calls:[{id:"correct",name:"read_evidence",args:{source,call:"file",offset:0,limit:2048}}]},
    {text:"Read verified."},{text:"done"},
  ]);
  assert.equal(result.text,"done");
  assert.match(JSON.stringify(result.requests[8].messages),/Not dispatched/);
  assert.equal(result.counts.tool,2);
});

test("the page budget stays distinct from a logical target or next page",async()=>{
  const {evidenceArgs}=await import("../dist/test-modules/tools.js");
  for(const limit of [4,2048,undefined,100000,0,-1,2.5,"2048",null]){
    const args={source,call:"file",offset:10,limit};
    assert.deepEqual(evidenceArgs(args),{...args,limit:limit===undefined||limit===100000?2048:limit});
  }
});

for (const toolProtocol of ["legacy", undefined]) {
  test("team context is read by one isolated subagent with " + (toolProtocol ?? "default") + " tools", async t => {
    const request = "文".repeat(2315) + "END_SCOPE";
    const envelope = JSON.stringify({ teamSourceId: source, request });
    // Match the 8792-byte team turn that previously produced a 8962-byte task.
    const assignment = "a".repeat(8792 - Buffer.byteLength(envelope) - 1) + "\n" + envelope;
    const result = await run(t, "chatCompletions", [
      { calls: [toolProtocol === "legacy"
        ? { name: "read_file", id: "read-private", args: { file_path: "/conversation/team.txt" } }
        : { name: "read", id: "read-private", args: { path: "/conversation/team.txt" } }] },
      { text: "Extracted conclusion." },
      { text: "Member finished." },
    ], {
      teamSource: true, toolProtocol, teamRead: true, callSlot: 0,
      messages: [{ role: "user", content: assignment }],
    }, (event, write) => {
      if (event.type === "sandboxRequest") {
        write({ sandboxResult: { id: event.id, output: JSON.stringify({
          content: "PRIVATE_TEAM_SOURCE", totalLines: 1, startLine: 1, endLine: 1,
        }), isError: false } });
      }
    });
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-4)));
    assert.equal(result.requests.length, 3);
    assert.match(JSON.stringify(result.requests[0]), /You are the context-reader subagent/);
    const task = result.frames.find(e => e.type === "tool" && e.call.name === "task" && e.call.status === "running");
    const bytes = Buffer.byteLength(JSON.parse(task.call.arguments).description);
    assert.ok(bytes <= 6000, "host rejected task description of " + bytes + " bytes");
    assert.ok(result.requests[0].messages.some(m => m.role === "user" && m.content.endsWith(assignment)),
      "reader must receive the full assignment");
    const reads = result.frames.filter(e => e.type === "teamRead");
    assert.equal(reads.length, 1);
    const proof = createHash("sha256").update(source + "\n" + request).digest("hex");
    assert.equal(reads[0].proof, proof);
    const complete = result.frames.findIndex(e => e.type === "tool" && e.call.name === "task" && e.call.status === "completed");
    assert.ok(complete >= 0 && complete < result.frames.indexOf(reads[0]));
    const final = result.frames.findLast(e => e.type === "modelCall");
    assert.equal(final.report.teamSourceProof, proof);
    assert.equal(final.report.startedAtMs, reads[0].startedAtMs);
    assert.ok(result.frames.indexOf(reads[0]) < result.frames.indexOf(final));
    assert.match(JSON.stringify(result.requests[1]), /PRIVATE_TEAM_SOURCE/);
    assert.doesNotMatch(JSON.stringify(result.requests[2]), /PRIVATE_TEAM_SOURCE/);
    assert.match(JSON.stringify(result.requests[2]), /Extracted conclusion/);
    assert.equal(result.frames.filter(e => e.type === "tool" && e.call.name === "task" && e.call.status === "completed").length, 1);
  });
}

test("a model-requested reader in a team turn receives only its own assignment", async t => {
  const result = await run(t, "chatCompletions", [
    { text: "Source reviewed." }, { calls: [delegate] },
    { text: "Receipt verified." }, { text: "Member finished." },
  ], { teamSource: true, toolProtocol: "legacy", messages: [{ role: "user", content: "PRIVATE_TEAM_TURN" }] });
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(result.requests.length, 4);
  assert.match(JSON.stringify(result.requests[0]), /PRIVATE_TEAM_TURN/);
  assert.ok(result.requests[2].messages.some(m => m.role === "user" && m.content === delegate.args.description));
  assert.doesNotMatch(JSON.stringify(result.requests[2]), /PRIVATE_TEAM_TURN/);
});
