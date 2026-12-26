import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("the three Chat summary templates match the supplied instructions verbatim", () => {
  const reference = readFileSync(new URL("../../docs/ts-agent/Claudecode可迁移至该项目本地编程智能体核心系统提示词.md", import.meta.url), "utf8").replaceAll("\r\n", "\n");
  const templates = JSON.parse(readFileSync(new URL("../src/summary-prompts.json", import.meta.url), "utf8"));
  for (const [i, key] of ["common", "initial", "incremental"].entries()) {
    const section = reference.split("### 11." + (i + 1) + " ")[1];
    assert.equal(templates[key], section.split("```text\n")[1].split("\n```")[0]);
  }
});

function checkInstructions(instruction) {
  assert.ok(instruction.startsWith("Summarize the supplied historical data for continuation."));
  assert.ok(instruction.includes("exact evidence references (source and call)"));
  assert.ok(instruction.includes("任务概览：, 当前状态：, 重要发现：, 下一步：, 需要保留的上下文：."));
}

const summary = "<summary>\n任务概览：审查日志\n当前状态：有证据 E4\n重要发现：item_date 为空\n下一步：回答\n需要保留的上下文：E4\n</summary>";
const latest = "只用单行给出字段和证据编号";
const history = [{ role: "user", content: "E4 item_date 为空" }, { role: "assistant", content: "log ".repeat(4200) },
  { role: "user", content: latest }];
const format = "chatCompletions";

for (const format of ["responses", "chatCompletions", "anthropicMessages"]) {
  test(format + " measures the dispatched context and reports usage on the same snapshot", async t => {
    const server = await provider(() => sse(format, { text: "done" }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format, desktopMemory: true,
      messages: [{ role: "user", content: "Read this attachment.\nfile contents",
        contextParts: { system: 0, tools: 0, files: 12, chat: 14, memory: 0 } }],
    }), { frame(event, { write }) {
      if (event.type === "storage" && event.request.op === "memorySnapshot")
        write({ storageResult: { id: event.id, value: { text: "Use Chinese in project replies.", revision: "1:true" } } });
    } });
    assert.equal(result.frames.at(-1).type, "done");
    const receipts = result.frames.filter(frame => frame.type === "contextUsage");
    assert.ok(receipts.length >= 2);
    const before = receipts[0].context, after = receipts.at(-1).context;
    assert.deepEqual(before.breakdown, after.breakdown);
    assert.equal(before.input, undefined);
    assert.equal(after.input, 12);
    assert.equal(after.output, 3);
    assert.ok(before.breakdown.system > 0 && before.breakdown.tools > 0 && before.breakdown.memory > 0);
    assert.equal(before.breakdown.files, 12);
    assert.equal(before.breakdown.chat, 14);
    assert.equal(server.requests.length, 1);
    assert.ok(!JSON.stringify(server.requests[0].body).includes("desktopContextParts"));
    assert.ok(result.frames.indexOf(receipts[0]) < result.frames.findIndex(frame => frame.type === "delta"));
  });
}

for (const api of ["responses", "anthropicMessages"]) {
  test(`${api} sends the short Agent summary instructions to the provider`, async t => {
    const server = await provider(({ body }) => sse(api, { text: body.tools?.length ? "done" : summary }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: api, callSlot: 0, contextLimit: 11000, messages: history }));
    assert.equal(result.text, "done");
    assert.deepEqual(result.frames.filter(f => f.type === "modelCall").map(f => f.report.summary), [true, false]);
    const summaries = server.requests.filter(({ body }) => !body.tools?.length);
    assert.equal(summaries.length, 1);
    const key = api === "responses" ? "max_output_tokens" : "max_tokens";
    assert.equal(summaries[0].body[key], 2750);
    assert.equal(server.requests.at(-1).body[key], 128);
    const { instructions, system } = summaries[0].body;
    const instruction = api === "responses" ? instructions : system;
    checkInstructions(Array.isArray(instruction) ? instruction.map(item => item.text).join("\n") : instruction);
  });
}

