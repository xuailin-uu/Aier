import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

function journal() {
  const checkpoints = new Map(), writes = new Map(), counters = { model: 0, tool: 0 };
  function storage(event, { write }) {
    if (event.type !== "storage") return;
    const r = event.request;
    let value = r.op === "background" && r.action === "restore" ? [] : null;
    if (r.op === "admit") value = ++counters[r.kind];
    if (r.op === "put") {
      checkpoints.set(r.id, r);
    }
    if (r.op === "writes") {
      const bucket = writes.get(r.id) ?? new Map();
      for (const [idx, channel, data] of r.rows) bucket.set(r.task + ":" + idx, [r.task, channel, data]);
      writes.set(r.id, bucket);
    }
    if (r.op === "get") {
      const checkpoint = checkpoints.get(r.id ?? [...checkpoints.keys()].sort().at(-1));
      if (checkpoint) value = { id: checkpoint.id, parent: checkpoint.parent ?? null, data: checkpoint.data,
        writes: [...(writes.get(checkpoint.id)?.values() ?? [])] };
    }
    write({ storageResult: { id: event.id, value } });
  }
  return { storage, checkpoints, counters };
}

test("a killed graph resumes the committed tool call and a finished checkpoint produces the same answer", async t => {
  const name = "mcp__fixture__record";
  const todos = [{ content: "核对 D17", status: "in_progress" }, { content: "人工确认 D18", status: "pending" }];
  const reviewedTodos = [{ ...todos[0], status: "completed" }, todos[1]];
  const answer = "D17 保留 30 天。D18 已确认。";
  const server = await provider((request, n) => {
    if (n === 1) return sse("chatCompletions", { calls: [{ id: "plan", name: "write_todos", args: { todos } }] });
    if (n === 2) return sse("chatCompletions", { calls: [{ id: "record-a", name, args: { value: 17 } }] });
    if (n === 3) {
      assert.match(JSON.stringify(request.body.messages.at(-1)), /D17:30/);
      return sse("chatCompletions", { text: answer });
    }
    if (n === 4) {
      assert.match(request.body.messages.at(-1).content, /Reconcile the open todo list/);
      return sse("chatCompletions", { calls: [{ id: "review-todos", name: "write_todos", args: { todos: reviewedTodos } }] });
    }
    if (n === 6) {
      assert.match(request.body.messages.at(-1).content, /Continue step 2/);
      return sse("chatCompletions", { text: answer });
    }
    if (n === 7) {
      assert.equal(request.body.tool_choice, "required");
      return sse("chatCompletions", { calls: [{ id: "confirm", name: "ask_user_question", args: {
        questions: [{ question: "D18 保留多久？", options: [
          { label: "十天", description: "保留十天" }, { label: "三十天", description: "保留三十天" },
        ], recommendedIndex: 0 }],
      } }] });
    }
    if (n === 8) {
      assert.match(request.body.messages.at(-1).content, /十天/);
      return sse("chatCompletions", { calls: [{ id: "finish", name: "write_todos", args: {
        todos: todos.map(item => ({ ...item, status: "completed" })),
      } }] });
    }
    return sse("chatCompletions", { text: answer });
  });
  t.after(() => server.close());
  const { checkpoints, storage } = journal();
  const receipts = new Map();
  const thread = randomUUID();
  let effects = 0, pid;
  async function attempt(resume, interruptAt) {
    return runSidecar(config(server.url, { session: { thread, resume }, mcpTools: [toolDef(name)] }), {
      onSpawn(child) { pid = child; }, expectCrash: !!interruptAt,
      frame(event, { write }) {
        if (event.type === "questionRequest") write({questionResult:{id:event.id,output:"十天",isError:false}});
        if (event.type === "mcpRequest") {
          if (!receipts.has(event.callId)) { effects++; receipts.set(event.callId, "D17:30"); }
          if (interruptAt === "record") { process.kill(pid, "SIGKILL"); return; }
          write({ mcpResult: { id: event.id, isError: false, output: receipts.get(event.callId) } });
        }
        if (interruptAt === "review" && event.request?.op === "put" && event.request.todos?.[0]?.status === "completed") {
          storage(event, { write: () => {} });
          process.kill(pid, "SIGKILL");
          return;
        }
        storage(event, { write });
      },
    });
  }
  const crashed = await attempt(false, "record");
  assert.ok(!crashed.frames.some(event => event.type === "done"), JSON.stringify(crashed.frames.slice(-2)));
  assert.ok([...checkpoints.values()].some(checkpoint => checkpoint.todos?.[0]?.content === "核对 D17"));
  assert.equal(effects, 1);
  const interruptedReview = await attempt(true, "review");
  assert.ok(!interruptedReview.frames.some(event => event.type === "done"));
  assert.ok([...checkpoints.values()].some(checkpoint => checkpoint.todos?.[0]?.status === "completed"
    && checkpoint.todos?.[1]?.status === "pending"));
  assert.equal(server.requests.length, 4);

  const resumed = await attempt(true);
  assert.equal(resumed.frames.at(-1).type, "done", JSON.stringify(resumed.frames.slice(-3)));
  assert.equal(resumed.frames.filter(event => event.type === "textSnapshot").at(-1)?.text, answer);
  assert.equal(effects, 1);
  const finished = await attempt(true);
  assert.equal(finished.frames.at(-1).type, "done");
  assert.equal(finished.frames.filter(event => event.type === "textSnapshot").at(-1)?.text, answer);
  assert.equal(server.requests.length, 9);
});

