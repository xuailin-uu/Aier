import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const limits = body => Object.fromEntries(Object.entries(body).filter(([key]) =>
  ["max_output_tokens", "max_tokens", "max_completion_tokens"].includes(key)));
const model = "Qwen/Qwen3.8-Flash-Next";
const format = "responses";
async function run(t, options, respond) {
  const server = await provider(respond);
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    format, model, contextLimit: 1_000_000, parameters: {}, ...options,
  }));
  return { ...result, requests: server.requests.map(r => r.body), end: result.frames.at(-1),
    diagnostics: result.frames.filter(e => e.type === "diagnostic" && e.stage === "model" && e.outcome !== "started") };
}

for (const [protocol, name, parameters, expected] of [
  [format, model, {}, {}],
  ["chatCompletions", "compatible", {}, {}],
  ["chatCompletions", "gpt-5", {}, {}],
  ["anthropicMessages", "claude-fixture", {}, { max_tokens: 4096 }],
  ["anthropicMessages", "claude-opus-4-6", {}, { max_tokens: 16384 }],
  ["anthropicMessages", "claude-3-7-sonnet", {}, { max_tokens: 8192 }],
  [format, model, { max_tokens: 1 }, { max_output_tokens: 1 }],
  [format, model, { max_completion_tokens: 8192 }, { max_output_tokens: 8192 }],
  ["chatCompletions", "compatible", { max_completion_tokens: 789 }, { max_completion_tokens: 789 }],
  ["chatCompletions", "gpt-5", { max_tokens: 123 }, { max_completion_tokens: 123 }],
  ["anthropicMessages", "claude-fixture", { max_output_tokens: 256 }, { max_tokens: 256 }],
]) test(name + " " + protocol + " serializes only " + JSON.stringify(expected), async t => {
  const result = await run(t, { model: name, format: protocol, parameters }, () => sse(protocol, { text: "ok" }));
  assert.equal(result.end.type, "done", JSON.stringify(result.end));
  assert.deepEqual(result.requests.map(limits), [expected]);
  assert.equal(result.diagnostics[0].output_policy.limit, Object.values(expected)[0]);
});

for (const parameters of [{ max_tokens: 0 }, { max_tokens: -1 }, { max_tokens: 1.5 },
  { max_tokens: 12, max_output_tokens: 20 }, { max_tokens: Number.MAX_SAFE_INTEGER + 1 }]) {
  test("reject invalid or ambiguous limit " + JSON.stringify(parameters), async t => {
    const result = await run(t, { parameters }, () => sse(format, { text: "unexpected" }));
    assert.equal(result.end.code, "ai.agent_invalid_request");
    assert.equal(result.requests.length, 0);
  });
}

test("Qwen step 9 and 10 may both truncate and still finish with exactly one joined Python answer", async t => {
  const result = await run(t, {}, (_, n) => {
    if (n <= 8) return sse(format, { calls: [{ name: "current_datetime", args: {}, id: "clock" + n }] });
    const text = ["思路😀\n```python\ndef solve():", "def solve():\n    return 42", "return 42\n```"][n - 9];
    return sse(format, { text, truncated: n < 11 });
  });
  assert.equal(result.end.type, "done", JSON.stringify(result.end));
  assert.equal(result.text, "思路😀\n```python\ndef solve():\n    return 42\n```");
  assert.equal(result.requests.length, 11);
  assert.ok(result.requests.every(body => !Object.keys(limits(body)).length));
  assert.equal(result.frames.filter(e => e.type === "tool" && e.call.status === "completed").length, 8);
  assert.match(JSON.stringify(result.requests[10].input), /思路😀/);
  assert.deepEqual(result.diagnostics.slice(-3).map(e => e.output_policy), [
    { source: "provider_default", reason: "length", recovery: "continue_text" },
    { source: "provider_default", reason: "length", recovery: "continue_text" },
    { source: "provider_default", reason: "completed" },
  ]);
});

