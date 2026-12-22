import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { provider, sse } from "./fixture.mjs";

const cases = JSON.parse(readFileSync(new URL("../../test/fixtures/agent-git/acceptance_cases.json", import.meta.url)));
const target = { remote: "origin", repository: "fixture/student-manager", branch: "develop" };
const transfers = new Set(["fetch", "pull", "push", "remoteStatus"]);
const versions = new Map();

const server = await provider(({ body }) => {
  if (!body.tools?.length && body.messages[0].content.includes("Return only READ")) {
    return sse("chatCompletions", { text: "SKIP" });
  }
  try {
    const user = body.messages.findLast(message => message.role === "user");
    const scenario = cases.find(item => item.prompt === user?.content);
    assert.ok(scenario, "request must match a natural-language fixture");
    const legacy = body.tools?.some(tool => tool.function.name === "project_git");
    assert.ok(legacy || body.tools?.some(tool => tool.function.name === "project"
      && tool.function.parameters.properties.target.enum.includes("git")));

    const last = body.messages.findLast(message => message.role === "tool");
    const previous = last ? Number(last.tool_call_id.split("-").at(-1)) : -1;
    const version = versions.get(scenario.id) ?? {};
    if (last) {
      const step = scenario.steps[previous];
      if (step.error) {
        assert.ok(last.content.startsWith(step.error + ":"), last.content);
      } else {
        assert.ok(last.content.trimStart().startsWith("{"),
          scenario.id + " " + step.action + " returned " + last.content.split("\n", 1)[0]);
        const output = JSON.parse(last.content);
        for (const [field, expected] of Object.entries(step.result ?? {})) {
          assert.deepEqual(output[field], expected);
        }
        if (step.action === "status") {
          assert.match(output.state, /^[a-f0-9]{64}$/);
          version.state = output.state;
          version.head = output.head;
        }
        if (step.action === "connection") version.account = output.account;
        if (step.action === "diff") {
          assert.match(output.diff, /fixture changes/);
          assert.ok(!output.diff.includes(".env"));
        }
      }
    }
    versions.set(scenario.id, version);
    const next = previous + 1;
    const step = scenario.steps[next];
    if (!step) return sse("chatCompletions", { text: scenario.reply });

    const request = { action: step.action, ...step.args };
    if (step.approval || step.action === "remoteStatus") {
      assert.ok(version.state, "read repository state before the action");
      request.expectedState = version.state;
    }
    if (step.action === "addRemote") {
      request.remote = target.remote;
      request.repository = target.repository;
    }
    if (transfers.has(step.action)) {
      assert.equal(version.account, "fixture");
      Object.assign(request, target, { account: version.account });
    }
    if (step.action === "push") {
      assert.match(version.head, /^[a-f0-9]{40,64}$/);
      request.head = version.head;
    }
    return sse("chatCompletions", { calls: [{
      id: "git-" + next, name: legacy ? "project_git" : "project",
      args: legacy ? { request } : { op: "call", target: "git", input: { request } },
    }] });
  } catch (error) {
    console.error("Git acceptance model:", error.message);
    throw error;
  }
});

process.stdout.write(server.url + "\n");
process.stdin.resume();
await new Promise(resolve => process.stdin.once("end", resolve));
await server.close();
