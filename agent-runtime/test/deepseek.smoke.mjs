import assert from "node:assert/strict";
import test from "node:test";
import { bundled, config, provider, runSidecar, sse } from "./fixture.mjs";

const thinking = { thinking: { type: "enabled" }, reasoning_effort: "high" };
const chat = options => sse("chatCompletions", options);
const clock = id => ({ id, name: "current_datetime", args: {} });

// Exercise the official endpoint policy with the real bundled SDK. All HTTP
// requests are redirected to a loopback fixture before they leave the process.
async function run(t, respond, overrides = {}) {
  const server = await provider(respond);
  t.after(() => server.close());
  // Keep the SDK token estimator offline too. An unavailable vocabulary uses its local fallback.
  const shim = `const send = globalThis.fetch;
    globalThis.fetch = (url, init) => new URL(url).hostname === "tiktoken.pages.dev"
      ? Response.json({}) : send(${JSON.stringify(server.url)} + new URL(url).pathname, init);`;
  const command = [bundled[0], "--import", "data:text/javascript," + encodeURIComponent(shim), ...bundled.slice(1)];
  const result = await runSidecar(config("https://api.deepseek.com/v1", {
    model: "deepseek-v4-flash", contextLimit: 1_000_000, parameters: thinking, ...overrides,
  }), { command });
  const bodies = server.requests.map(request => request.body);
  return { ...result, bodies, limits: bodies.map(body => body.max_tokens) };
}

test("DeepSeek high thinking can finish beyond 4096 without a second request", async t => {
  const result = await run(t, ({ body }) => {
    const limited = body.max_tokens <= 4096;
    const completion_tokens = limited ? 4095 : 5120;
    const event = (delta, finish_reason = null) => ({ choices: [{ index: 0, delta, finish_reason }] });
    const frames = [
      event({ role: "assistant", reasoning_content: "private-fixture" }),
      event(limited ? {} : { content: "完整回复" }, limited ? "length" : "stop"),
      { choices: [], usage: { prompt_tokens: 25055, completion_tokens, total_tokens: 25055 + completion_tokens } },
    ];
    return { data: frames.map(frame => "data: " + JSON.stringify(frame) + "\n\n").join("") + "data: [DONE]\n\n" };
  });
  const receipt = result.frames.find(frame => frame.stage === "model" && frame.outcome === "completed");
  assert.deepEqual([receipt?.input_tokens, receipt?.output_tokens], [25055, 5120]);
  assert.deepEqual(result.limits, [undefined]);
  assert.equal(result.text, "完整回复");
  assert.deepEqual(result.bodies[0].thinking, thinking.thinking);
  assert.equal(result.bodies[0].reasoning_effort, "high");
  assert.equal(result.frames.at(-1).type, "done");
});

test("provider defaults survive a rejected tool batch and fresh step", async t => {
  const result = await run(t, (_, n) => n === 1 ? chat({ text: "残缺", truncated: true, calls: [clock("discard")] })
    : n === 2 ? chat({ calls: [clock("confirmed")] }) : chat({ text: "已完成" }));
  assert.deepEqual(result.limits, [undefined, undefined, undefined]);
  assert.equal(result.text, "已完成");
  assert.deepEqual(result.bodies[2].messages.filter(m => m.role === "tool").map(m => m.tool_call_id), ["confirmed"]);
  assert.doesNotMatch(JSON.stringify(result.bodies.slice(1).flatMap(body => body.messages.filter(m => m.role !== "system"))), /残缺|discard/);
});

test("DeepSeek thinking tool history survives SDK serialization without exposing reasoning in traces", async t => {
  const result = await run(t, (_, n) => {
    if (n > 1) return chat({ text: "已完成" });
    const delta = { role: "assistant", reasoning_content: "private-" };
    const start = { choices: [{ index: 0, delta, finish_reason: null }] };
    const reply = chat({ calls: [clock("time")] });
    return { data: "data: " + JSON.stringify(start) + "\n\n" +
      reply.data.replace('"role":"assistant"', '"reasoning_content":"fixture"') };
  }, { traceContents: true });
  assert.equal(result.bodies[1].messages.find(m => m.role === "assistant").reasoning_content, "private-fixture");
  assert.doesNotMatch(JSON.stringify(result.frames), /private-fixture/);
  assert.equal(result.text, "已完成");
});

for (const [name, overrides, expected] of [
  ["explicit max_tokens", { parameters: { ...thinking, max_tokens: 2048 } }, 2048],
  ["explicit max_output_tokens", { parameters: { max_output_tokens: 512 } }, 512],
  ["explicit max_completion_tokens", { parameters: { max_completion_tokens: 1024 } }, 1024],
  ["small context", { contextLimit: 32000 }, undefined],
  ["other endpoint", { baseUrl: "https://api.deepseek.com.example.invalid" }, undefined],
  ["other model", { model: "fixture-model" }, undefined],
  ["persistent length", {}, undefined],
]) test("DeepSeek bounded truncation with " + name, async t => {
  const result = await run(t, () => chat({ truncated: true }), { ...overrides, runtimeParameters: { RETRY_BASE_MS: 100 } });
  assert.deepEqual(result.limits, Array(4).fill(expected));
  assert.deepEqual(result.frames.filter(f => f.type === "reconnecting").map(f => f.attempt), [1, 2, 3, 0]);
  assert.equal(result.frames.at(-1).code, "ai.agent_output_limit");
});

test("missing finish_reason continues visible text without overriding output limits", async t => {
  const result = await run(t, (_, n) => n === 1
    ? { data: chat({ text: "部分" }).data.split("\n\n")[0] + "\n\n" } : chat({ text: "部分已补齐" }));
  assert.deepEqual(result.limits, [undefined, undefined]);
  assert.equal(result.text, "部分已补齐");
  assert.equal(result.frames.at(-1).type, "done");
});