test("tool fragments never execute and only a valid regenerated tool call is admitted", async t => {
  const result = await run(t, { parameters: { max_output_tokens: 8192 } }, (_, n) => {
    if (n === 3) return sse(format, { text: "done" });
    const { data } = sse(format, { text: n === 1 ? "discard me" : "", truncated: n === 1,
      calls: [{ name: "current_datetime", id: n === 1 ? "fragment" : "valid", args: {} }] });
    return { data: n === 1 ? data.replaceAll('"{}"', '"{"') : data };
  });
  assert.equal(result.end.type, "done", JSON.stringify(result.end));
  assert.equal(result.text, "done");
  assert.equal(result.diagnostics[0].output_policy.recovery, "rebuild_tool");
  assert.doesNotMatch(JSON.stringify(result.requests[1].input), /fragment|discard me/);
  assert.deepEqual(result.requests.map(limits), Array(3).fill({ max_output_tokens: 8192 }));
  assert.equal(result.frames.filter(e => e.type === "tool" && e.call.status === "completed").length, 1);
});

test("a mismatched join keeps the partial text and cannot dispatch a continuation tool", async t => {
  const result = await run(t, {}, (_, n) => sse(format, n === 1 ? { text: "partial", truncated: true } :
    { text: "unverified", calls: [{ name: "current_datetime", id: "blocked", args: {} }] }));
  assert.equal(result.end.code, "ai.agent_continuation_mismatch");
  assert.equal(result.text, "partial");
  assert.ok(!result.frames.some(e => e.type === "tool"));
});

for (const [reason, code, count] of [["content_filter", "ai.content_filtered", 1],
  ["unknown", "ai.agent_incomplete_response", 1]]) {
  test("Responses distinguishes " + reason + " from length", async t => {
    const result = await run(t, {}, () => ({
      data: sse(format, { text: "partial", truncated: true }).data.replace('"max_output_tokens"', JSON.stringify(reason)),
    }));
    assert.equal(result.end.code, code);
    assert.equal(result.requests.length, count);
    assert.equal(result.text, "partial");
    assert.ok(!result.frames.some(frame => frame.type === "textSnapshot"));
    assert.doesNotMatch(JSON.stringify(result.diagnostics), /partial/);
  });
}

test("a nonmatching plain text continuation cannot be reported as a complete solution", async t => {
  const result = await run(t, {}, (_, n) => sse(format, n === 1
    ? { text: "A verified prefix", truncated: true } : { text: "An unrelated restart" }));
  assert.equal(result.end.code, "ai.agent_continuation_mismatch");
  assert.equal(result.text, "A verified prefix");
  assert.equal(result.requests.length, 2);
});

test("continuations obey the existing shared model-call budget", async t => {
  const result = await run(t, { runtimeParameters: { MAX_MODEL_CALLS: 1 } },
    () => sse(format, { text: "Keep this partial answer", truncated: true }));
  assert.equal(result.end.code, "ai.agent_step_limit");
  assert.equal(result.text, "Keep this partial answer");
  assert.equal(result.requests.length, 1);
});

test("structured output is rebuilt from scratch rather than spliced", async t => {
  const result = await run(t, { parameters: { text: { format: { type: "json_object" } } } },
    (_, n) => sse(format, n === 1 ? { text: '{"partial":', truncated: true } : { text: '{"complete":true}' }));
  assert.equal(result.text, '{"complete":true}');
  assert.equal(result.end.type, "done");
  assert.equal(result.diagnostics[0].output_policy.recovery, "retry_step");
  assert.doesNotMatch(JSON.stringify(result.requests[1].input), /partial/);
});

test("Messages uses the compatibility limit for a configured smaller context window", async t => {
  const result = await run(t, {
    format: "anthropicMessages", model: "claude-opus-4-6", contextLimit: 16000,
  }, () => sse("anthropicMessages", { text: "ok" }));
  assert.equal(result.end.type, "done");
  assert.deepEqual(result.requests.map(limits), [{ max_tokens: 4096 }]);
  assert.equal(result.diagnostics[0].output_policy.source, "protocol_default");
});
