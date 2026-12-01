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
