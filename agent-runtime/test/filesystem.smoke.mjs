import assert from "node:assert/strict";
import test from "node:test";
import { tmpdir } from "node:os";
import { config, provider, runSidecar, sse } from "./fixture.mjs";
import { DesktopSandbox } from "../dist/test-modules/sandbox.js";

// Valid one-pixel images exercise the actual provider serializers.
const pixels = {
  "jpg": "/9j/4AAQSkZJRgABAQAAAQABAAD/4gHYSUNDX1BST0ZJTEUAAQEAAAHIAAAAAAQwAABtbnRyUkdCIFhZWiAH4AABAAEAAAAAAABhY3NwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAQAA9tYAAQAAAADTLQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAlkZXNjAAAA8AAAACRyWFlaAAABFAAAABRnWFlaAAABKAAAABRiWFlaAAABPAAAABR3dHB0AAABUAAAABRyVFJDAAABZAAAAChnVFJDAAABZAAAAChiVFJDAAABZAAAAChjcHJ0AAABjAAAADxtbHVjAAAAAAAAAAEAAAAMZW5VUwAAAAgAAAAcAHMAUgBHAEJYWVogAAAAAAAAb6IAADj1AAADkFhZWiAAAAAAAABimQAAt4UAABjaWFlaIAAAAAAAACSgAAAPhAAAts9YWVogAAAAAAAA9tYAAQAAAADTLXBhcmEAAAAAAAQAAAACZmYAAPKnAAANWQAAE9AAAApbAAAAAAAAAABtbHVjAAAAAAAAAAEAAAAMZW5VUwAAACAAAAAcAEcAbwBvAGcAbABlACAASQBuAGMALgAgADIAMAAxADb/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAABAAEDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAj/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFQEBAQAAAAAAAAAAAAAAAAAABwn/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIRAxEAPwCdAAYqm//Z",
  "jpeg": "/9j/4AAQSkZJRgABAQAAAQABAAD/4gHYSUNDX1BST0ZJTEUAAQEAAAHIAAAAAAQwAABtbnRyUkdCIFhZWiAH4AABAAEAAAAAAABhY3NwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAQAA9tYAAQAAAADTLQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAlkZXNjAAAA8AAAACRyWFlaAAABFAAAABRnWFlaAAABKAAAABRiWFlaAAABPAAAABR3dHB0AAABUAAAABRyVFJDAAABZAAAAChnVFJDAAABZAAAAChiVFJDAAABZAAAAChjcHJ0AAABjAAAADxtbHVjAAAAAAAAAAEAAAAMZW5VUwAAAAgAAAAcAHMAUgBHAEJYWVogAAAAAAAAb6IAADj1AAADkFhZWiAAAAAAAABimQAAt4UAABjaWFlaIAAAAAAAACSgAAAPhAAAts9YWVogAAAAAAAA9tYAAQAAAADTLXBhcmEAAAAAAAQAAAACZmYAAPKnAAANWQAAE9AAAApbAAAAAAAAAABtbHVjAAAAAAAAAAEAAAAMZW5VUwAAACAAAAAcAEcAbwBvAGcAbABlACAASQBuAGMALgAgADIAMAAxADb/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAABAAEDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAn/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFQEBAQAAAAAAAAAAAAAAAAAABgn/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIRAxEAPwCe4CqYO//Z",
  "png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4AWJiaGD4DwAAAP//y74BWwAAAAZJREFUAwACjgGC7W1GIgAAAABJRU5ErkJggg==",
  "webp": "UklGRhwCAABXRUJQVlA4WAoAAAAgAAAAAAAAAAAASUNDUMgBAAAAAAHIAAAAAAQwAABtbnRyUkdCIFhZWiAH4AABAAEAAAAAAABhY3NwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAQAA9tYAAQAAAADTLQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAlkZXNjAAAA8AAAACRyWFlaAAABFAAAABRnWFlaAAABKAAAABRiWFlaAAABPAAAABR3dHB0AAABUAAAABRyVFJDAAABZAAAAChnVFJDAAABZAAAAChiVFJDAAABZAAAAChjcHJ0AAABjAAAADxtbHVjAAAAAAAAAAEAAAAMZW5VUwAAAAgAAAAcAHMAUgBHAEJYWVogAAAAAAAAb6IAADj1AAADkFhZWiAAAAAAAABimQAAt4UAABjaWFlaIAAAAAAAACSgAAAPhAAAts9YWVogAAAAAAAA9tYAAQAAAADTLXBhcmEAAAAAAAQAAAACZmYAAPKnAAANWQAAE9AAAApbAAAAAAAAAABtbHVjAAAAAAAAAAEAAAAMZW5VUwAAACAAAAAcAEcAbwBvAGcAbABlACAASQBuAGMALgAgADIAMAAxADZWUDggLgAAAJABAJ0BKgEAAQABQCYloAJ0ugADmAD++qLP/6bN/9Nm/+mzf+mzftSiCkrYAAA=",
  "gif": "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
};
// A legal JPEG comment exercises a file whose transport encoding exceeds the text budget.
const jpeg = Buffer.from(pixels.jpeg, "base64");
pixels.jpeg = Buffer.concat([jpeg.subarray(0, 2), Buffer.from([255, 254, 128, 2]),
  Buffer.alloc(32768, 32), jpeg.subarray(2)]).toString("base64");
