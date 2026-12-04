import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("parent graph accepts steering after a tool batch and during its final model request", async t => {
  const rows = [];
  const name = "mcp__fixture__read";
  const server = await provider((_, n) => {
    if (n === 1) return sse("chatCompletions", { calls: [{ id: "read", name, args: { value: 1 } }] });
    if (n === 2) rows.push([randomUUID(), "One more correction"]);
    return sse("chatCompletions", { text: n === 2 ? "First update." : "Final update." });
  });
  t.after(() => server.close());
  const checks = [];
  const result = await runSidecar(config(server.url, { steering: true, mcpTools: [toolDef(name)] }), {
    frame(event, { write }) {
      if (event.type === "mcpRequest") {
        rows.push([randomUUID(), "Use metric units"]);
        write({ mcpResult: { id: event.id, isError: false, output: "fixture data" } });
      }
      if (event.type === "storage") {
        const { seen, finish } = event.request;
        checks.push({ seen, finish });
        write({ storageResult: { id: event.id, value: rows.slice(seen) } });
      }
    },
  });
  assert.equal(result.frames.at(-1).type, "done", JSON.stringify(result.frames.slice(-3)));
  assert.equal(server.requests.length, 3);
  const messages = server.requests.map(request => request.body.messages);
  assert.equal(messages[1].at(-2).role, "tool");
  assert.equal(messages[1].at(-1).content, "Use metric units");
  assert.equal(messages[2].at(-1).content, "One more correction");
  assert.equal(messages[2].filter(message => message.content === "Use metric units").length, 1);
  assert.deepEqual(checks.at(-1), { seen: 2, finish: true });
});
