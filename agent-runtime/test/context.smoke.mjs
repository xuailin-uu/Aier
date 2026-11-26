import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const summary = "<summary>\n任务概览：审查日志\n当前状态：有证据 E4\n重要发现：item_date 为空\n下一步：回答\n需要保留的上下文：E4\n</summary>";
const latest = "只用单行给出字段和证据编号";
const history = [{ role: "user", content: "E4 item_date 为空" }, { role: "assistant", content: "log ".repeat(4200) },
  { role: "user", content: latest }];
const format = "chatCompletions";

test("T09 preserves the latest request, early evidence and a complete tool batch across compression", async t => {
  const server = await provider(({ body }) => {
    const messages = body.messages;
    if (!body.tools?.length) {
      assert.match(messages.at(-1).content, /E4/);
      assert.match(messages.at(-1).content, /item_date/);
      return sse(format, { text: summary });
    }
    assert.ok(messages.some(m => m.content === latest));
    assert.ok(messages.some(m => m.content?.includes("E4") && m.content.includes("item_date")));
    assert.ok(!JSON.stringify(messages).includes("log ".repeat(200)));
    if (messages.at(-1).role === "user") {
      return sse(format, { calls: ["a", "b"].map(id => ({ name: "current_datetime", id, args: {} })) });
    }
    assert.deepEqual(messages.slice(-2).map(m => m.tool_call_id), ["a", "b"]);
    assert.deepEqual(messages.at(-3).tool_calls.map(c => c.id), ["a", "b"]);
    return sse(format, { text: "item_date E4" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { contextLimit: 11000, messages: history, traceContents: true }));
  assert.equal(result.text, "item_date E4", JSON.stringify(result.frames.slice(-3)));
  assert.equal(result.frames.filter(f => f.type === "contextCompressed").length, 1);
  assert.equal(server.requests.length, 3);
  const usage = result.frames.filter(f => f.stage === "model" && f.outcome === "completed");
  assert.deepEqual(usage.map(f => f.step), [1,2,3]);
  assert.deepEqual(result.frames.at(-1), { type: "done", input_tokens: 36, output_tokens: 9 });
  // Synthetic price units per million tokens. Independently compare the bill with each leaf.
  assert.equal(36 * 2 + 9 * 8, usage.reduce((v, f) => v + f.input_tokens * 2 + f.output_tokens * 8, 0));
  assert.deepEqual(result.frames.filter(f => f.type === "modelTrace" && f.field === "inputs").map(f => f.content),
    server.requests.map(r => r.body));
});

test("T09 rejects an incomplete summary before issuing the next normal request", async t => {
  const server = await provider(() => sse(format, { text: "<summary>incomplete</summary>" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { contextLimit: 11000, messages: history }));
  assert.equal(result.frames.at(-1).code, "ai.context_compression_invalid_output");
  assert.equal(result.text, "");
  assert.equal(server.requests.length, 1);
});

test("T09 summarizes retired batches within one user turn and never replays their tools", async t => {
  const name = "mcp__fixture__log";
  let decisions = 0;
  const summaries = [];
  const server = await provider(({ body }) => {
    if (!body.tools?.length) {
      summaries.push(body.messages.at(-1).content);
      return sse(format, { text: summary });
    }
    decisions++;
    assert.ok(body.messages.some(m => m.content === latest));
    if (decisions > 1) {
      const [decision, result] = body.messages.slice(-2);
      assert.equal(decision.tool_calls[0].id, "log-" + (decisions - 1));
      assert.equal(result.tool_call_id, decision.tool_calls[0].id);
    }
    if (decisions === 7) {
      assert.ok(body.messages.some(m => m.content?.includes("item_date") && m.content.includes("E4")));
      return sse(format, { text: "item_date E4" });
    }
    return sse(format, { calls: [{ id: "log-" + decisions, name, args: { value: decisions } }] });
  });
  t.after(() => server.close());
  const ids = [];
  const result = await runSidecar(config(server.url, { contextLimit: 9000, mcpTools: [toolDef(name)],
    messages: [{ role: "user", content: latest }] }), { frame(f, { write }) {
    if (f.type !== "mcpRequest") return;
    ids.push(f.callId);
    write({ mcpResult: { id: f.id, isError: false, output: (ids.length === 1 ? "E4 item_date" : "pass") + "x".repeat(2700) } });
  } });
  assert.equal(result.text, "item_date E4", JSON.stringify({ decisions, ids, summaries: summaries.length, terminal: result.frames.at(-1) }));
  assert.equal(new Set(ids).size, 6);
  assert.equal(ids.length, 6);
  assert.ok(summaries.length >= 2);
  assert.match(summaries[0], /E4 item_date/);
  assert.ok(summaries.slice(1).every(s => s.includes(summary) && !s.includes("log-1")));
});