test("T09 preserves the latest request, early evidence and a complete tool batch across compression", async t => {
  const server = await provider(({ body }) => {
    const messages = body.messages;
    if (!body.tools?.length) {
      checkInstructions(messages[0].content);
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

test("T09 continues with the current request when an incomplete summary is rejected", async t => {
  const server = await provider(({ body }) => {
    if (!body.tools?.length) return sse(format, { text: "<summary>incomplete</summary>" });
    assert.equal(body.messages.at(-1).content, latest);
    assert.doesNotMatch(JSON.stringify(body.messages), /<summary>incomplete/);
    return sse(format, { text: "只交付已核实内容" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { contextLimit: 11000, messages: history }));
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, "只交付已核实内容");
  assert.ok(result.frames.some(frame => frame.error_code === "ai.context_compression_invalid_output"));
  assert.ok(!result.frames.some(frame => frame.type === "contextCompressed"));
  assert.equal(server.requests.length, 2);
});

test("a provider context rejection retries with a smaller input and the exact current request", async t => {
  const server = await provider(({ body }, n) => {
    assert.equal(body.messages.at(-1).content, latest);
    if (n === 1) return { status: 400, data: JSON.stringify({ error: { code: "context_length_exceeded" } }) };
    assert.doesNotMatch(JSON.stringify(body.messages), /previous conversation marker/);
    return sse(format, { text: "继续当前请求" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    messages: [{ role: "user", content: "previous conversation marker" },
      { role: "assistant", content: "historic answer" }, { role: "user", content: latest }],
  }));
  assert.equal(result.text, "继续当前请求");
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(server.requests.length, 2);
});

test("an unavailable memory projection does not prevent the model from using the current request", async t => {
  const server = await provider(() => sse(format, { text: "继续" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { desktopMemory: true }), {
    frame(event, { write }) {
      if (event.type === "storage" && event.request.op === "memorySnapshot") {
        write({ storageResult: { id: event.id, error: "ai.agent_memory_unavailable" } });
      }
    },
  });
  assert.equal(result.text, "继续");
  assert.ok(result.frames.some(frame => frame.error_code === "ai.agent_memory_unavailable"));
  assert.equal(result.frames.at(-1).type, "done");
});

test("T09 summarizes retired batches within one user turn and never replays their tools", async t => {
  const name = "mcp__fixture__log";
  let decisions = 0;
  const summaries = [];
  const server = await provider(({ body }) => {
    if (!body.tools?.length) {
      checkInstructions(body.messages[0].content);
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

test("a host conversation summary is merged on the first graph compaction", async t => {
  const server = await provider(({ body }) => {
    if (body.tools?.length) return sse(format, { text: "done" });
    checkInstructions(body.messages[0].content);
    const [prior, records] = body.messages.at(-1).content.split("New records:\n");
    assert.ok(prior.includes("host-summary-marker"));
    assert.ok(!records.includes("host-summary-marker"));
    return sse(format, { text: summary });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { hasConversationSummary: true, contextLimit: 11000,
    messages: [{ role: "user", content: "host-summary-marker" }, { role: "assistant", content: "Loaded." }, ...history] }));
  assert.equal(result.text, "done");
  assert.ok(server.requests.length >= 2);
});

test("static timezone stays private until the clock tool uses its per-run context", async t => {
  const timezone = "Pacific/Chatham";
  const server = await provider(({ body }, n) => {
    if (n === 1) {
      assert.ok(!JSON.stringify(body).includes(timezone));
      return sse(format, { calls: [{ id: "clock", name: "current_datetime", args: {} }] });
    }
    assert.equal(JSON.parse(body.messages.at(-1).content).timezone, timezone);
    return sse(format, { text: "done" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { project: {
    tempDirectory: process.cwd(), context: "fixture rules", timezone, writable: false,
  } }));
  assert.equal(result.text, "done");
});


test("a summary accepts 105 seconds before the first event", { skip: process.env.TOOLBOX_LONG_SUMMARY_TEST !== "1" }, async t => {
  const server = await provider(async ({ body }) => {
    if (body.tools?.length) return sse(format, { text: "done" });
    await new Promise(resolve => setTimeout(resolve, 105000));
    return sse(format, { text: summary });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { contextLimit: 11000, messages: history }), { timeoutMs: 145000 });
  assert.equal(result.text, "done");
  assert.equal(server.requests.length, 2);
  assert.ok(result.timings.terminal >= 105000);
});

test("a failed second summary segment keeps verified progress and the next graph step resumes it", async t => {
  let mainCalls = 0;
  const attempts = [];
  const server = await provider(({body}) => {
    if (!body.tools?.length) {
      attempts.push(body.messages.at(-1).content);
      return sse(format, { text: attempts.length === 2 ? "<summary>invalid</summary>" : summary });
    }
    mainCalls++;
    return sse(format, mainCalls === 1 ?
      {calls:[{name:"current_datetime",id:"clock",args:{timezone:"UTC"}}]} : {text:"done"});
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    contextLimit: 11000,
    messages: [{role:"user", content:"SOURCE_HEAD"}, {role:"assistant", content:"log ".repeat(9200)}, {role:"user", content:latest}],
  }));
  assert.equal(result.text, "done");
  assert.equal(mainCalls, 2);
  assert.ok(attempts.length >= 3);
  assert.match(attempts[0], /SOURCE_HEAD/);
  assert.ok(attempts[2].includes(summary));
  assert.ok(!attempts[2].includes("SOURCE_HEAD"));
  assert.ok(result.frames.some(frame => frame.type === "contextCompressed"));
  assert.equal(result.frames.filter(frame => frame.type === "tool" && frame.call.status === "completed").length, 1);
});

test("required directory rules are never silently omitted to fit the current model window", async t => {
  const server = await provider(() => sse(format, { text: "unexpected" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    desktopMemory: true,
    contextLimit: 8192,
    project: { context: "Selected project.", tempDirectory: "/tmp", timezone: "UTC", writable: true },
  }), { frame(event, { write }) {
    if (event.type !== "storage") return;
    const response = event.request.op === "directoryRules" ? "必要项目规则".repeat(2000)
      : event.request.op === "memorySnapshot" ? { text: "", revision: "1" } : null;
    write({ storageResult: { id: event.id, value: response } });
  } });
  assert.equal(result.frames.at(-1)?.code, "ai.agent_project_rules_exceed_context");
  assert.equal(server.requests.length, 0);
});

for (const [contextFromModelProfile, contextLimit, expected] of [[true, 1_000_000, 128_000], [false, 32_000, 32_000]]) {
  test("the dispatched Agent uses the configured or native SDK window " + expected, async t => {
    const server = await provider(() => sse(format, { text: "ok" }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, {
      model: "gpt-4o", contextFromModelProfile, contextLimit,
    }));
    assert.equal(result.text, "ok");
    const context = result.frames.find(frame => frame.type === "contextUsage").context;
    assert.equal(context.contextLimit, expected);
    assert.equal(server.requests[0].body.max_tokens, 128);
  });
}
