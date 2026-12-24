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
