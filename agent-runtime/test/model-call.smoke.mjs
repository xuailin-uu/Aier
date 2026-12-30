import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

test("one safe call receipt per real Responses attempt, including rejected retries", async t => {
  const server = await provider((_, attempt) => {
    if (attempt === 1) return { status: 429, data: JSON.stringify({ error: { message: "test-secret" } }) };
    const response = sse("responses", { text: "private reply" });
    response.data = response.data.replace('"total_tokens":15', '"total_tokens":15,"input_tokens_details":{"cached_tokens":8,"cache_write_tokens":2}');
    return response;
  });
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url, { format: "responses", callSlot: 0 }));
  assert.equal(text, "private reply");
  const calls = frames.filter(frame => frame.type === "modelCall").map(frame => frame.report);
  assert.equal(calls.length, server.requests.length);
  assert.deepEqual(calls.map(c => c.status), [429, 200]);
  assert.equal(calls[0].error, "ai.rate_limited");
  assert.equal(calls[0].firstTokenMs, undefined);
  assert.equal(calls[1].slot, 0);
  assert.equal(calls[1].reason, "completed");
  assert.equal(calls[1].input, 12);
  assert.equal(calls[1].output, 3);
  assert.equal(calls[1].cacheRead, 8);
  assert.equal(calls[1].cacheCreation, 2);
  assert.ok(calls[1].firstTokenMs >= 0 && calls[1].firstTokenMs <= calls[1].durationMs);
  assert.doesNotMatch(JSON.stringify(calls), /test-secret|private reply|127\.0\.0\.1/);
  assert.ok(server.requests.every(r => !JSON.stringify(r.body).includes("callSlot")));
});

for (const format of ["chatCompletions", "anthropicMessages", "gemini"]) {
  test(format + " preserves provider input units, cache reads and explicit zero writes", async t => {
    const server = await provider(() => {
      if (format === "gemini") return { data: "data: " + JSON.stringify({
        candidates: [{ content: { parts: [{ text: "done" }] }, finishReason: "STOP" }],
        usageMetadata: { promptTokenCount: 12, candidatesTokenCount: 3, totalTokenCount: 15, cachedContentTokenCount: 8 },
      }) + "\n\n" };
      const response = sse(format, { text: "done" });
      response.data = response.data
        .replace('"input_tokens":12', '"input_tokens":12,"cache_read_input_tokens":8,"cache_creation_input_tokens":0')
        .replace('"total_tokens":15', '"total_tokens":15,"prompt_tokens_details":{"cached_tokens":8,"cache_write_tokens":0}');
      return response;
    });
    t.after(() => server.close());
    const { frames, text } = await runSidecar(config(server.url, { format, callSlot: 0 }));
    assert.equal(text, "done");
    const [call] = frames.filter(f => f.type === "modelCall").map(f => f.report);
    assert.equal(call.input, 12);
    assert.equal(call.cacheRead, 8);
    assert.equal(call.cacheCreation, format === "gemini" ? undefined : 0);
    assert.equal(call.output, 3);
  });
}

for (const [format, counts, expected] of [
  ["chatCompletions", { prompt_cache_hit_tokens: 8, prompt_cache_miss_tokens: 4 }, [8, undefined]],
  ["chatCompletions", { cache_read_input_tokens: 8, cache_creation_input_tokens: 2 }, [8, 2]],
  ["responses", { input_tokens_details: { cached_tokens: 7,
    cache_write_tokens_details: { ttl_30m_tokens: 3, ttl_12h_tokens: 2 } } }, [7, 5]],
  ["anthropicMessages", { cache_read_input_tokens: 8,
    cache_creation: { ephemeral_5m_input_tokens: 3, ephemeral_1h_input_tokens: 2 } }, [8, 5]],
  ["anthropicMessages", { cache_creation_input_tokens: 0,
    cache_creation: { ephemeral_5m_input_tokens: 3 } }, [undefined, 0]],
]) {
  test(format + " reports explicit cache counters from " + Object.keys(counts).join(", "), async t => {
    const server = await provider(() => {
      const response = sse(format, { text: "done" });
      response.data = response.data.replace('"usage":{', '"usage":{' + JSON.stringify(counts).slice(1, -1) + ',');
      return response;
    });
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url, { format, callSlot: 0 }));
    const calls = frames.filter(f => f.type === "modelCall").map(f => f.report);
    assert.deepEqual(calls.map(c => [c.input, c.output, c.cacheRead, c.cacheCreation]), [[12, 3, ...expected]]);
  });
}

test("Responses records the original terminal signals without saving arbitrary reasons or answer text", async t => {
  for (const [raw, detail] of [[null, "missing"], ["custom-secret", "other"], ["max_output_tokens", "max_output_tokens"]]) {
    const server = await provider((_, n) => {
      if (n > 1) return sse("responses", { text: "answer finished" });
      const stream = sse("responses", { text: "private\nanswer", truncated: true });
      return { data: stream.data.replace('{"reason":"max_output_tokens"}', JSON.stringify(raw && { reason: raw })) };
    });
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: "responses", callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(result.text, "private\nanswer finished");
    const reports = result.frames.filter(f => f.type === "modelCall").map(f => f.report);
    assert.deepEqual(reports[0].terminal, { event: "response.incomplete", status: "incomplete", reason: detail,
      messages: 1, multiline: true, incompleteItem: false });
    assert.equal(reports[1].terminal.status, "completed");
    assert.doesNotMatch(JSON.stringify(reports), /custom-secret|private|answer finished/);
  }
});

