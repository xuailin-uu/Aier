import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("a killed graph resumes the committed tool call and a finished checkpoint produces the same answer", async t => {
  const name = "mcp__fixture__record";
  const todos = [{ content: "核对 D17", status: "in_progress" }];
  const server = await provider((request, n) => {
    if (n === 1) return sse("chatCompletions", { calls: [{ id: "plan", name: "write_todos", args: { todos } }] });
    if (n === 2) return sse("chatCompletions", { calls: [{ id: "record-a", name, args: { value: 17 } }] });
    assert.match(JSON.stringify(request.body.messages.at(-1)), /D17:30/);
    return sse("chatCompletions", { text: "D17 保留 30 天" });
  });
  t.after(() => server.close());
  const checkpoints = new Map(), writes = new Map(), receipts = new Map();
  const thread = randomUUID();
  const counters = { model: 0, tool: 0 };
  let effects = 0, pid;
  async function attempt(resume, kill) {
    return runSidecar(config(server.url, { session: { thread, resume }, mcpTools: [toolDef(name)] }), {
      onSpawn(child) { pid = child; }, expectCrash: kill,
      frame(event, { write }) {
        if (event.type === "mcpRequest") {
          if (!receipts.has(event.callId)) { effects++; receipts.set(event.callId, "D17:30"); }
          if (kill) { process.kill(pid, "SIGKILL"); return; }
          write({ mcpResult: { id: event.id, isError: false, output: receipts.get(event.callId) } });
        }
        if (event.type !== "storage") return;
        const r = event.request;
        let value = null;
        if (r.op === "admit") value = ++counters[r.kind];
        if (r.op === "put") checkpoints.set(r.id, r);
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
      },
    });
  }
  const crashed = await attempt(false, true);
  assert.ok(!crashed.frames.some(event => event.type === "done"), JSON.stringify(crashed.frames.slice(-2)));
  assert.ok([...checkpoints.values()].some(checkpoint => checkpoint.todos?.[0]?.content === "核对 D17"));
  assert.equal(effects, 1);
  const resumed = await attempt(true, false);
  assert.equal(resumed.frames.at(-1).type, "done", JSON.stringify(resumed.frames.slice(-3)));
  assert.equal(resumed.frames.filter(event => event.type === "textSnapshot").at(-1)?.text, "D17 保留 30 天");
  assert.equal(effects, 1);
  const finished = await attempt(true, false);
  assert.equal(finished.frames.at(-1).type, "done", JSON.stringify(finished.frames.slice(-3)));
  assert.equal(finished.frames.filter(event => event.type === "textSnapshot").at(-1)?.text, "D17 保留 30 天");
  assert.equal(server.requests.length, 3);
});
