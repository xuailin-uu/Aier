import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const root = "/project/static";
const files = ["app.js", "index.html", "styles.css"];
const verified = {
  status: "written_and_verified", error: null, exitCode: 0, partial: false, listingTruncated: false,
  operations: files.map(file => ({ path: root + "/" + file, operation: "create" })),
  readback: Object.fromEntries(files.map(file => [root + "/" + file, "a".repeat(64)])),
};
const verify = ["project", { op: "call", target: "changes", input: { action: "verify", command: "check" } }];
const ls = ["search", { path: root }];
const inner = ["search", { path: root, pattern: "*" }];
const outer = ["search", { path: "/project", pattern: "static/*" }];
const run = ["bash", { command: "true" }];
const task = crypto.randomUUID();
const page = (call, offset, end) => ["read", {
  path: "/conversation/evidence/" + task + "/" + Buffer.from(String(call)).toString("hex") + ".txt",
  offset, target: end ? { kind: "range", end } : { kind: "end" },
}];
const question = ["ask_user", { questions: [{ question: "选择范围？", options: ["甲", "乙"] }] }];

async function replay(t, calls, { team = true, replies = {}, retryAt } = {}) {
  const server = await provider((_, n) => {
    if (n === retryAt) return { status: 503, data: "{}" };
    if (n > retryAt) n--;
    const entry = calls[n - 1];
    return sse("chatCompletions", entry
      ? { calls: [{ name: entry[0], args: entry[1], id: String(92 + n) }] }
      : { text: "done" });
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const { frames, text } = await runSidecar(config(server.url, {
    toolProtocol: undefined, contextLimit: 128000, session: { thread: crypto.randomUUID(), task, resume: false },
    ...(team && { teamRead: true, teamSource: false }),
    project: { context: "Current project at /project", timezone: null, tempDirectory: tmpdir(), writable: true },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      const { op, kind, source, call, offset } = event.request;
      const value = op === "admit" ? ++counts[kind] : op === "readEvidence"
        ? { text: "page " + offset, source, call, offset, next: offset + 2048 } : null;
      write({ storageResult: { id: event.id, value } });
    }
    if (event.type === "questionRequest") {
      write({ questionResult: { id: event.id, output: '{"answers":[{"answer":"甲"}]}', isError: false } });
    }
    if (event.type !== "sandboxRequest") return;
    const listing = files.map(file => "100\t123\tf\t" + root + "/" + file).join("\n");
    const reply = { output: event.name === "ls" || event.name === "glob" ? listing : "ok",
      partial: false, truncated: false, exitCode: 0, error: null,
      ...(event.name === "execute" && { receipt: { partial: false, listingTruncated: false, exitCode: 0, error: null } }),
      ...(event.arguments.operation === "verifyEdit" && { receipt: verified }), ...replies[event.callId] };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(reply), isError: false } });
  } });
  assert.equal(text, "done", JSON.stringify(frames.at(-1)));
  const receipts = frames.filter(e => e.type === "tool" && e.call.status !== "running").map(e => e.call);
  assert.equal(receipts.length, calls.length, JSON.stringify(receipts.map(r => [r.id, r.name, r.status])));
  assert.equal(counts.tool, calls.length);
  const dispatched = frames.filter(e => e.type === "sandboxRequest").map(e => Number(e.callId));
  const repliesSent = server.requests.at(-1).body.messages.filter(m => m.role === "tool");
  return { frames, receipts, dispatched, repliesSent };
}

