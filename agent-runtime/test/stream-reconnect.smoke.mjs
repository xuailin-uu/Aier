import assert from "node:assert/strict";
import { mkdtemp, appendFile, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const format = "chatCompletions";
const draft = "修改已保存。\n验证";
const continuation = "验证结果通过。";
const complete = "修改已保存。\n验证结果通过。";
const reconnects = result => result.frames.filter(frame => frame.type === "reconnecting").map(frame => frame.attempt);

function cutOff(text, { abrupt = false } = {}) {
  const data = sse(format, { text }).data.split("\n\n")[0] + "\n\n";
  // With an advertised body longer than the bytes we write, closing the socket
  // is a transport error. Without it, the SSE stream simply lacks its end event.
  return abrupt ? { data, headers: { "content-length": String(Buffer.byteLength(data) + 100) } } : { data };
}

test("a dropped HTTP body continues the visible draft with exponential backoff and keeps the prior write receipt", async t => {
  const directory = await mkdtemp(path.join(tmpdir(), "agent-stream-reconnect-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const filename = path.join(directory, "effects.txt");
  const name = "mcp__fixture__append";
  const times = [];
  const server = await provider((_request, n) => {
    times.push(performance.now());
    if (n === 1) return sse(format, { calls: [{ id: "confirmed-write", name, args: { value: 17 } }] });
    if (n === 2) return cutOff(draft, { abrupt: true });
    if (n === 3) return { status: 503, data: "{}" };
    return sse(format, { text: continuation });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    mcpTools: [toolDef(name)], runtimeParameters: { MODEL_RETRIES: 2, RETRY_BASE_MS: 100 },
  }), { async frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    await appendFile(filename, "17\n");
    write({ mcpResult: { id: event.id, output: "confirmed-file-receipt", isError: false } });
  } });

  assert.equal(await readFile(filename, "utf8"), "17\n");
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, complete);
  assert.deepEqual(reconnects(result), [1, 2, 0]);
  assert.equal(server.requests.length, 4);
  assert.ok(times[2] - times[1] >= 100, JSON.stringify(times));
  assert.ok(times[3] - times[2] >= 200, JSON.stringify(times));
  for (const { body } of server.requests.slice(2)) {
    assert.ok(body.messages.some(message => message.role === "tool" && message.tool_call_id === "confirmed-write"
      && message.content.includes("confirmed-file-receipt")));
    assert.ok(body.messages.some(message => message.role === "assistant" && message.content?.includes(draft)));
    assert.equal(body.model, "fixture-model");
  }
});

for (const protocol of ["responses", "chatCompletions"]) {
  test(protocol + " reconnects when the first SSE data frame is truncated", async t => {
    const server = await provider((_, n) => n === 1
      ? { data: 'data: {"type":"respon' } : sse(protocol, { text: complete }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: protocol, callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(result.frames.at(-1).type, "done");
    assert.equal(result.text, complete);
    assert.deepEqual(reconnects(result), [1, 0]);
    assert.equal(result.frames.find(f => f.type === "modelCall").report.error, "ai.agent_missing_end");
  });

  test(protocol + " recovers a partial SSE JSON frame after visible text", async t => {
    const server = await provider((_, n) => {
      if (n > 1) return sse(protocol, { text: continuation });
      const prefix = protocol === "responses" ? sse(protocol, { text: draft }).data.split("event: response.completed")[0]
        : cutOff(draft).data;
      return { data: prefix + 'data: {"type":"respon' };
    });
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: protocol, callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(result.frames.at(-1).type, "done");
    assert.equal(result.text, complete);
    assert.deepEqual(reconnects(result), [1, 0]);
    assert.equal(result.frames.find(f => f.type === "modelCall").report.error, "ai.agent_missing_end");
  });
}

test("a missing SSE end keeps the visible draft when the user stops during backoff", async t => {
  const server = await provider(() => cutOff(draft));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url), { frame(event, { cancel }) {
    if (event.type === "reconnecting" && event.attempt > 0) cancel();
  } });
  assert.equal(result.text, draft);
  assert.deepEqual(reconnects(result), [1]);
  assert.equal(server.requests.length, 1);
  assert.ok(result.frames.some(frame => frame.type === "diagnostic" && frame.error_code === "ai.cancelled"));
  assert.ok(result.frames.every(frame => frame.type !== "done"));
});

test("interrupted reasoning is left out of the retried request", async t => {
  const reasoning = "unfinished-reasoning-fixture";
  const server = await provider((_request, n) => {
    if (n > 1) return sse(format, { text: "已完成。" });
    const { data } = cutOff(reasoning);
    return { data: data.replace('"content":', '"reasoning_content":') };
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 },
  }));

  assert.ok(result.frames.some(frame => frame.type === "reasoning" && frame.text === reasoning));
  assert.equal(result.text, "已完成。");
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(server.requests.length, 2);
  assert.doesNotMatch(JSON.stringify(server.requests[1].body.messages), /unfinished-reasoning-fixture/);
  assert.deepEqual(reconnects(result), [1, 0]);
});

test("a continuation without the matching suffix cannot change the visible draft", async t => {
  const server = await provider((_request, n) => n === 1
    ? cutOff(draft) : sse(format, { text: "这段内容没有衔接。" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 },
  }));
  assert.equal(result.text, draft);
  assert.equal(result.frames.at(-1).code, "ai.agent_continuation_mismatch");
  assert.equal(server.requests.length, 2);
  assert.deepEqual(reconnects(result), [1, 0]);
});

