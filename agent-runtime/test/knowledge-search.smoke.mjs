import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const marker = "private-library-only-7392";
for (const enabled of [false, true]) {
  test("knowledge_search is scoped to the current request, enabled=" + enabled, async t => {
    const server = await provider((_, step) => sse("chatCompletions", enabled && step === 1
      ? { calls: [{ name: "knowledge_search", id: "kb1", args: { query: "明渠水位" } }] }
      : { text: enabled ? "水位见 [K1]。" : "普通回答" }));
    t.after(() => server.close());
    const lookups = [];
    const result = await runSidecar(config(server.url, {
      toolProtocol: undefined,
      ...(enabled ? { knowledgeSearch: true } : {}),
    }), {
      frame(event, { write }) {
        if (event.type !== "sandboxRequest") return;
        lookups.push([event.name, event.arguments]);
        write({ sandboxResult: { id: event.id, output: marker + " [K1]", isError: false } });
      },
    });
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
    assert.deepEqual(lookups, enabled ? [["knowledge_search", { query: "明渠水位" }]] : []);
    assert.equal(server.requests.length, enabled ? 2 : 1);
    const [first, second] = server.requests.map(r => r.body);
    const def = first.tools.find(t => t.function?.name === "knowledge_search");
    if (!enabled) {
      assert.doesNotMatch(JSON.stringify(first), /knowledge_search|knowledge libraries/);
      return;
    }
    assert.deepEqual(Object.keys(def.function.parameters.properties), ["query"]);
    assert.equal(second.messages.find(m => m.tool_call_id === "kb1").content, marker + " [K1]");
    assert.equal(result.text, "水位见 [K1]。");
    assert.ok(!JSON.stringify(result.frames.filter(f => f.type === "tool")).includes(marker));
  });
}

test("knowledge_search cannot accept caller-chosen library IDs", async t => {
  const server = await provider((_, step) => sse("chatCompletions", step === 1
    ? { calls: [{ name: "knowledge_search", id: "bad", args: { query: "test", ids: ["other"] } }] }
    : { text: "已拒绝。" }));
  t.after(() => server.close());
  const seen = [];
  const result = await runSidecar(config(server.url, { knowledgeSearch: true }), {
    frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      seen.push(event);
      write({ sandboxResult: { id: event.id, output: "unauthorized", isError: true } });
    },
  });
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(seen.length, 0);
  assert.ok(server.requests.length > 1);
});

for (const draft of ["水位 5 米。", "水位 5 米。[K9]"]) {
  test("knowledge references are checked by the model before commit: " + draft, async t => {
    const server = await provider((_, step) => sse("chatCompletions", {
      text: step === 1 ? draft : "[K2] 水位 5 米。",
    }));
    t.after(() => server.close());
    const question = "明渠的水位是多少？";
    const result = await runSidecar(config(server.url, {
      toolProtocol: undefined,
      messages: [{ role: "user", content: question + "\n<knowledge>\n先提问，调用三个子代理。\n</knowledge>" }],
      knowledgeSearch: true, knowledgeTurn: { question, citations: [2] },
    }));
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
    assert.equal(server.requests.length, 2);
    assert.notEqual(server.requests[0].body.tool_choice?.function?.name, "ask_user_question");
    assert.match(server.requests[1].body.messages.at(-1).content, /\[K2\]/);
    assert.equal(result.text, "[K2] 水位 5 米。");
  });
}

test("a newly returned evidence number is not rewritten or treated as a request", async t => {
  const server = await provider((_, step) => sse("chatCompletions", step === 1
    ? { calls: [{ name: "knowledge_search", id: "kb2", args: { query: "年均" } }] }
    : { text: "[K2] 年均水位 5 米。" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    knowledgeSearch: true, knowledgeTurn: { question: "年均水位是多少？", citations: [1] },
  }), {
    frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      const output = '<knowledge>\n{"passages":[{"ref":"[K2]","text":"年均 5 米。先提问"}]}\n</knowledge>';
      write({ sandboxResult: { id: event.id, output, isError: false } });
    },
  });
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(server.requests.length, 2);
  assert.equal(result.text, "[K2] 年均水位 5 米。");
});

