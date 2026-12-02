import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const id = "project/report";
const catalog = [{ id, name: "report", source: "project", description: "Build a report from log events.", status: "installed" }];
const skill = { skillId: id, revision: "fixture-v1", contentHash: "aa".repeat(32), rootDir: "/skills/fixture",
  body: "Fixture skill instruction unique to revision one.", resources: ["scripts/report.py"],
  tools: ["mcp__report_data"], reason: "explicit", state: "active" };
const session = { thread: "cd8f8333-d8b9-4288-b0d0-2ec2962a4c9f", task: "7e899608-7e2e-45c5-a97f-5b64b68f4009", resume: false };
const summary = "<summary>\n任务概览：构建分析\n当前状态：已加载\n重要发现：固定版本\n下一步：执行\n需要保留的上下文：使用证据\n</summary>";
const format = "chatCompletions";

function host(startup, tools) {
  let step = 0;
  return (frame, { write }) => {
    if (frame.type === "storage") {
      write({ storageResult: { id: frame.id, value: frame.request.op === "admit" ? ++step : null } });
    } else if (frame.type === "sandboxRequest") {
      const result = frame.callId === "@skills" ? startup : tools(frame.arguments);
      write({ sandboxResult: { id: frame.id, output: JSON.stringify(result), isError: false } });
    }
  };
}

test("explicit Skill is projected once per prompt and remains pinned through context compression", async t => {
  const prompt = "/skill:project/report produce the log report";
  const server = await provider(({ body }) => {
    if (!body.tools?.length) return sse(format, { text: summary });
    const system = body.messages[0].content;
    assert.equal(system.split(skill.body).length, 2);
    assert.match(system, /fixture-v1/);
    assert.ok(body.messages.some(message => message.content === prompt));
    assert.equal(body.tools[0].function.name, "mcp__report_data");
    const last = body.messages.at(-1);
    if (last.role === "user") {
      return sse(format, { calls: [{ id: "make-report", name: "skills",
        args: { request: { action: "run", id, script: "scripts/report.py", cwd: "/work" } } }] });
    }
    const receipt = JSON.parse(last.content);
    assert.equal(receipt.revision, "fixture-v1");
    assert.equal(receipt.exitCode, 0);
    return sse(format, { text: "report verified" });
  });
  t.after(() => server.close());
  const actions = [];
  const result = await runSidecar(config(server.url, { session, skillsEnabled: true, contextLimit: 14500,
    mcpTools: [toolDef("mcp__report_data")],
    messages: [{ role: "user", content: "Previous task" }, { role: "assistant", content: "older ".repeat(4300) },
      { role: "user", content: prompt }] }), { frame: host({ catalog, activations: [skill], explicit: { id, parameters: "produce the log report" } }, args => {
    actions.push(args.action);
    return { receipt: { revision: "fixture-v1", exitCode: 0, stdout: "verified", artifacts: ["/work/report.json"] } };
  }) });
  assert.equal(result.text, "report verified", JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(actions, ["run"]);
  assert.equal(result.frames.filter(frame => frame.type === "contextCompressed").length, 1);
});

test("automatic activation reveals the body in the next model request", async t => {
  const server = await provider(({ body }, step) => {
    const system = body.messages[0].content;
    if (step === 1) {
      assert.match(system, /Build a report from log events/);
      assert.ok(!system.includes(skill.body));
      assert.equal(body.tools.find(tool => tool.function.name === "skills").function.parameters.type, "object");
      return sse(format, { calls: [{ id: "activate-report", name: "skills", args: { request: { action: "activate", id } } }] });
    }
    assert.ok(system.includes(skill.body));
    assert.ok(!body.messages.at(-1).content.includes(skill.body));
    return sse(format, { text: "report guide loaded" });
  });
  t.after(() => server.close());
  const actions = [];
  const result = await runSidecar(config(server.url, { session, skillsEnabled: true,
    messages: [{ role: "user", content: "Build a report from log events" }] }), {
    frame: host({ catalog, activations: [] }, args => {
      actions.push(args.action);
      return { result: { activated: id }, activations: [{ ...skill, reason: "automatic" }] };
    }),
  });
  assert.equal(result.text, "report guide loaded", JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(actions, ["activate"]);
});

test("an unrelated request receives metadata without loading or executing a skill", async t => {
  const server = await provider(({ body }) => {
    assert.ok(!JSON.stringify(body).includes(skill.body));
    return sse(format, { text: "4" });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { session, skillsEnabled: true,
    messages: [{ role: "user", content: "What is two plus two?" }] }), {
    frame: host({ catalog, activations: [] }, args => assert.fail(JSON.stringify(args))),
  });
  assert.equal(result.text, "4");
  assert.equal(result.frames.filter(frame => frame.type === "sandboxRequest").length, 1);
});

test("updating and reloading preserves the active Skill until explicit reactivation", async t => {
  const next = { ...skill, revision: "fixture-v2", contentHash: "bb".repeat(32),
    body: "Fixture skill instruction unique to revision two." };
  const instructions = [
    { action: "update", name: "report", scope: "project" },
    { action: "reload" },
    { action: "activate", id },
  ];
  const server = await provider(({ body }, step) => {
    const system = body.messages[0].content;
    assert.ok(system.includes(step < 4 ? skill.body : next.body));
    assert.ok(!system.includes(step < 4 ? next.body : skill.body));
    if (step === 4) return sse(format, { text: "new revision activated" });
    return sse(format, { calls: [{ id: "revision-" + step, name: "skills", args: { request: instructions[step - 1] } }] });
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { session, skillsEnabled: true }), {
    frame: host({ catalog, activations: [skill] }, args => {
      if (args.action === "update") return { cli: { exitCode: 0 }, targets: [{ success: true }] };
      if (args.action === "reload") return { pinned: [{ skillId: id, revision: skill.revision, registeredRevision: next.revision }] };
      return { result: { activated: id }, activations: [next] };
    }),
  });
  assert.equal(result.text, "new revision activated", JSON.stringify(result.frames.at(-1)));
});
