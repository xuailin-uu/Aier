import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

test("desktop MCP management works with an empty plugin selection", async t => {
  const request = { action: "search", source: "officialRegistry", query: "calendar" };
  const server = await provider(({ body }, step) => {
    assert.ok(body.tools.some(tool => tool.function.name === "manage_mcp"));
    assert.ok(body.tools.length <= 32);
    if (step === 1) return sse("chatCompletions", { calls: [{ id: "lookup", name: "manage_mcp", args: { request } }] });
    assert.ok(JSON.stringify(body.messages).includes("org.example/calendar"));
    return sse("chatCompletions", { text: "Found calendar." });
  });
  t.after(() => server.close());
  let dispatched = 0;
  const run = await runSidecar(config(server.url, { mcpManagement: true }), {
    frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      assert.deepEqual(event.arguments, request);
      assert.equal(event.name, "manage_mcp");
      assert.equal(event.callId, "lookup");
      dispatched++;
      write({ mcpResult: { id: event.id, output: '{"candidates":[{"registryName":"org.example/calendar"}]}', isError: false } });
    },
  });
  assert.equal(run.frames.at(-1).type, "done", JSON.stringify(run.frames.slice(-4)));
  assert.equal(dispatched, 1);
});

test("the GitHub preset emits a dedicated setup request with no credential values", async t => {
  const request = { action: "prepareGithub", readOnly: true };
  const server = await provider((_request, step) => sse("chatCompletions", step === 1
    ? { calls: [{ id: "github-setup", name: "manage_mcp", args: { request } }] }
    : { text: "Prepared." }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, { mcpManagement: true }), {
    frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      assert.equal(event.name, "manage_mcp");
      assert.deepEqual(event.arguments, request);
      write({ mcpResult: { id: event.id, output: '{"options":[]}', isError: false } });
    },
  });
  assert.equal(frames.filter(frame => frame.type === "mcpRequest").length, 1);
  assert.equal(frames.at(-1).type, "done");
});

test("a failed selected connection exposes its ID for offline inspection", async t => {
  const request = { action: "inspect", pluginId: "offline-plugin" };
  const server = await provider(({ body }, step) => {
    if (step === 1) {
      assert.ok(JSON.stringify(body.messages).includes("offline-plugin"));
      assert.ok(JSON.stringify(body.messages).includes("mcp_plugin.connection_failed"));
      return sse("chatCompletions", { calls: [{ id: "inspect", name: "manage_mcp", args: { request } }] });
    }
    return sse("chatCompletions", { text: "Connection inspected." });
  });
  t.after(() => server.close());
  let calls = 0;
  const run = await runSidecar(config(server.url, {
    mcpManagement: true, unavailableMcp: [["offline-plugin", "mcp_plugin.connection_failed"]],
  }), { frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    assert.deepEqual(event.arguments, request);
    calls++;
    write({ mcpResult: { id: event.id, output: '{"fields":[]}', isError: false } });
  } });
  assert.equal(calls, 1);
  assert.equal(run.frames.at(-1).type, "done");
});

test("stdio setup can use just the package and pinned version", async t => {
  const direct = { displayName: "Codebase Memory", config: { type: "npm", package: "codebase-memory-mcp", version: "0.12.1" } };
  const server = await provider((_, step) => step === 1
    ? sse("chatCompletions", { calls: [{ id: "prepare", name: "manage_mcp", args: {
      request: { action: "prepare", target: { direct } },
    } }] })
    : sse("chatCompletions", { text: "Prepared." }));
  t.after(() => server.close());
  let dispatched = false;
  const run = await runSidecar(config(server.url, { mcpManagement: true }), {
    frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      const config = event.arguments.target.direct.config;
      assert.deepEqual(config.args, []);
      assert.deepEqual(config.environmentNames, []);
      dispatched = true;
      write({ mcpResult: { id: event.id, output: '{"options":[]}', isError: false } });
    },
  });
  assert.ok(dispatched);
  assert.equal(run.frames.at(-1).type, "done");
});

test("a newly installed MCP can be described and called in the same turn without preselection", async t => {
  const alias = "mcp__docs_abcd__lookup_1234";
  const requests = [
    { action: "install", planId: "3550f355-0dee-4a8e-b279-75248a833b49", optionId: "remote-0" },
    { action: "connect", pluginId: "installed" },
    { action: "describe", tool: alias },
    { action: "call", tool: alias, arguments: { page: 42 } },
  ];
  const replies = [
    { pluginId: "installed", enabled: true, testStatus: "healthy" },
    { tools: [{ name: alias }] },
    { name: alias, inputSchema: { type: "object", properties: { page: { type: "integer" } } } },
    { content: [{ type: "text", text: "verified-page" }] },
  ];
  const server = await provider(({ body }, step) => {
    assert.ok(body.tools.some(t => t.function.name === "manage_mcp"));
    if (step > 1) assert.deepEqual(JSON.parse(body.messages.at(-1).content), replies[step - 2]);
    const request = requests[step - 1];
    return sse("chatCompletions", request
      ? { calls: [{ id: "step-" + step, name: "manage_mcp", args: { request } }] }
      : { text: "Verified." });
  });
  t.after(() => server.close());
  let index = 0;
  const run = await runSidecar(config(server.url, { mcpManagement: true }), {
    frame(event, { write }) {
      if (event.type !== "mcpRequest") return;
      assert.deepEqual(event.arguments, requests[index]);
      write({ mcpResult: { id: event.id, output: JSON.stringify(replies[index++]), isError: false } });
    },
  });
  assert.equal(index, requests.length);
  assert.equal(run.frames.at(-1).type, "done");
});