test("a contradictory completed status cannot turn an incomplete event into a successful answer", async t => {
  const server = await provider((_, n) => n === 1 ? {
    data: sse("responses", { text: "部分" }).data.replaceAll("response.completed", "response.incomplete"),
  } : sse("responses", { text: "部分已补全" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format: "responses", callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 } }));
  assert.equal(result.text, "部分已补全");
  assert.equal(server.requests.length, 2);
  const first = result.frames.find(f => f.type === "modelCall").report;
  assert.equal(first.terminal.status, "completed");
  assert.equal(first.reason, "incomplete");
});

test("a terminal-only completed reply preserves the original text without a second request", async t => {
  const server = await provider(() => {
    const { data } = sse("responses", { text: "第一段。\n\n第二段。" });
    return { data: data.slice(data.indexOf("event: response.completed")) };
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format: "responses" }));
  assert.equal(result.text, "第一段。\n\n第二段。");
  assert.equal(server.requests.length, 1);
});

for (const location of ["response.output_item.done", "response.completed"]) {
  test("an unfinished function at " + location + " must not be dispatched", async t => {
    const server = await provider((_, n) => {
      if (n > 1) return sse("responses", { text: "无需执行。" });
      const { data } = sse("responses", { calls: [{ id: "unfinished", name: "current_datetime", args: {} }] });
      return { data: data.split("\n\n").map(line => line.startsWith("event: " + location + "\n")
        ? line.replace('"type":"function_call"', '"type":"function_call","status":"in_progress"') : line).join("\n\n") };
    });
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: "responses", callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(result.text, "无需执行。");
    assert.equal(result.frames.find(f => f.type === "modelCall").report.terminal.incompleteItem, true);
    assert.ok(!result.frames.some(f => f.type === "tool"));
  });
}

test("HTTP errors and incomplete 200 streams keep distinct failure states", async t => {
  for (const [reply, code] of [
    [{ status: 503, data: "{}" }, "ai.provider_unavailable"],
    [{ data: sse("responses", { text: "partial" }).data.split("event: response.completed")[0] }, "ai.agent_missing_end"],
  ]) {
    const server = await provider(() => reply);
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url, {
      format: "responses", callSlot: 0, runtimeParameters: { MODEL_RETRIES: 0 },
    }));
    assert.equal(server.requests.length, 1);
    const calls = frames.filter(f => f.type === "modelCall").map(f => f.report);
    assert.equal(calls.length, 1);
    assert.equal(calls[0].status, reply.status ?? 200);
    assert.equal(calls[0].error, code);
    assert.equal(frames.at(-1).code, code);
  }
});

for (const format of ["chatCompletions", "anthropicMessages", "responses", "gemini"]) {
  test(format + " keeps decoded usage when the main stream is cancelled", async t => {
    const release = Promise.withResolvers();
    const server = await provider(() => ({ chunks: (async function* () {
      // The visible text is the barrier: when it arrives the SDK has already
      // consumed a usage frame, but no provider terminal frame is available.
      const usage = { input_tokens: 12, output_tokens: 3, total_tokens: 15 };
      if (format === "chatCompletions") {
        yield 'data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15}}\n\n';
        yield sse(format, { text: "partial" }).data.split("\n\n")[0] + "\n\n";
      } else if (format === "anthropicMessages") {
        yield sse(format, { text: "partial" }).data.split("event: message_delta")[0]
          .replace('"output_tokens":0', '"output_tokens":3,"cache_creation_input_tokens":0,"cache_read_input_tokens":8');
      } else if (format === "responses") {
        yield sse(format, { text: "partial" }).data.split("event: response.completed")[0]
          .replace('"output":[]', '"output":[],"usage":' + JSON.stringify(usage));
      } else {
        yield "data: " + JSON.stringify({ candidates: [{ content: { parts: [{ text: "partial" }] } }],
          usageMetadata: { promptTokenCount: 12, candidatesTokenCount: 3 } }) + "\n\n";
      }
      await release.promise;
    })() }));
    t.after(() => { release.resolve(); return server.close(); });
    const { frames } = await runSidecar(config(server.url, { format, callSlot: 0 }), {
      frame(event, io) { if (event.type === "delta") io.cancel(); },
    });
    const calls = frames.filter(f => f.type === "modelCall").map(f => f.report);
    const diagnostics = frames.filter(f => f.stage === "model" && f.outcome !== "started");
    assert.equal(server.requests.length, 1);
    assert.deepEqual(calls.map(c => [c.error, c.input, c.output]), [["ai.cancelled", 12, 3]]);
    assert.deepEqual(diagnostics.map(d => [d.error_code, d.input_tokens, d.output_tokens]),
      [["ai.cancelled", format === "anthropicMessages" ? 20 : 12, 3]]);
    if (format === "anthropicMessages") assert.deepEqual([calls[0].cacheRead, calls[0].cacheCreation], [8, 0]);
  });
}

test("Anthropic uses the latest cumulative snapshot and clears it before retry", async t => {
  const server = await provider((_, n) => n === 1 ? {
    data: sse("anthropicMessages", { text: "part" }).data.split("event: message_stop")[0]
      .replace('"output_tokens":0', '"output_tokens":1,"cache_read_input_tokens":8'),
  } : sse("anthropicMessages", { text: "partial" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, {
    format: "anthropicMessages", callSlot: 0, runtimeParameters: { RETRY_BASE_MS: 100 },
  }));
  const calls = frames.filter(f => f.type === "modelCall").map(f => f.report);
  assert.deepEqual(calls.map(c => [c.input, c.output, c.cacheRead]), [[12, 3, 8], [12, 3, undefined]]);
  assert.deepEqual(frames.at(-1), { type: "done", input_tokens: 32, output_tokens: 6 });
});
