import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const components = [{ id: "root", component: "Text", text: "Friday at 11" }];
const call = {
  id: "view-call",
  name: "render_ui",
  args: { componentsJson: JSON.stringify(components), dataModelJson: "{}" },
};
const answer = "Friday at 11 is available.";

for (const format of ["chatCompletions", "responses", "anthropicMessages", "gemini"]) {
  test("enabled reply UI publishes in " + format, async t => {
    const server = await provider((_, step) => {
      if (format === "gemini") {
        const part = step === 1
          ? { functionCall: { name: call.name, args: call.args }, thoughtSignature: "fixture-signature" }
          : { text: answer };
        return { data: "data: " + JSON.stringify({ candidates: [{ content: { parts: [part] }, finishReason: "STOP" }] }) + "\n\n" };
      }
      return sse(format, step === 1 ? { calls: [call] } : { text: answer });
    });
    t.after(() => server.close());

    const step = { model: 0, tool: 0 };
    const publications = [];
    const response = await runSidecar(config(server.url, {
      format,
      toolProtocol: undefined,
      renderUiEnabled: true,
      messages: [{ role: "user", content: "Help me choose between two times on Friday." }],
      session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    }), { frame(event, { write }) {
      if (event.type !== "storage") return;
      const request = event.request;
      if (request.op === "publishSurface") publications.push(request.surface.createSurface);
      const value = request.op === "admit" ? ++step[request.kind]
        : request.op === "publishSurface" ? { surfaceId: "saved-view" } : null;
      write({ storageResult: { id: event.id, value } });
    } });

    assert.equal(response.text, answer, JSON.stringify(response.frames.at(-1)));
    const first = server.requests[0].body;
    const tools = format === "gemini" ? first.tools.flatMap(tool => tool.functionDeclarations ?? [])
      : first.tools.map(tool => tool.function ?? tool);
    const tool = tools.find(tool => tool.name === "render_ui");
    const schema = tool.parameters ?? tool.input_schema ?? tool.parametersJsonSchema;
    assert.doesNotMatch(JSON.stringify(schema), /\x24(?:ref|defs)/);
    assert.deepEqual(schema.required, ["componentsJson"]);
    assert.deepEqual(publications.map(published => published.components), [components]);
    assert.match(JSON.stringify(server.requests[1].body), /saved-view/);
  });
}

test("disabled reply UI stays out of model requests and cannot publish", async t => {
  const server = await provider((_, step) => sse("chatCompletions",
    step === 1 ? { calls: [call] } : { text: answer }));
  t.after(() => server.close());

  const counts = { model: 0, tool: 0 };
  const storage = [];
  await runSidecar(config(server.url, {
    toolProtocol: undefined,
    renderUiEnabled: false,
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type !== "storage") return;
    storage.push(event.request.op);
    write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
  } });
  assert.ok(server.requests.length > 0);
  for (const request of server.requests) {
    assert.equal(request.body.tools.some(item => item.function?.name === "render_ui"), false);
  }
  assert.ok(!storage.includes("publishSurface"));
  assert.equal(counts.tool, 0);
});


test("enabled reply UI is optional for a simple question and rejects malformed view input", async t => {
  const counts = { model: 0, tool: 0 };
  for (const malformed of [false, true]) {
    const server = await provider((_, step) => sse("chatCompletions",
      malformed && step === 1 ? { calls: [{ ...call, args: { componentsJson: "not JSON" } }] } : { text: answer }));
    t.after(() => server.close());
    const response = await runSidecar(config(server.url, {
      toolProtocol: undefined,
      renderUiEnabled: true,
      messages: [{ role: "user", content: "Is 11:00 in the morning?" }],
      session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    }), { frame(event, { write }) {
      if (event.type !== "storage") return;
      assert.notEqual(event.request.op, "publishSurface");
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    } });
    assert.equal(response.text, answer);
    assert.notEqual(server.requests[0].body.tool_choice, "required");
    if (malformed) assert.match(JSON.stringify(server.requests[1].body), /Invalid Basic Catalog JSON/);
    else assert.equal(server.requests.length, 1);
  }
});
