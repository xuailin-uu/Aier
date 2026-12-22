import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const generationConfig = { maxOutputTokens: 192, topK: 5, thinkingConfig: { includeThoughts: false } };

function geminiText(text) {
  const candidates = [{ content: { parts: [{ text }] }, finishReason: "STOP" }];
  return { data: "data: " + JSON.stringify({ candidates }) + "\n\n" };
}

test("a delegated Gemini model sends the selected native generation configuration", async t => {
  const parent = await provider((_, n) => sse("chatCompletions", n === 1 ? {
    calls: [{ id: "child", name: "task", args: {
      subagent_type: "context-reader", description: "Read the supplied facts.",
    } }],
  } : { text: "done" }));
  t.after(() => parent.close());
  const child = await provider(() => geminiText("A verified fact."));
  t.after(() => child.close());

  const usage = { model: 0, tool: 0 };
  const result = await runSidecar(config(parent.url, {
    session: { thread: randomUUID(), task: randomUUID(), resume: false },
    delegationModels: {
      light: {
        model: "gemini-child", baseUrl: child.url, apiKey: "fixture-child", format: "gemini",
        contextLimit: 16000, parameters: {
          max_tokens: 128, temperature: 0, generationConfig, cachedContent: "unrelated-cache",
        },
      },
    },
  }), { frame(event, { write }) {
    if (event.type !== "storage") return;
    const request = event.request;
    const value = request.op === "admit" ? ++usage[request.kind] : null;
    write({ storageResult: { id: event.id, value } });
  } });

  assert.equal(result.text, "done");
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(child.requests.length, 1);
  assert.deepEqual(child.requests[0].body.generationConfig, { temperature: 0, ...generationConfig });
  assert.equal(child.requests[0].body.cachedContent, undefined);
  const childPolicy = result.frames.find(frame => frame.type === "diagnostic"
    && frame.stage === "model" && frame.outcome === "completed" && frame.output_policy?.limit === 192);
  assert.ok(childPolicy, "the model output policy must use the actual Gemini limit");
});

test("Gemini rejects a nonpositive native output limit before dispatch", async t => {
  const server = await provider(() => geminiText("unexpected"));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    format: "gemini", parameters: { generationConfig: { maxOutputTokens: 0 } },
  }));
  assert.equal(result.frames.at(-1)?.code, "ai.agent_invalid_request");
  assert.equal(server.requests.length, 0);
});


for (const unavailable of [false, true]) {
  test("falling back to the parent model has a receipt only for an unavailable selection, unavailable=" + unavailable, async t => {
    const format = "anthropicMessages";
    const server = await provider((request, n) => {
      if (n === 1) return sse(format, { calls: [{ name: "task", id: "reader", args: {
        subagent_type: "context-reader", description: "Read the supplied facts.",
      } }] });
      return sse(format, { text: n === 2 ? "A verified fact." : "done" });
    });
    t.after(() => server.close());
    const usage = { model: 0, tool: 0 };
    const result = await runSidecar(config(server.url, {
      model: "claude-opus-4-6", format, contextLimit: 128000,
      parameters: { temperature: 0 },
      session: { thread: randomUUID(), task: randomUUID(), resume: false },
      unavailableDelegationModels: unavailable ? ["light"] : undefined,
    }), { frame(event, { write }) {
      if (event.type !== "storage") return;
      const request = event.request;
      write({ storageResult: { id: event.id, value: request.op === "admit" ? ++usage[request.kind] : null } });
    } });

    assert.equal(result.frames.at(-1)?.type, "done");
    const receipt = result.frames.find(event => event.type === "tool" && event.call.name === "task" && event.call.id.startsWith("subagent:")
      && event.call.status === "completed");
    assert.ok(receipt);
    assert.equal(receipt.call.output.includes("已选协作模型不可用"), unavailable);
    assert.ok(receipt.call.output.includes("A verified fact."));
    assert.equal(server.requests.length, 3);
    for (const { body } of server.requests) {
      assert.equal(body.model, "claude-opus-4-6");
      assert.equal(body.max_tokens, 16384);
      assert.equal(body.temperature, 0);
    }
    assert.equal(JSON.stringify(server.requests[2].body).includes("已选协作模型不可用"), unavailable);
  });
}
