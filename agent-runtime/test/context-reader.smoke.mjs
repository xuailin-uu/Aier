import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const delegate = { id: "call_parent", name: "task", args: {
  description: "Inspect the supplied receipt and summarize the relevant facts.", subagent_type: "context-reader",
} };
const source = "52f393ca-647d-48ad-a5a9-72c9bd68318c";

async function run(t, format, replies, overrides = {}) {
  const server = await provider((_request, index) => replies[index - 1]
    ? sse(format, replies[index - 1]) : { status: 400, data: "{}" });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(config(server.url, {
    format, session: { thread: randomUUID(), task: source, resume: false }, ...overrides,
  }), { frame(event, { write }) {
    if (event.type !== "storage") return;
    const r = event.request;
    const value = r.op === "admit" ? ++counts[r.kind] : r.op === "readEvidence" ? { text: "PRIVATE_RECEIPT" } : null;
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
      { text: "😀".repeat(700) },
      { text: "done" },
    ], parameters ? { parameters } : {});
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-3)));
    assert.deepEqual(result.counts, { model: 4, tool: 2 });
    assert.equal(result.text, "done");
    const completed = result.frames.filter(frame => frame.type === "tool" && frame.call.status === "completed");
    assert.deepEqual(completed.map(frame => frame.call.name), ["read_evidence", "task"]);
    assert.match(completed[0].call.id, /^context-reader:[0-9a-f-]{36}$/);
    const report = completed[1].call.output;
    assert.equal(Array.from(report).length, 500);
    assert.ok(report.endsWith("[report truncated]"));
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
    assert.ok(JSON.stringify(parent).includes(report));
  });
}

for (const [name, args, expected] of [
  ["task", delegate.args, "ai.agent_tool_not_allowed"],
  ["read_file", { file_path: "/conversation/messages/private.txt" }, "ai.agent_tool_arguments_invalid"],
]) {
  test("rejects a reader request outside its scope: " + name, async t => {
    const result = await run(t, "chatCompletions", [
      { calls: [delegate] }, { calls: [{ id: "child_call", name, args }] },
    ]);
    assert.deepEqual(result.frames.at(-1), { type: "error", code: expected });
    assert.equal(result.requests.length, 2);
    assert.equal(result.counts.tool, 1);
    assert.ok(!result.frames.some(frame => frame.type === "sandboxRequest"));
  });
}

test("rejects provider IDs in the host's private reader receipt namespace", async t => {
  const result = await run(t, "chatCompletions", [
    { calls: [{ ...delegate, id: "context-reader:" + randomUUID() }] },
  ]);
  assert.deepEqual(result.frames.at(-1), { type: "error", code: "ai.agent_tool_arguments_invalid" });
  assert.equal(result.counts.tool, 0);
});

test("delegation uses a spare slot without displacing existing MCP calls at the 32-tool limit", async t => {
  for (const count of [18, 19, 20]) {
    const definitions = Array.from({ length: count }, (_, index) => toolDef("mcp__read_" + String(index).padStart(2, "0")));
    const result = await run(t, "chatCompletions", [{ text: "done" }], { mcpTools: definitions });
    assert.equal(result.text, "done");
    const names = result.requests[0].tools.map(item => item.function.name);
    assert.equal(names.length, 32);
    assert.equal(names.includes("task"), count === 18);
    assert.equal(names.includes("selected_mcp"), count > 19);
    const direct = definitions.slice(0, count > 19 ? 18 : count).map(definition => definition.name);
    assert.deepEqual(names.filter(name => name.startsWith("mcp__")).sort(), direct);
  }
});

test("explicit delegation runs independent child graphs together and preserves scoped receipts", async t => {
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
    messages: [{ role: "user", content: "PARENT_HISTORY" }, { role: "assistant", content: "Ready." },
      { role: "user", content: "请使用两个子智能体调查和复核。" }],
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