test("team writeback reuses the original listing across receipt pages, other reads and plan updates", async t => {
  const calls = [
    verify, page(93, 0, 2048), page(89, 0, 2048), page(93, 38500), ls, inner, outer, run,
    page(100, 0, 2048), outer, inner, outer, page(93, 39300), page(89, 0, 512), outer, page(93, 39370), ls, outer,
    ["read", { path: root + "/index.html" }], outer, ["plan", { add: ["Finalize"] }], outer,
    page(93, 39408), question, ["plan", { complete: 1 }],
  ];
  const { frames, receipts, dispatched, repliesSent } = await replay(t, calls);
  assert.deepEqual(frames.filter(e => e.type === "storage" && e.request.op === "readEvidence").map(e =>
    [Number(e.request.call), e.request.offset, e.request.target.kind]), [
    [93, 0, "range"], [89, 0, "range"], [93, 38500, "end"], [100, 0, "range"],
    [93, 39300, "end"], [89, 0, "range"], [93, 39370, "end"], [93, 39408, "end"],
  ]);
  assert.equal(frames.filter(e => e.type === "questionRequest").length, 1);
  assert.equal(receipts.filter(r => r.status === "failed").length, 0);
  assert.deepEqual(dispatched, [93, 97, 98, 99, 100, 102, 103, 109, 111]);
  assert.equal(receipts.find(c => c.id === "102").output, files.map(file => "static/" + file).join("\n"));
  for (const id of ["104", "107", "110", "112", "114"]) {
    const receipt = JSON.parse(receipts.find(c => c.id === id).output);
    assert.equal(receipt.status, "reused_read");
    assert.equal(receipt.sourceCallId, "102");
    assert.equal(receipt.sourceStep, 10);
    assert.equal(receipt.executed, false);
    assert.equal(receipt.reused, true);
    assert.match(repliesSent.find(m => m.tool_call_id === id).content, /102.*no new evidence/i);
  }
});

test("repeated ls uses its own receipt, while different roots, patterns and writes require new reads", async t => {
  const { dispatched, receipts } = await replay(t, [
    ls, ls, verify, ls, ls, inner, outer, ["search", { path: root, pattern: "*.js" }], inner,
    run, inner, inner, ["project", { op: "call", target: "changes", input: { action: "begin" } }], inner, inner,
  ]);
  assert.deepEqual(dispatched, [93, 94, 95, 96, 98, 99, 100, 102, 103, 105, 106, 107]);
  for (const [id, source] of [["97", "96"], ["101", "98"], ["104", "103"]]) {
    assert.equal(JSON.parse(receipts.find(c => c.id === id).output).sourceCallId, source);
  }
});

test("incomplete responses and external searches never suppress another query", async t => {
  const external = ["search", { path: "/external", pattern: "*" }];
  const drive = ["search", { path: "/project", pattern: "/mnt/c/*.js" }];
  const { dispatched } = await replay(t, [
    verify, ls, ls, ls, ls, ls, inner, inner, inner, external, external, drive, drive,
  ], { replies: {
    94: { truncated: true }, 95: { partial: true }, 96: { exitCode: 1 }, 97: { error: "io" },
    99: { output: "unparseable" }, 100: { truncated: true },
    104: { paths: ["/mnt/c/app.js"] }, 105: { paths: ["/mnt/c/app.js"] },
  } });
  assert.deepEqual(dispatched, Array.from({ length: 13 }, (_, i) => i + 93));
});

test("an ordinary run or a missing readback never opts into team reuse", async t => {
  const sequence = [verify, outer, outer];
  assert.deepEqual((await replay(t, sequence, { team: false })).dispatched, [93, 94, 95]);
  assert.deepEqual((await replay(t, sequence, { replies: { 93: { receipt: { ...verified, readback: {} } } } })).dispatched,
    [93, 94, 95]);
});

test("a recovered proposal, a failed command or a user decision invalidates an earlier listing", async t => {
  const recovered = await replay(t, [verify, ls, ls], { retryAt: 3 });
  assert.deepEqual(recovered.dispatched, [93, 94, 95]);
  const failed = await replay(t, [verify, outer, run, outer, outer], {
    replies: { 95: { exitCode: 1, receipt: { exitCode: 1, error: "failed" } } },
  });
  assert.deepEqual(failed.dispatched, [93, 94, 95, 96, 97]);
  const answered = await replay(t, [verify, outer, question, outer]);
  assert.deepEqual(answered.dispatched, [93, 94, 96]);
});
