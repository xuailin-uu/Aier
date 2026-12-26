import assert from "node:assert/strict";
import { test } from "node:test";
import { budgetFailure } from "../dist/test-modules/protocol.js";
import { bundled, config, provider, runSidecar, sse } from "./fixture.mjs";

test("G03 model admission records exact thresholds in a fixed order", () => {
  const limits = [
    { dimension: "model_calls", used: 24, limit: 24 },
    { dimension: "input_tokens", used: 120001, limit: 120000 },
    { dimension: "output_tokens", used: 10000, limit: 10000 },
  ];
  assert.equal(budgetFailure(limits.map(entry => ({ ...entry, used: entry.limit - 1 }))), undefined);
  for (const entry of limits) assert.deepEqual(budgetFailure([entry]).budget, [entry]);
  assert.deepEqual(budgetFailure(limits).budget, limits);
});

async function bashTrial(t, choose) {
  const fake = await provider((_request, round) => choose(round));
  t.after(() => fake.close());
  let dispatched = 0;
  const { frames } = await runSidecar(config(fake.url), {
    command: [...bundled, "--swe-bench-bash-only"],
    frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      dispatched++;
      write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "ok", exitCode: 0, truncated: false }), isError: false } });
    },
  });
  return { dispatched, requests: fake.requests.length, terminal: frames.find(frame => frame.type === "error") };
}

for (const [input, output, dimensions] of [
  [120000, 3, ["input_tokens"]],
  [12, 10000, ["output_tokens"]],
  [120000, 10000, ["input_tokens", "output_tokens"]],
]) {
  test("G03 real runtime stops before the next provider request for " + dimensions.join(" and "), async t => {
    const result = await bashTrial(t, () => ({
      data: sse("chatCompletions", { calls: [{ id: "tool-1", name: "execute", args: { command: "pwd" } }] }).data
        .replace('"prompt_tokens":12', `"prompt_tokens":${input}`)
        .replace('"completion_tokens":3', `"completion_tokens":${output}`)
        .replace('"total_tokens":15', `"total_tokens":${input + output}`),
    }));
    assert.equal(result.requests, 1);
    assert.equal(result.dispatched, 1);
    assert.equal(result.terminal.code, "ai.agent_step_limit");
    assert.deepEqual(result.terminal.budget.map(hit => hit.dimension), dimensions);
  });
}

test("G03 real runtime never dispatches tool 21", async t => {
  const result = await bashTrial(t, round =>
    sse("chatCompletions", { calls: Array.from({ length: 3 }, (_, i) => ({
      id: `tool-${round}-${i}`, name: "execute", args: { command: "pwd" },
    })) }));
  assert.equal(result.dispatched, 20);
  assert.equal(result.terminal.code, "ai.agent_step_limit");
  assert.deepEqual(result.terminal.budget, [{ dimension: "tool_dispatches", used: 20, limit: 20 }]);
});

test("G03 real runtime includes retry requests in the 24-call limit", async t => {
  const result = await bashTrial(t, round => round % 2 ? ({
    status: 503,
    headers: { "content-type": "application/json", "retry-after": "0" },
    data: JSON.stringify({ error: { message: "Transient fixture failure", code: "server_error" } }),
  }) : sse("chatCompletions", { calls: [{ id: `tool-${round}`, name: "execute", args: { command: `echo ${round}` } }] }));
  assert.equal(result.requests, 24);
  assert.equal(result.dispatched, 12);
  assert.deepEqual(result.terminal.budget, [{ dimension: "model_calls", used: 24, limit: 24 }]);
});

test("G06 a fresh runtime asks its host before spending the last original request", async t => {
  const fake = await provider(() => sse("chatCompletions", {
    calls: [{ id: "recovered", name: "execute", args: { command: "pwd" } }],
  }));
  t.after(() => fake.close());
  let reservations = 0;
  let tools = 0;
  const { frames } = await runSidecar({ ...config(fake.url), benchmarkBudget: {
    modelCalls: 23, toolDispatches: 19, inputTokens: 1900, outputTokens: 101,
  } }, {
    command: [...bundled, "--swe-bench-bash-only"],
    frame(event, { write }) {
      if (event.type === "storage") {
        assert.deepEqual(event.request, { op: "admit", kind: "model" });
        assert.equal(fake.requests.length, 0);
        reservations++;
        write({ storageResult: { id: event.id, value: 24 } });
      } else if (event.type === "sandboxRequest") {
        tools++;
        write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "/testbed", exitCode: 0, truncated: false }), isError: false } });
      }
    },
  });
  assert.equal(reservations, 1);
  assert.equal(tools, 1);
  assert.equal(fake.requests.length, 1);
  assert.deepEqual(frames.find(frame => frame.type === "error").budget,
    [{ dimension: "model_calls", used: 24, limit: 24 }]);
});

test("G06 a recovered token cap stops before admission and provider dispatch", async t => {
  const fake = await provider(() => sse("chatCompletions", { text: "must never be requested" }));
  t.after(() => fake.close());
  const { frames } = await runSidecar({ ...config(fake.url), benchmarkBudget: {
    modelCalls: 1, toolDispatches: 0, inputTokens: 120000, outputTokens: 4,
  } }, { command: [...bundled, "--swe-bench-bash-only"] });
  assert.equal(fake.requests.length, 0);
  assert.equal(frames.some(frame => frame.type === "storage"), false);
  assert.deepEqual(frames.find(frame => frame.type === "error").budget,
    [{ dimension: "input_tokens", used: 120000, limit: 120000 }]);
});


test("completion-driven development meters activity beyond the fixed thresholds", async t => {
  const fake = await provider((_request, round) => round < 27 ? {
    data: sse("chatCompletions", {
      calls: [{ id: `continued-${round}`, name: "execute", args: { command: "pwd" } }],
    }).data.replace('"prompt_tokens":12', '"prompt_tokens":6000')
      .replace('"completion_tokens":3', '"completion_tokens":450')
      .replace('"total_tokens":15', '"total_tokens":6450'),
  } : sse("chatCompletions", { text: "finished" }));
  t.after(() => fake.close());
  let reservations = 0;
  let tools = 0;
  const { frames } = await runSidecar({ ...config(fake.url), developmentUsage: {
    modelCalls: 5, toolDispatches: 4, inputTokens: 10, outputTokens: 2,
  } }, {
    command: [...bundled, "--swe-bench-bash-only"],
    frame(event, { write }) {
      if (event.type === "storage") {
        assert.deepEqual(event.request, { op: "admit", kind: "model" });
        reservations++;
        write({ storageResult: { id: event.id, value: reservations + 5 } });
      } else if (event.type === "sandboxRequest") {
        tools++;
        write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "/testbed", exitCode: 0, truncated: false }), isError: false } });
      }
    },
  });
  assert.ok(reservations > 24);
  assert.equal(reservations, fake.requests.length);
  assert.ok(tools > 20);
  const terminal = frames.find(frame => frame.type === "done");
  assert.ok(terminal?.input_tokens > 120000 && terminal?.output_tokens > 10000);
});
