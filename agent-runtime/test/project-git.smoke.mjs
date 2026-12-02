import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

test("a bound project gets Git preflight and ships only typed arguments to the host", async t => {
  const git = { kind: "worktree", files: [".gitignore"] };
  const request = { action: "status" };
  const server = await provider((_request, step) => sse("chatCompletions", step === 1
    ? { calls: [{ id: "inspect-git", name: "project_git", args: { request } }] }
    : { text: "Checked Git." }));
  t.after(() => server.close());
  let calls = 0;
  const { frames } = await runSidecar(config(server.url, {
    project: { context: "Selected", timezone: null, tempDirectory: tmpdir(), writable: false, git },
    session: { thread: randomUUID(), task: randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? 1 : null } });
    }
    if (event.type === "sandboxRequest") {
      assert.equal(event.name, "project_git");
      assert.deepEqual(event.arguments, request);
      calls++;
      write({ sandboxResult: { id: event.id, output: '{"kind":"repository","branch":"fixture-branch"}', isError: false } });
    }
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.equal(calls, 1);
  const tools = server.requests[0].body.tools;
  const schema = tools.find(tool => tool.function.name === "project_git")?.function.parameters;
  assert.ok(schema);
  assert.ok(!JSON.stringify(schema).includes('"commit"'));
  assert.match(server.requests[0].body.messages[0].content, /Git markers at project entry/);
  assert.ok(server.requests[1].body.messages.some(message => message.content?.includes("fixture-branch")));
});
