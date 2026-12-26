import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const format = "responses";
const incomplete = (text, calls = []) => {
  const { data } = sse(format, { text, calls, truncated: true });
  return { data: data.replace(',"incomplete_details":{"reason":"max_output_tokens"}', "") };
};

async function run(t, reply, { retries = 1, frame, ...options } = {}) {
  const server = await provider(reply);
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url, {
    format, callSlot: 0, parameters: {}, runtimeParameters: { MODEL_RETRIES: retries, RETRY_BASE_MS: 100 }, ...options,
  }), { frame });
  return {
    text, frames, end: frames.at(-1), requests: server.requests.map(request => request.body),
    reconnects: frames.filter(event => event.type === "reconnecting").map(event => event.attempt),
    calls: frames.filter(event => event.type === "modelCall").map(event => event.report),
  };
}

test("step 9 incomplete with open todos resumes required work and reuses a confirmed write under its new ID", async t => {
  const append = "mcp__fixture__append";
  const verify = "mcp__fixture__verify";
  const call = (id, tool, value) => ({ name: "mcp", id, args: { op: "call", id: tool, input: { value } } });
  const plan = (id, args) => ({ name: "plan", id, args });
  const draft = "尚未核验的单段草稿。".repeat(120);
  const answer = "记录已保存。\n\n核对通过。";
  const writes = [];
  const checks = [];
  const result = await run(t, (_, n) => {
    if (n === 1) return sse(format, { calls: [plan("begin", { add: ["记录数据", "核对结果"] })] });
    if (n < 9) return sse(format, { calls: [call("append-" + n, append, n)] });
    if (n === 9) return incomplete(draft);
    if (n === 10) return sse(format, { calls: [call("new-id", append, 2), plan("recorded", { complete: 1 })] });
    if (n === 11) return sse(format, { calls: [call("check", verify, 7)] });
    if (n === 12) return sse(format, { calls: [plan("verified", { complete: 2 })] });
    return sse(format, { text: answer });
  }, {
    toolProtocol: undefined, mcpTools: [toolDef(append), toolDef(verify)],
    frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      if (event.name === append) writes.push(event.arguments.value);
      if (event.name === verify) checks.push(writes.length === event.arguments.value);
      write({ mcpResult: { id: event.id, output: "receipt-" + event.arguments.value, isError: false } });
    },
  });
  assert.equal(result.end.type, "done", JSON.stringify(result.end));
  assert.equal(result.calls[8].reason, "incomplete");
  assert.deepEqual(result.reconnects, [1, 0]);
  assert.equal(result.requests.length, 13);
  assert.equal(result.requests[9].tool_choice, "required");
  assert.ok(result.requests[9].tools.some(tool => tool.name === "plan"));
  assert.ok(result.requests[10].input.some(item => item.type === "function_call_output"
    && item.call_id === "new-id" && item.output === "receipt-2"));
  assert.deepEqual(writes, [2, 3, 4, 5, 6, 7, 8]);
  assert.deepEqual(checks, [true]);
  assert.deepEqual(result.frames.filter(event => event.type === "todoSnapshot").map(event => event.todos.map(todo => todo.status)),
    [["in_progress", "pending"], ["completed", "in_progress"], ["completed", "completed"]]);
  assert.equal(result.text, answer);
});

for (const steering of [false, true]) {
  const interruption = steering ? "missing end after a steering message" : "503 before the first delta";
  test("recovery checks confirmed writes after a " + interruption, async t => {
    const name = "mcp__fixture__append";
    const append = (id, value) => ({ id, name, args: { value } });
    const writes = [];
    const rows = [];
    const result = await run(t, (_, n) => {
      if (n === 1) return sse(format, { calls: [append("saved", 17)] });
      if (n === 2) return steering
        ? { data: incomplete("").data.split("event: response.incomplete")[0] }
        : { status: 503, data: "{}" };
      if (n === 3) return sse(format, { calls: [append("reissued", 17), append("new", 18)] });
      return sse(format, { text: "已保存两条记录。" });
    }, {
      steering, mcpTools: [toolDef(name)],
      frame(event, { write }) {
        if (event.type === "storage") write({ storageResult: { id: event.id, value: rows.slice(event.request.seen) } });
        if (event.type !== "mcpRequest") return;
        if (steering && !writes.length) rows.push([crypto.randomUUID(), "请分段回答。"]);
        writes.push(event.arguments.value);
        write({ mcpResult: { id: event.id, output: "receipt-" + event.callId, isError: false } });
      },
    });
    assert.equal(result.end.type, "done");
    assert.deepEqual(result.reconnects, [1, 0]);
    if (steering) assert.equal(result.requests[1].input.at(-1).content, "请分段回答。");
    assert.deepEqual(writes, [17, 18]);
    assert.ok(result.requests[3].input.some(item => item.type === "function_call_output"
      && item.call_id === "reissued" && item.output === "receipt-saved"));
  });
}