for (const format of ["chatCompletions", "responses", "anthropicMessages"]) {
  test(format + " forwards all five SDK image types in a single tool batch", async t => {
    const calls = Object.keys(pixels).map(ext => ({
      id: "img_" + ext, name: "read_file", args: { file_path: "/project/pixel." + ext },
    }));
    const server = await provider((_request, n) => sse(format, n === 1 ? { calls } : { text: "done" }));
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url, { format }), { frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      assert.equal(event.arguments.operation, "download");
      const ext = event.arguments.path.split(".").at(-1);
      write({ sandboxResult: { id: event.id, output: JSON.stringify({ error: null, data: pixels[ext] }), isError: false } });
    } });
    assert.equal(frames.at(-1).type, "done");
    const outputs = frames.filter(f => f.type === "tool" && f.call.status === "completed");
    assert.equal(outputs.length, calls.length);
    const body = server.requests[1].body;
    for (const { id } of calls) {
      const ext = id.slice(4);
      const mime = "image/" + (ext === "jpg" ? "jpeg" : ext);
      const data = pixels[ext];
      const url = "data:" + mime + ";base64," + data;
      const sdk = JSON.parse(outputs.find(f => f.call.id === id).call.output)[0];
      assert.deepEqual(sdk, { type: "image", mimeType: mime, path: "/project/pixel." + ext, bytes: Buffer.from(data, "base64").length });
      assert.ok(!JSON.stringify(frames.filter(f => ["tool", "modelTrace"].includes(f.type))).includes(data));
      if (format === "chatCompletions") {
        const ack = body.messages.find(m => m.role === "tool" && m.tool_call_id === id);
        assert.equal(typeof ack.content, "string");
        assert.equal(body.messages.at(-1).role, "user");
        assert.ok(body.messages.at(-1).content.some(b => b.type === "image_url" && b.image_url.url === url));
      } else if (format === "responses") {
        const result = body.input.find(m => m.type === "function_call_output" && m.call_id === id);
        assert.ok(result.output.some(b => b.type === "input_image" && b.image_url === url));
      } else {
        const blocks = body.messages.flatMap(m => m.role === "user" && Array.isArray(m.content) ? m.content : []);
        const result = blocks.find(b => b.type === "tool_result" && b.tool_use_id === id);
        assert.ok(result.content.some(b => b.type === "image" && b.source.media_type === mime && b.source.data === data));
      }
    }
  });
}
test("project creation passes the host writeback receipt to the next model call", async t => {
  const path = "/project/static/index.html";
  const receipt = { status: "written_and_verified", operations: [{ operation: "create", path }], exitCode: 0 };
  const server = await provider((_request, n) => sse("chatCompletions", n === 1
    ? { calls: [{ id: "create-page", name: "write_file", args: { file_path: path, content: "ready" } }] }
    : { text: "done" }));
  t.after(() => server.close());
  const project = { context: "Current project at /project", timezone: null, tempDirectory: tmpdir(), writable: true };
  const { frames } = await runSidecar(config(server.url, { project }), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    const result = event.arguments.operation === "download" ? { error: "file_not_found" } : { error: null, receipt };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(result), isError: false } });
  } });
  assert.equal(frames.at(-1).type, "done");
  const reply = server.requests[1].body.messages.find(m => m.tool_call_id === "create-page");
  assert.ok(reply.content.includes("Verified project writeback: " + JSON.stringify(receipt.operations)), reply.content);
});

