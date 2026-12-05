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
  for (const action of ["configureIdentity", "commit", "stage", "unstage", "fetch", "pull", "push", "switchBranch"]) {
    assert.ok(!JSON.stringify(schema).includes('"' + action + '"'), "read-only action: " + action);
  }
  assert.match(JSON.stringify(schema), /remoteStatus/);
  assert.match(server.requests[0].body.messages[0].content, /Git markers at project entry/);
  assert.ok(server.requests[1].body.messages.some(message => message.content?.includes("fixture-branch")));
});

test("ordinary remote Git requests flow through the typed project tool", async t => {
  const prompt = "查看远端分支，获取更新，只做快进拉取，再推送本地提交并确认远端分支，设置上游。";
  const target = { remote: "origin", repository: "fixture/project", branch: "develop", account: "fixture" };
  const state = "a".repeat(64);
  const newState = "b".repeat(64);
  const oldHead = "1".repeat(40);
  const head = "2".repeat(40);
  const steps = [
    [{ action: "status" }, { branch: "develop", head: oldHead, state }],
    [{ action: "connection" }, { account: "fixture", ghInstalled: true }],
    [{ action: "remoteStatus", ...target, expectedState: state }, { kind: "remoteStatus", head }],
    [{ action: "fetch", ...target, expectedState: state }, { kind: "fetched", head }],
    [{ action: "pull", ...target, expectedState: state }, { kind: "fastForwarded", head }],
    [{ action: "status" }, { branch: "develop", head, state: newState }],
    [{ action: "push", ...target, head, expectedState: newState, setUpstream: true }, { kind: "pushed", head, upstreamSet: true }],
    [{ action: "remoteStatus", ...target, expectedState: newState, usePushTarget: true }, { kind: "remoteStatus", head }],
  ];
  let progress = 0;
  const server = await provider(({ body }, step) => {
    const system = body.messages.find(message => message.role === "system");
    assert.match(system.content, /MCP lacks a capability/);
    assert.ok(body.messages.some(message => message.role === "user" && message.content === prompt));
    if (step > 1) {
      assert.deepEqual(JSON.parse(body.messages.filter(message => message.role === "tool").at(-1).content), steps[step - 2][1]);
    }
    if (step > steps.length) return sse("chatCompletions", { text: "已读回远端提交。" });
    return sse("chatCompletions", { calls: [{ id: "git-remote-" + step, name: "project_git",
      args: { request: steps[step - 1][0] } }] });
  });
  t.after(() => server.close());
  const { text, frames } = await runSidecar(config(server.url, {
    messages: [{ role: "user", content: prompt }],
    project: { context: "Fixture", timezone: null, tempDirectory: tmpdir(), writable: true,
      git: { kind: "worktree", files: [] } },
    session: { thread: randomUUID(), task: randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? 1 : null } });
    }
    if (event.type === "sandboxRequest") {
      const [expected, receipt] = steps[progress++];
      assert.equal(event.name, "project_git");
      assert.deepEqual(event.arguments, expected);
      write({ sandboxResult: { id: event.id, output: JSON.stringify(receipt), isError: false } });
    }
  } });
  assert.equal(progress, steps.length);
  assert.equal(frames.at(-1).type, "done");
  assert.equal(text, "已读回远端提交。");
});