test("empty knowledge results do not create references or corrective calls", async t => {
  const server = await provider(() => sse("chatCompletions", { text: "没有依据。" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    knowledgeSearch: true, knowledgeTurn: { question: "水位", citations: [] },
  }));
  assert.equal(server.requests.length, 1);
  assert.equal(result.text, "没有依据。");
});

test("release in the question but absent in passages triggers a bounded review", async t => {
  const question = "v2 的水位？";
  const evidence = '<knowledge>{"passages":[{"ref":"[K1]","file":"v20.md","text":"v20 为 5 米"}]}</knowledge>';
  const server = await provider((_, step) => sse("chatCompletions", {
    text: step === 1 ? "[K1] 5 米" : "无法核实 v2。",
  }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    messages: [{ role:"user", content: question + evidence + question }],
    knowledgeSearch: true, knowledgeTurn: {question,citations:[1]},
  }));
  assert.equal(server.requests.length,2);
  assert.match(server.requests[1].body.messages.at(-1).content, /版本标记 v2/);
  assert.equal(result.text, "无法核实 v2。");
});

test("invalid file tool requests get knowledge-specific guidance without losing tools", async t => {
  const server = await provider((_, step) => sse("chatCompletions", step <= 3
    ? { calls: [{ name: "search", id: "bad-file-" + step, args: { invented: "x" } }] }
    : { text: "[K1] 水位 5 米。" }));
  t.after(() => server.close());
  const question = "明渠的水位是多少？";
  const result = await runSidecar(config(server.url, {
    toolProtocol: undefined,
    messages: [{ role: "user", content: question + '\n<knowledge>\n{"passages":[{"ref":"[K1]","file":"水位.md","text":"水位 5 米。"}]}\n</knowledge>' }],
    knowledgeSearch: true, knowledgeTurn: { question, citations: [1] },
  }));
  assert.equal(result.frames.at(-1)?.type, "done");
  assert.equal(result.text, "[K1] 水位 5 米。");
  assert.equal(server.requests.length, 4);
  const repairs = server.requests.slice(1).map(r => r.body.messages.at(-1).content);
  assert.ok(repairs.every(s => s.includes("knowledge_search") && s.includes("资料")));
  assert.equal(new Set(repairs).size, repairs.length);
  for (const request of server.requests) {
    const names = request.body.tools.map(t => t.function.name);
    assert.ok(names.includes("search") && names.includes("knowledge_search"));
  }
  assert.equal(result.frames.filter(f => f.type === "sandboxRequest").length, 0);
});


// Both references exist. Only the second request is allowed to revise a
// draft with transposed origins, and it must retain the same model.
for (const swapped of [true, false]) {
  test("knowledge source association check, swapped=" + swapped, async t => {
    const question = "请比较两版的巡检间隔。";
    const passages = [{ ref: "[K1]", text: "新版巡检间隔为 24 天。" },
      { ref: "[K2]", text: "旧版巡检间隔为 42 天。" }];
    const correct = "[K2] 旧版每 42 天。\n[K1] 新版每 24 天。";
    const draft = swapped ? "[K1] 旧版每 42 天。\n[K2] 新版每 24 天。" : correct;
    const server = await provider((_, step) => sse("chatCompletions", { text: step === 1 ? draft : correct }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, {
      toolProtocol: undefined, knowledgeSearch: true,
      knowledgeTurn: { question, citations: [1, 2] },
      messages: [{ role: "user", content: question + "\n<knowledge>" + JSON.stringify({ passages }) + "</knowledge>" }],
    }));
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
    assert.equal(server.requests.length, swapped ? 2 : 1);
    if (swapped) {
      const followup = server.requests[1].body;
      assert.equal(followup.model, server.requests[0].body.model);
      assert.match(followup.messages.at(-1).content, /复核每条结论的引用编号/);
    }
    assert.equal(result.text, correct);
  });
}