test("recovery can inspect first, reuse a pre-interruption receipt, and avoid duplicate writes in one batch", async t => {
  const name = "mcp__fixture__append";
  const append = (id, value) => ({ id, name, args: { value } });
  const writes = [];
  const result = await run(t, (_, n) => {
    if (n === 1) return sse(format, { calls: [append("first", 17)] });
    if (n === 2) return incomplete("");
    if (n === 3) return sse(format, { calls: [clock("inspect"), append("second", 18), append("duplicate", 18)] });
    if (n === 4) return sse(format, { calls: [append("replayed", 17)] });
    if (n === 5) return sse(format, { calls: [append("deliberate", 18)] });
    return sse(format, { text: "done" });
  }, { mcpTools: [toolDef(name)], frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    writes.push(event.arguments.value);
    write({ mcpResult: { id: event.id, output: "receipt-" + event.callId, isError: false } });
  } });
  assert.equal(result.end.type, "done");
  assert.deepEqual(writes, [17, 18, 18]);
  assert.ok(result.requests[4].input.some(item => item.call_id === "replayed" && item.output === "receipt-first"));
});

test("an isolated child continues its report without displaying it or restarting the delegation", async t => {
  const counts = { model: 0, tool: 0 };
  const result = await run(t, (_, n) => {
    if (n === 1) return sse(format, { calls: [{ name: "task", id: "delegate",
      args: { description: "Check the receipt.", subagent_type: "context-reader" } }] });
    if (n === 2) return incomplete("子任务核查\n证据");
    if (n === 3) return sse(format, { text: "证据已确认。" });
    return sse(format, { text: "父任务完成。" });
  }, {
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    frame(event, { write }) {
      if (event.type !== "storage") return;
      const value = event.request.op === "admit" ? ++counts[event.request.kind] : null;
      write({ storageResult: { id: event.id, value } });
    },
  });
  assert.equal(result.end.type, "done");
  assert.deepEqual(counts, { model: 4, tool: 1 });
  assert.deepEqual(result.reconnects, [1, 0]);
  assert.ok(result.requests[3].input.some(item => item.type === "function_call_output"
    && item.call_id === "delegate" && item.output.includes("子任务核查\n证据已确认。")));
  assert.ok(result.frames.every(event => !["delta", "textSnapshot"].includes(event.type) || !event.text.includes("子任务核查")));
  assert.equal(result.text, "父任务完成。");
});

test("incomplete and HTTP 503 share retries, preserve the draft and account for each response once", async t => {
  const draft = "已保存。\n下一步";
  const result = await run(t, (_, n) => {
    if (n === 1) return incomplete(draft);
    if (n === 2) return { status: 503, data: "{}" };
    return sse(format, { text: "下一步核对结果。" });
  }, { retries: 2 });
  assert.deepEqual(result.end, { type: "done", input_tokens: 24, output_tokens: 6 });
  assert.equal(result.text, "已保存。\n下一步核对结果。");
  assert.deepEqual(result.reconnects, [1, 2, 0]);
  assert.deepEqual(result.calls.map(call => call.status), [200, 503, 200]);
  for (const body of result.requests.slice(1)) {
    assert.equal(body.model, "fixture-model");
    assert.equal(body.max_output_tokens, undefined);
    assert.ok(!body.tools?.length);
    assert.ok(body.input.some(item => item.role === "assistant" && JSON.stringify(item.content).includes("下一步")));
  }
  const failures = result.frames.filter(event => event.stage === "model" && event.outcome === "failed");
  assert.deepEqual(failures.map(event => [event.error_code, event.input_tokens, event.output_tokens]),
    [["ai.agent_incomplete_response", 12, 3], ["ai.provider_unavailable", undefined, undefined]]);
  assert.equal(failures[0].output_policy.recovery, "continue_text");
});

const clock = id => ({ name: "current_datetime", id, args: {} });
for (const fault of ["terminal only", "missing argument delta", "contradictory arguments",
  "unconfirmed arguments", "different item ID", "reported output limit"]) {
  test("a completed envelope cannot silently skip or alter a tool call: " + fault, async t => {
    const name = "mcp__fixture__append";
    const call = id => ({ name, id, args: { value: 17 } });
    const writes = [];
    const result = await run(t, (_, n) => {
      if (n === 1) {
        const { data } = sse(format, { text: "正在写入", calls: [call("original")] });
        if (fault === "terminal only") return { data: data.slice(data.indexOf("event: response.completed")) };
        const blocks = data.split("\n\n").map(block => {
          if (fault === "reported output limit") return block.replace('"status":"completed","output":',
            '"status":"completed","incomplete_details":{"reason":"max_output_tokens"},"output":');
          if (fault === "unconfirmed arguments") {
            if (block.startsWith("event: response.function_call_arguments.done")
              || (block.startsWith("event: response.output_item.done") && block.includes("fc_original"))) return "";
            if (!block.startsWith("event: response.completed")) return block;
            const [header, body] = block.split("\ndata: ");
            const frame = JSON.parse(body);
            frame.response.output.pop();
            return header + "\ndata: " + JSON.stringify(frame);
          }
          if (!block.startsWith("event: response.function_call_arguments.delta")) return block;
          if (fault === "different item ID") return block.replace("fc_original", "fc_other");
          return fault === "missing argument delta" ? "" : block.replace("17}", "18}");
        });
        return { data: blocks.join("\n\n") };
      }
      if (n === 2) return sse(format, { calls: [call("rebuilt")] });
      return sse(format, { text: "写入完成。" });
    }, { mcpTools: [toolDef(name)], frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      writes.push([event.callId, event.arguments.value]);
      write({ mcpResult: { id: event.id, output: "saved", isError: false } });
    } });
    assert.deepEqual(writes, [["rebuilt", 17]]);
    assert.equal(result.end.type, "done");
    assert.equal(result.text, "写入完成。");
    assert.deepEqual(result.reconnects, [1, 0]);
    if (fault === "reported output limit") assert.equal(result.calls[0].reason, "length");
    else assert.equal(result.calls[0].terminal.incompleteItem, true);
  });
}