const tools = [{ type: "web_search" }, { type: "image_generation" }];

function assertLocalContinuation({ body }) {
  assert.equal(body.previous_response_id, undefined);
  assert.equal(body.conversation, undefined);
  assert.ok(body.tools.some(t => t.type === "web_search"));
  assert.ok(!body.tools.some(t => t.type === "image_generation"));
  assert.ok(!body.input.some(i => ["item_reference", "image_generation_call"].includes(i.type)));
  assert.match(JSON.stringify(body.input), /last confirmed desktop step/);
}

test("a guarded 503 continues with only local history and cannot repeat a hosted image", async t => {
  const server = await provider((_request, n) => n === 1 ? { status: 503, data: "{}" }
    : sse("responses", n === 2 ? { calls: [{ id: "clock", name: "current_datetime", args: { timezone: "UTC" } }] }
      : { text: "completed locally" }));
  t.after(() => server.close());
  const { storage, counters } = journal();
  const result = await runSidecar(config(server.url, {
    format: "responses", hostedTools: tools, parameters: { previous_response_id: "resp_old" },
    session: { thread: randomUUID(), task: randomUUID(), resume: false },
  }), { frame: storage });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-3)));
  assert.equal(server.requests.length, 3);
  assert.equal(server.requests[0].body.previous_response_id, "resp_old");
  assert.ok(server.requests[0].body.tools.some(t => t.type === "image_generation"));
  server.requests.slice(1).forEach(assertLocalContinuation);
  assert.equal(counters.tool, 1);
  assert.equal(counters.model, 3);
  assert.deepEqual(result.frames.filter(f => f.type === "reconnecting").map(f => f.attempt), [1, 0]);
});

test("an interrupted Responses draft keeps its saved image and cannot generate another one", async t => {
  const server = await provider((_request, n) => sse("responses", n === 1
    ? { text: "unfinished draft", images: ["aW1hZ2U="], truncated: true } : { text: "saved locally" }));
  t.after(() => server.close());
  const { storage } = journal();
  const result = await runSidecar(config(server.url, {
    format: "responses", hostedTools: tools, session: { thread: randomUUID(), task: randomUUID(), resume: false },
  }), { frame: storage });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-3)));
  assert.equal(result.text, "saved locally");
  assert.equal(result.frames.filter(f => f.type === "generatedImage").length, 1);
  assert.equal(server.requests.length, 2);
  assertLocalContinuation(server.requests[1]);
  const history = JSON.stringify(server.requests[1].body.input);
  assert.match(history, /1 confirmed image/);
  assert.doesNotMatch(history, /unfinished draft|aW1hZ2U=/);
});