for (const [state, persistent] of [["staging", false], ["staging", true], ["written_and_verified", false]]) {
  test(`temporary provider failure after ${state} retries only the model request (persistent=${persistent})`, async t => {
    const path = "/project/result.txt";
    const call = state === "staging"
      ? { id: "begin-changes", name: "project_edit", args: { action: "begin" } }
      : { id: "create-result", name: "write_file", args: { file_path: path, content: "ready" } };
    const receipt = { status: state, operations: [{ operation: "create", path }], exitCode: 0 };
    const server = await provider((_request, n) => {
      if (n === 1) return sse("chatCompletions", { calls: [call] });
      if (n === 2 || persistent) return { status: 503, data: JSON.stringify({ error: { message: "unavailable" } }) };
      return sse("chatCompletions", { text: "done" });
    });
    t.after(() => server.close());
    const project = { context: "Current project at /project", timezone: null, tempDirectory: tmpdir(), writable: true };
    let hostChanges = 0;
    const { frames } = await runSidecar(config(server.url, { project }), { frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      const reading = event.arguments.operation === "download";
      if (!reading) hostChanges++;
      const result = reading ? { error: "file_not_found" } : { error: null, receipt };
      write({ sandboxResult: { id: event.id, output: JSON.stringify(result), isError: false } });
    } });
    assert.equal(frames.at(-1).type, persistent ? "error" : "done");
    assert.equal(server.requests.length, persistent ? 7 : 3);
    assert.deepEqual(server.requests[1].body.messages, server.requests[2].body.messages);
    assert.equal(hostChanges, 1);
  });
}

test("read-only scope advertises only the four native readers plus time and TODOs", async t => {
  const server=await provider(()=>sse("chatCompletions",{text:"ok"}));
  t.after(()=>server.close());
  await runSidecar(config(server.url,{project:{context:"readonly",timezone:null,tempDirectory:tmpdir(),writable:false}}));
  assert.deepEqual(server.requests[0].body.tools.map(t=>t.function.name).sort(),
    ["ls","read_file","glob","grep","current_datetime","ask_user_question","write_todos"].sort());
});

for (const format of ["chatCompletions", "responses", "anthropicMessages"]) {
  test(format + " reads the supplied Windows PDF path and relays its contents", async t => {
    const windowsPath = String.raw`C:\Users\Ada\Desktop\示例 statement.pdf`;
    const mounted = "/mnt/c/Users/Ada/Desktop/示例 statement.pdf";
    const data = Buffer.from("%PDF-1.4\n" + " ".repeat(180000) + "\n%%EOF").toString("base64");
    const calls = [{ id: "pdf", name: "read_file", args: { file_path: windowsPath } }];
    const server = await provider((_request, n) => sse(format, n === 1 ? { calls } : { text: "done" }));
    t.after(() => server.close());
    const { frames } = await runSidecar(config(server.url, { format }), { frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      assert.deepEqual(event.arguments, { operation: "download", path: mounted });
      write({ sandboxResult: { id: event.id, output: JSON.stringify({ error: null, data }), isError: false } });
    } });
    assert.equal(frames.at(-1).type, "done");
    const body = server.requests[1].body;
    if (format === "chatCompletions") {
      const file = body.messages.at(-1).content.find(block => block.type === "file").file;
      assert.equal(file.filename, "示例 statement.pdf");
      assert.equal(file.file_data, "data:application/pdf;base64," + data);
    } else {
      assert.ok(JSON.stringify(body).includes(data), "PDF bytes reach the provider");
    }
  });
}