test("a matching terminal call confirms streamed arguments even without separate done events", async t => {
  const result = await run(t, (_, n) => {
    if (n > 1) return sse(format, { text: "时间已核对。" });
    const { data } = sse(format, { calls: [clock("confirmed")] });
    return { data: data.split("\n\n").filter(block => !block.includes(".done")).join("\n\n") };
  });
  assert.equal(result.end.type, "done");
  assert.deepEqual(result.reconnects, []);
  assert.equal(result.calls[0].terminal.incompleteItem, false);
  assert.ok(result.requests[1].input.some(item => item.type === "function_call_output" && item.call_id === "confirmed"));
});

for (const calls of [[], [clock("partial")]]) {
  test("zero retries stop an incomplete " + (calls.length ? "tool proposal" : "empty response") + " before repair", async t => {
    const result = await run(t, () => incomplete("", calls), { retries: 0 });
    assert.equal(result.end.code, "ai.agent_incomplete_response");
    assert.equal(result.requests.length, 1);
    assert.deepEqual(result.reconnects, []);
    assert.ok(!result.frames.some(event => event.type === "tool"));
  });
}

test("exhausted retries do not start another correction loop on an incomplete response", async t => {
  const result = await run(t, () => incomplete(""), { retries: 2 });
  assert.equal(result.end.code, "ai.agent_incomplete_response");
  assert.equal(result.requests.length, 3);
  assert.deepEqual(result.reconnects, [1, 2, 0]);
  assert.ok(result.frames.every(event => event.type !== "done"));
});

test("cancelling incomplete recovery keeps the visible draft and prevents another request", async t => {
  const result = await run(t, () => incomplete("可见草稿"), {
    frame(event, { cancel }) {
      if (event.type === "reconnecting" && event.attempt === 1) cancel();
    },
  });
  assert.equal(result.text, "可见草稿");
  assert.equal(result.requests.length, 1);
  assert.deepEqual(result.reconnects, [1]);
  assert.ok(result.frames.some(event => event.error_code === "ai.cancelled"));
  assert.ok(result.frames.every(event => event.type !== "done"));
});

test("an incomplete tool call is rebuilt without dispatching or replaying malformed arguments", async t => {
  const result = await run(t, (_, n) => {
    if (n === 1) return { data: incomplete("作废草稿", [clock("broken")]).data.replaceAll('"{}"', '"{"') };
    if (n === 2) return sse(format, { calls: [clock("valid")] });
    return sse(format, { text: "时间已核对。" });
  });
  assert.equal(result.end.type, "done");
  assert.equal(result.text, "时间已核对。");
  assert.deepEqual(result.reconnects, [1, 0]);
  assert.doesNotMatch(JSON.stringify(result.requests[1].input), /broken|作废草稿/);
  assert.deepEqual(result.frames.filter(event => event.type === "tool" && event.call.status === "running")
    .map(event => event.call.id), ["valid"]);
});

test("an incomplete summary retries its own segment without publishing a partial summary", async t => {
  const summary = "<summary>\n任务概览：审查日志\n当前状态：有证据 E4\n重要发现：字段为空\n下一步：回答\n需要保留的上下文：E4\n</summary>";
  const messages = [{ role: "user", content: "审查日志" }, { role: "assistant", content: "log ".repeat(4200) },
    { role: "user", content: "给出证据编号" }];
  const result = await run(t, ({ body }, n) => {
    if (body.tools?.length) return sse(format, { text: "E4" });
    return n === 1 ? incomplete("<summary>未核实") : sse(format, { text: summary });
  }, { messages, parameters: { max_tokens: 128 }, contextLimit: 11000 });
  assert.deepEqual(result.end, { type: "done", input_tokens: 36, output_tokens: 9 });
  assert.deepEqual(result.calls.map(call => call.summary), [true, true, false]);
  assert.deepEqual(result.reconnects, [1, 0]);
  assert.deepEqual(result.requests.map(body => body.max_output_tokens), [2750, 2750, 128]);
  assert.equal(result.frames.filter(event => event.type === "contextCompressed").length, 1);
  assert.match(JSON.stringify(result.requests.at(-1).input), /有证据 E4/);
  assert.doesNotMatch(JSON.stringify(result.requests.slice(1)), /未核实/);
  assert.equal(result.text, "E4");
});