test("an image-only finished checkpoint reports the saved attachment without contacting the provider again", async t => {
  const server = await provider(() => sse("responses", { images: ["aW1hZ2U="] }));
  t.after(() => server.close());
  const { storage } = journal();
  const thread = randomUUID(), task = randomUUID();
  const run = resume => runSidecar(config(server.url, {
    format: "responses", hostedTools: tools, session: { thread, task, resume, savedImages: resume ? 1 : 0 },
  }), { frame: storage });
  const original = await run(false);
  const resumed = await run(true);
  assert.equal(original.text, "已生成 1 张图片。");
  assert.equal(resumed.frames.at(-1)?.type, "done");
  assert.equal(resumed.text, original.text);
  assert.equal(resumed.frames.filter(f => f.type === "generatedImage").length, 0);
  assert.equal(server.requests.length, 1);
});

test("a timed-out model resumes after a committed tool without reissuing the tool or the provider session", async t => {
  const name = "mcp__fixture__record";
  const server = await provider(async (_request, n) => {
    if (n === 1) return sse("responses", { calls: [{ id: "saved", name, args: { value: 25 } }] });
    if (n === 2) await new Promise(resolve => setTimeout(resolve, 2400).unref());
    return sse("responses", { text: "continued from the receipt" });
  });
  t.after(() => server.close());
  const { storage, counters } = journal();
  const thread = randomUUID(), task = randomUUID();
  let effects = 0;
  const attempt = resume => runSidecar(config(server.url, {
    format: "responses", hostedTools: tools, mcpTools: [toolDef(name)], parameters: { conversation: "conv_old" },
    modelTimeoutMs: 1200, session: { thread, task, resume, savedImages: resume ? 1 : 0 },
  }), { frame(event, ctx) {
    if (event.type === "mcpRequest") {
      effects++;
      ctx.write({ mcpResult: { id: event.id, isError: false, output: "saved-25" } });
    }
    storage(event, ctx);
  } });
  const stopped = await attempt(false);
  assert.equal(stopped.frames.at(-1)?.code, "ai.agent_model_timeout", JSON.stringify(stopped.frames.slice(-3)));
  assert.equal(server.requests.length, 2);
  const resumed = await attempt(true);
  assert.equal(resumed.frames.at(-1)?.type, "done", JSON.stringify(resumed.frames.slice(-3)));
  assert.equal(resumed.text, "continued from the receipt");
  assert.equal(effects, 1);
  assert.deepEqual(counters, { model: 3, tool: 1 });
  assert.equal(server.requests.length, 3);
  assertLocalContinuation(server.requests[2]);
  assert.match(JSON.stringify(server.requests[2].body.input), /saved-25/);
  assert.match(JSON.stringify(server.requests[2].body.input), /1 confirmed image/);
});

test("joined answer reopens as one answer without replaying a tool or inheriting a limit", async t => {
  const server = await provider((_, n) => sse("responses", [
    { calls: [{ name: "current_datetime", args: {}, id: "confirmed" }] },
    { text: "Verified.\nThe result is", truncated: true },
    { text: "The result is 42." },
  ][n - 1] ?? { text: "unexpected replay" }));
  t.after(() => server.close());
  const { storage, counters } = journal();
  const session = { thread: randomUUID(), task: randomUUID(), resume: false };
  const payload = config(server.url, { format: "responses", parameters: {}, session });
  const first = await runSidecar(payload, { frame: storage });
  assert.equal(first.text, "Verified.\nThe result is 42.");
  const resumed = await runSidecar({ ...payload, session: { ...session, resume: true } }, { frame: storage });
  assert.equal(resumed.text, first.text);
  assert.equal(resumed.frames.at(-1).type, "done");
  assert.deepEqual(counters, { model: 3, tool: 1 });
  assert.equal(server.requests.length, 3);
  assert.ok(server.requests.every(({ body }) => !("max_output_tokens" in body)));
});