test("unscoped glob searches the workspace before falling back to mounted drives", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n === 1 ? {
    calls: [{ id: "locate", name: "glob", args: { pattern: "statement.pdf" } }],
  } : { text: "done" }));
  t.after(() => server.close());
  const operations = [];
  const { frames } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    operations.push(event.arguments.operation);
    if (event.arguments.operation === "driveGlob") assert.deepEqual(event.arguments, {
      operation: "driveGlob", path: "/mnt", pattern: "**/statement.pdf", projectFirst: true,
    });
    const output = event.arguments.operation === "run" ? { output: "", exitCode: 0, truncated: false }
      : { paths: ["/mnt/d/docs/statement.pdf"], truncated: true };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(output), isError: false } });
  } });
  assert.deepEqual(operations, ["run", "driveGlob"]);
  assert.match(frames.find(f => f.type === "tool" && f.call.status === "completed").call.output, /\/mnt\/d\/docs\/statement\.pdf/);
});

test("an unavailable Windows execute target never falls through to WSL", async t => {
  const server = await provider((_request, step) => sse("chatCompletions", step === 1
    ? { calls: [{ id: "host-unavailable", name: "execute", args: { runtime: "windows-cmd", command: "ver" } }] }
    : { text: "done" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url));
  assert.equal(frames.some(event => event.type === "sandboxRequest"), false);
  const failed = frames.find(event => event.type === "tool" && event.call.status === "failed");
  assert.match(failed.call.output, /Windows runtime.*unavailable/);
});

test("desktop execute forwards the WSL deadline and still rejects a host cwd", async () => {
  const requests = [];
  const backend = new DesktopSandbox({
    async callSandbox(_name, _id, args) {
      requests.push(JSON.parse(JSON.stringify(args)));
      return { output: JSON.stringify({ output: "", exitCode: 0, truncated: false }), isError: false };
    },
  }, true);
  const command = backend.commandTool();
  const run = args => backend.withCall({ id: "wsl-verify", name: "execute" }, () => command.invoke(args));
  await run({ command: "true" });
  await run({ command: "true", timeoutMs: 100 });
  await assert.rejects(run({ command: "true", cwd: "/project" }), /cwd is a Windows host option/);
  assert.deepEqual(requests, [
    { operation: "run", command: "true" },
    { operation: "run", command: "true", timeoutMs: 100 },
  ]);
});

test("two independent reads overlap, replies may reverse, and a write fences the next read", async t => {
  const image = id => ({ id, name: "read_file", args: { file_path: "/work/" + id + ".png" } });
  const calls = [image("first"), image("second"), { id: "barrier", name: "execute", args: { command: "true" } }, image("last")];
  const server = await provider((_request, n) => sse("chatCompletions", n === 1 ? { calls } : { text: "done" }));
  t.after(() => server.close());
  const requests = [];
  const reply = (event, write) => write({ sandboxResult: { id: event.id, isError: false,
    output: JSON.stringify(event.callId === "barrier" ? { output: "", exitCode: 0, truncated: false } : { data: pixels.png, error: null }) } });
  const { frames } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    requests.push(event);
    if (requests.length === 1) return;
    if (requests.length === 2) {
      assert.deepEqual(requests.map(item => item.callId), ["first", "second"]);
      reply(event, write);
      reply(requests[0], write);
    } else reply(event, write);
  } });
  assert.equal(frames.at(-1).type, "done");
  assert.deepEqual(requests.map(item => item.callId), ["first", "second", "barrier", "last"]);
  const events = frames.filter(f => f.type === "tool").map(f => f.call.id + ":" + f.call.status);
  assert.ok(events.indexOf("barrier:running") > Math.max(events.indexOf("first:completed"), events.indexOf("second:completed")));
  assert.ok(events.indexOf("last:running") > events.indexOf("barrier:completed"));
});
