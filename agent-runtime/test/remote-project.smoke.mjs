import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const remoteProject = { host: "fixture.invalid", port: 2222, username: "worker", directory: "/home/worker/project" };
const runRequest = {
  operation: "run", command: "pwd", directory: ".", username: "worker",
  group: "development", permission: "account", timeoutMs: 1000, background: true,
};

test("a remote project sends SSH scope to the provider and dispatches SSH through the host", async t => {
  const operationId = crypto.randomUUID();
  const statusRequest = { operation: "status", operationId };
  const server = await provider((_, step) => sse("chatCompletions", step === 1
    ? { calls: [{ name: "ssh_bash", id: "remote-start", args: { request: runRequest } }] }
    : step === 2
      ? { calls: [{ name: "ssh_bash", id: "remote-status", args: { request: statusRequest } }] }
      : { text: "Remote directory verified." }));
  t.after(() => server.close());
  const received = [];
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(config(server.url, {
    toolProtocol: undefined,
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    remoteProject,
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    }
    if (event.type !== "sandboxRequest") return;
    received.push([event.name, event.arguments]);
    const receipt = event.arguments.operation === "run" ? { status: "running", operationId }
      : { status: "completed", operationId, exitCode: 0, stdout: remoteProject.directory, stderr: "" };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(receipt), isError: false } });
  } });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(received, [["ssh_bash", runRequest], ["ssh_bash", statusRequest]]);
  const [first, second, last] = server.requests.map(request => request.body);
  const names = first.tools.map(tool => tool.function.name);
  assert.ok(names.includes("ssh_bash"));
  for (const name of ["bash", "execute", "write", "edit", "ls", "read_file", "read_batch", "glob", "grep"]) {
    assert.ok(!names.includes(name), name);
  }
  assert.match(first.messages[0].content, /fixture\.invalid/);
  assert.match(first.messages[0].content, /\/home\/worker\/project/);
  assert.equal(JSON.parse(second.messages.find(message => message.tool_call_id === "remote-start").content).operationId, operationId);
  assert.equal(JSON.parse(last.messages.find(message => message.tool_call_id === "remote-status").content).stdout, remoteProject.directory);
});

test("ordinary local conversations have no SSH tool", async t => {
  const server = await provider(() => sse("chatCompletions", { text: "Local task." }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { toolProtocol: undefined }));
  assert.equal(result.frames.at(-1)?.type, "done");
  const names = server.requests[0].body.tools.map(tool => tool.function.name);
  assert.ok(names.includes("bash"));
  assert.ok(!names.includes("ssh_bash"));
});

test("SSH preparation precedes arguments, never dispatches partial commands and times each request separately", async t => {
  const ready = Promise.withResolvers();
  const request = { request: runRequest };
  const server = await provider((_, step) => {
    if (step !== 1) return sse("responses", { text: "Verified." });
    const { data } = sse("responses", { calls: [{ name: "ssh_bash", id: "ssh", args: request }] });
    const name = data.indexOf("event: response.output_item.added");
    const args = data.indexOf("event: response.function_call_arguments.delta");
    async function* chunks() {
      const type = "response.reasoning_summary_text.delta";
      yield data.slice(0, name) + "event: " + type + "\ndata: " + JSON.stringify({
        type, sequence_number: 1, item_id: "rs", output_index: 0, summary_index: 0, delta: "fixture thought",
      }) + "\n\n" + data.slice(name, args);
      await ready.promise;
      yield data.slice(args);
    }
    return { chunks: chunks() };
  });
  t.after(() => { ready.resolve(); return server.close(); });
  const counts = { model: 0, tool: 0 };
  const { frames } = await runSidecar(config(server.url, {
    toolProtocol: undefined, callSlot: 0, format: "responses", remoteProject,
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    } else if (event.type === "sshPreparation" && event.active) {
      ready.resolve();
    } else if (event.type === "sandboxRequest") {
      write({ sandboxResult: { id: event.id, output: "verified", isError: false } });
    }
  } });
  assert.equal(frames.at(-1)?.type, "done", JSON.stringify(frames.at(-1)));
  assert.deepEqual(frames.filter(f => f.type === "sshPreparation" || f.type === "sandboxRequest")
    .map(f => f.type === "sshPreparation" ? f.active : f.arguments), [true, false, runRequest]);
  const calls = frames.filter(f => f.type === "modelCall").map(f => f.report);
  assert.deepEqual(calls.map(c => c.step), [1, 2]);
  const [first, last] = calls;
  assert.ok(first.firstTokenMs >= 0 && first.firstTokenMs <= first.firstReasoningMs);
  assert.ok(first.firstReasoningMs <= first.firstToolNameMs && first.firstToolNameMs <= first.firstToolArgsMs);
  assert.ok(first.firstToolArgsMs <= first.durationMs);
  assert.equal(last.firstReasoningMs, undefined);
  assert.equal(last.firstToolNameMs, undefined);
  assert.equal(last.firstToolArgsMs, undefined);
  assert.doesNotMatch(JSON.stringify(calls), /ssh_bash|fixture thought|fixture.invalid|pwd/);
});

test("a lost stream after an SSH name clears the hint without a tool receipt", async t => {
  const server = await provider(() => {
    const body = sse("responses", { calls: [{ name: "ssh_bash", id: "ssh", args: { request: runRequest } }] });
    return { data: body.data.split("event: response.function_call_arguments.delta")[0] };
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const { frames } = await runSidecar(config(server.url, {
    toolProtocol: undefined, callSlot: 0, format: "responses", remoteProject, runtimeParameters: { MODEL_RETRIES: 0 },
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    }
  } });
  assert.equal(frames.at(-1)?.type, "error", JSON.stringify(frames.at(-1)));
  assert.deepEqual(frames.filter(f => f.type === "sshPreparation").map(f => f.active), [true, false]);
  assert.equal(frames.some(f => f.type === "sandboxRequest" || f.type === "tool"), false);
  const { report } = frames.find(f => f.type === "modelCall");
  assert.ok(report.firstToolNameMs >= 0);
  assert.equal(report.firstToolArgsMs, undefined);
});