test("a tool proposal during text continuation never reaches the host", async t => {
  const name = "mcp__fixture__append";
  const server = await provider((_request, n) => n === 1 ? cutOff(draft) : sse(format, {
    text: continuation, calls: [{ id: "repeated-write", name, args: { value: 17 } }],
  }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    mcpTools: [toolDef(name)], runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 },
  }), { frame(event, { write }) {
    if (event.type === "mcpRequest") write({ mcpResult: { id: event.id, output: "unexpected side effect", isError: false } });
  } });
  assert.equal(result.text, draft);
  assert.equal(result.frames.at(-1).code, "ai.agent_continuation_mismatch");
  assert.ok(result.frames.every(frame => frame.type !== "mcpRequest"));
  assert.equal(server.requests.length, 2);
});

test("zero model retries keep the partial draft without resending a request", async t => {
  const server = await provider(() => cutOff(draft));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { runtimeParameters: { MODEL_RETRIES: 0 } }));
  assert.equal(result.text, draft);
  assert.equal(result.frames.at(-1).code, "ai.agent_missing_end");
  assert.equal(server.requests.length, 1);
  assert.deepEqual(reconnects(result), []);
});

test("rebuilding a cut-off tool call reuses a confirmed write and still runs new work", async t => {
  const directory = await mkdtemp(path.join(tmpdir(), "agent-stream-reconnect-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const filename = path.join(directory, "effects.txt");
  const name = "mcp__fixture__append";
  const append = (id, value) => ({ id, name, args: { value } });
  const server = await provider((_request, n) => {
    if (n === 1) return sse(format, { calls: [append("confirmed", 17)] });
    if (n === 2) {
      const event = sse(format, { calls: [append("incomplete", 18)] }).data.split("\n\n")[0];
      const chunk = JSON.parse(event.slice("data: ".length));
      chunk.choices[0].delta.tool_calls[0].function.arguments = '{"value":';
      return { data: "data: " + JSON.stringify(chunk) + "\n\n" };
    }
    if (n === 3) return sse(format, { calls: [append("regenerated-confirmed", 17), append("pending", 18)] });
    if (n === 4) return sse(format, { calls: [append("normal-repeat", 17)] });
    return sse(format, { text: "完成。" });
  });
  t.after(() => server.close());
  const dispatched = [];
  const result = await runSidecar(config(server.url, {
    mcpTools: [toolDef(name)], runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 },
  }), { async frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    dispatched.push(event.callId);
    await appendFile(filename, event.arguments.value + "\n");
    write({ mcpResult: { id: event.id, output: "receipt-for-" + event.callId, isError: false } });
  } });

  assert.equal(await readFile(filename, "utf8"), "17\n18\n17\n");
  assert.deepEqual(dispatched, ["confirmed", "pending", "normal-repeat"]);
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, "完成。");
  assert.deepEqual(reconnects(result), [1, 0]);
  assert.equal(server.requests.length, 5);
  const toolResults = server.requests[3].body.messages.filter(message => message.role === "tool");
  assert.ok(toolResults.some(message => message.tool_call_id === "regenerated-confirmed"
    && message.content.includes("receipt-for-confirmed")));
  assert.ok(toolResults.some(message => message.tool_call_id === "pending"
    && message.content.includes("receipt-for-pending")));
});

test("a timeout after reconnect preserves the draft and ends the retry window", async t => {
  const server = await provider(async (_request, n) => {
    if (n === 1) return cutOff(draft);
    await new Promise(resolve => setTimeout(resolve, 1500));
    return sse(format, { text: continuation });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    runtimeParameters: { MODEL_RETRIES: 2, RETRY_BASE_MS: 100, MODEL_TIMEOUT_S: 1 },
  }));
  assert.equal(result.frames.at(-1).code, "ai.agent_timeout");
  assert.equal(result.text, draft);
  assert.deepEqual(reconnects(result), [1, 0]);
  assert.equal(server.requests.length, 2);
});

for (const terminalFormat of ["anthropicMessages", "responses"]) {
  test(terminalFormat + " commits a terminal response even when the HTTP body closes early", async t => {
    const data = sse(terminalFormat, { text: complete }).data;
    const server = await provider(() => ({ data, headers: { "content-length": String(Buffer.byteLength(data) + 100) } }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: terminalFormat }));
    assert.equal(result.frames.at(-1).type, "done");
    assert.equal(result.text, complete);
    assert.equal(server.requests.length, 1);
    assert.deepEqual(reconnects(result), []);
  });
}

test("a failed write receipt during recovery requires readback instead of repeating the write", async t => {
  const directory = await mkdtemp(path.join(tmpdir(), "agent-stream-reconnect-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const filename = path.join(directory, "effects.txt");
  const name = "mcp__fixture__append";
  const server = await provider((_request, n) => {
    if (n === 2) return cutOff("");
    if (n === 1 || n === 3 || n === 4) {
      return sse(format, { calls: [{ id: n === 1 ? "uncertain" : "reissued-" + n, name, args: { value: 17 } }] });
    }
    return sse(format, { text: "原写入需要核验。" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    mcpTools: [toolDef(name)], runtimeParameters: { MODEL_RETRIES: 1, RETRY_BASE_MS: 100 },
  }), { async frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    await appendFile(filename, "17\n");
    write({ mcpResult: { id: event.id, output: "Lost the target receipt after dispatch", isError: true } });
  } });
  assert.equal(await readFile(filename, "utf8"), "17\n");
  assert.equal(result.frames.at(-1).type, "done");
  assert.deepEqual(reconnects(result), [1, 0]);
  assert.equal(server.requests.length, 5);
  for (const attempt of [3, 4]) {
    const receipt = server.requests[attempt].body.messages.find(message => message.tool_call_id === "reissued-" + attempt);
    assert.match(receipt?.content ?? "", /ai\.agent_operation_uncertain.*read-only tool/);
  }
});
