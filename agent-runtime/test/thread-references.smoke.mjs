import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const id = "01a2a694-576e-7ff0-a5c3-1705edf412d5";
const data = "linked project fixture text";
const reference = { id, status: "available" };
const request = { action: "readProject", id, path: ["README.md"] };

for (const fetchReference of [false, true]) {
  test(`session reference only sends project text when requested: ${fetchReference}`, async t => {
    const server = await provider((_, step) => sse("chatCompletions", fetchReference && step === 1
      ? { calls: [{ id: "ref", name: "read_thread_reference", args: { request } }] }
      : { text: "Done." }));
    t.after(() => server.close());
    const reads = [];
    const counts = { model: 0, tool: 0 };
    const result = await runSidecar(config(server.url, {
      toolProtocol: "concise",
      session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
      messages: [{ role: "user", content: `Work with Aier://threads/${id} if needed.` }],
      threadReferences: [reference],
    }), { frame(event, { write }) {
      if (event.type === "storage") {
        const value = event.request.op === "admit" ? ++counts[event.request.kind] : null;
        write({ storageResult: { id: event.id, value } });
      }
      if (event.type === "sandboxRequest") {
        assert.equal(event.name, "read_thread_reference");
        reads.push(event.arguments);
        write({ sandboxResult: { id: event.id, output: JSON.stringify({ content: data }), isError: false } });
      }
    } });
    assert.equal(result.text, "Done.");
    const [first, second] = server.requests.map(item => item.body);
    assert.ok(first.tools.some(tool => tool.function?.name === "read_thread_reference"));
    assert.ok(first.messages.some(message => typeof message.content === "string" && message.content.includes(JSON.stringify(reference))));
    assert.ok(!JSON.stringify(first).includes(data));
    assert.deepEqual(reads, fetchReference ? [request] : []);
    if (fetchReference) assert.equal(JSON.parse(second.messages.find(message => message.tool_call_id === "ref").content).content, data);
    else assert.equal(server.requests.length, 1);
  });
}
