import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import test from "node:test";
import { DesktopSandbox, SandboxError } from "../dist/test-modules/sandbox.js";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const path = "/project/app.py";
const source = "\uFEFFa1\r\na2\r\n";
const hash = bytes => createHash("sha256").update(bytes).digest("hex");
const download = text => ({ error: null, data: Buffer.from(text).toString("base64") });
const staging = { status: "staging", exitCode: 0, error: null, fileAction: "modify", artifacts: [] };

test("a rejected edit stays failed and only the stored receipts link its revision to the next upload", async t => {
  const path = "/project/" + "dir/".repeat(80) + "app.py";
  const message = `Multiple occurrences found in '${path}'. Use replaceAll=true to replace all.`;
  const server = await provider((_request, n) => sse("chatCompletions", n <= 2
    ? { calls: [{ id: "edit-" + n, name: "edit", args: { path, oldText: n === 1 ? "a" : "a2", newText: "修改" } }] }
    : { text: "done" }));
  t.after(() => server.close());
  const project = { context: "Current project at /project", timezone: null, tempDirectory: tmpdir(), writable: true };
  const transfers = [];
  const counts = { model: 0, tool: 0 };
  const session = { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false };
  const { frames } = await runSidecar(config(server.url, {
    project, toolProtocol: undefined, session, runtimeParameters: { EVIDENCE_THRESHOLD_BYTES: 512 },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      const { op, kind } = event.request;
      assert.notEqual(op, "putEvidence");
      write({ storageResult: { id: event.id, value: op === "admit" ? ++counts[kind] : null } });
    }
    if (event.type !== "sandboxRequest") return;
    transfers.push(event.arguments);
    const result = event.arguments.operation === "download" ? download(source) : { error: null, receipt: staging };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(result), isError: false } });
  } });
  assert.equal(frames.at(-1).type, "done");
  // The SDK decoder strips the BOM. The proof must hash the bytes on each side of the transfer.
  const uploaded = Buffer.from("a1\r\n修改\r\n");
  assert.deepEqual(transfers, [{ operation: "download", path }, { operation: "download", path },
    { operation: "upload", path, data: uploaded.toString("base64") }]);
  const replies = server.requests.at(-1).body.messages.filter(m => m.role === "tool");
  assert.deepEqual(replies.map(m => [m.tool_call_id, m.content]), [
    ["edit-1", message], ["edit-2", `Successfully replaced 1 occurrence(s) in '${path}'`],
  ]);
  const calls = frames.filter(e => e.type === "tool" && e.call.status !== "running").map(e => e.call);
  assert.deepEqual(calls.map(c => [c.id, c.name, c.status]), [
    ["edit-1", "edit_file", "failed"], ["edit-2", "edit_file", "completed"],
  ]);
  const baseSha256 = hash(source);
  assert.deepEqual(JSON.parse(calls[0].output), { status: "rejected_before_upload", path, baseSha256, message });
  assert.deepEqual(JSON.parse(calls[1].output), { ...staging, editProof: { path, baseSha256, sha256: hash(uploaded) } });
});

function sandbox(transfer, abort = new AbortController()) {
  return new DesktopSandbox({ abort, async callSandbox(_name, id, args) {
    return { output: JSON.stringify(await transfer(args, id)), isError: false };
  } }, true);
}
const edit = (backend, id, oldText, file = path, name = "edit_file") =>
  backend.withCall({ id, name }, () => backend.edit(file, oldText, "b"));

test("interleaved edits to the same path keep their own downloads, errors and uploaded bytes", async () => {
  const gate = Promise.withResolvers();
  const backend = sandbox(async ({ operation }, id) => {
    if (id === "first") return gate.promise;
    return operation === "download" ? download("second") : { error: null, receipt: staging };
  });
  const pending = edit(backend, "first", "absent");
  const second = await edit(backend, "second", "second");
  gate.resolve(download("first"));
  const first = await pending;
  assert.deepEqual(JSON.parse(first.receipt), { status: "rejected_before_upload", path, baseSha256: hash("first"),
    message: first.result.error });
  assert.deepEqual(JSON.parse(second.receipt), { ...staging, editProof: { path, baseSha256: hash("second"), sha256: hash("b") } });
});

test("missing downloads, cancellation and out-of-scope edits cannot certify a rejection", async () => {
  const abort = new AbortController();
  const cancelled = sandbox(() => { abort.abort(); return download(source); }, abort);
  const backend = sandbox(() => download(source));
  for (const call of [
    await edit(sandbox(() => ({ error: "file_not_found" })), "missing", "a"),
    await edit(sandbox(() => ({ error: null })), "no-data", "a"),
    await edit(sandbox(() => ({ error: null, data: "!" })), "malformed", "a"),
    await edit(cancelled, "cancelled", "a"),
    await edit(backend, "work", "a", "/work/app.py"),
    await edit(backend, "other", "a", path, "write_file"),
  ]) {
    assert.ok(call.result.error);
    assert.equal(call.receipt, undefined);
  }
  const noChange = await backend.withCall({ id: "same", name: "edit_file" }, () => backend.edit(path, "a1", "a1"));
  assert.equal(noChange.result.error, undefined);
  assert.equal(noChange.receipt, undefined);
});

test("upload failures, uncertain outcomes and nonstaged writes never acquire edit proofs", async () => {
  const upload = reply => edit(sandbox(({ operation }) => operation === "download" ? download(source) : reply()), "upload", "a1");
  const denied = await upload(() => ({ error: "permission_denied" }));
  assert.match(denied.result.error, /permission_denied/);
  assert.equal(denied.receipt, undefined);
  const uncertain = new SandboxError("ai.agent_operation_uncertain: Multiple occurrences found");
  await assert.rejects(upload(() => { throw uncertain; }), error => error === uncertain);
  for (const receipt of [undefined, { ...staging, status: "written_and_verified" },
    { ...staging, status: "unknown" }, { ...staging, error: "unknown" }, { ...staging, exitCode: 1 }]) {
    assert.equal((await upload(() => ({ error: null, receipt }))).receipt, JSON.stringify(receipt));
  }
});
