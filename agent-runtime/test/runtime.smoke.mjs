import assert from "node:assert/strict";
import { mkdtemp, rmdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

test("standalone package sends a turn with an empty executable search path", async t => {
  const server = await provider(() => sse("chatCompletions", {text:"portable"}));
  t.after(() => server.close());
  const directory = await mkdtemp(path.join(tmpdir(), "toolbox-agent-"));
  t.after(() => rmdir(directory));
  const { frames, text } = await runSidecar(config(server.url), {
    cwd: directory,
    environment: { SystemRoot: process.env.SystemRoot, WINDIR: process.env.WINDIR, PATH:"" },
  });
  assert.equal(text, "portable");
  assert.equal(frames.at(-1).type, "done");
});

for (const [format, endpoint] of [["chatCompletions", "/chat/completions"], ["responses", "/responses"], ["anthropicMessages", "/messages"]]) {
  test(format + " forwards the selected model, parameters, text and image attachment", async t => {
    const server = await provider(() => sse(format, {text:"ok"}));
    t.after(() => server.close());
    const data = "iVBORw0KGgo=";
    const { frames } = await runSidecar(config(server.url, { format, model:"selected-v2",
      parameters:{temperature:0.7,top_p:0.8,max_output_tokens:512},
      messages:[{role:"user",content:[{type:"text",text:"read attachment"},
        {type:"image_url",image_url:{url:"data:image/png;base64," + data}}]}] }));
    assert.equal(frames.at(-1).type, "done");
    const body = server.requests[0].body;
    assert.equal(body.model, "selected-v2");
    assert.equal(body.temperature, 0.7);
    assert.equal(body.top_p, 0.8);
    assert.equal(body.max_output_tokens ?? body.max_tokens ?? body.max_completion_tokens, 512);
    const input = JSON.stringify(body.input ?? body.messages);
    assert.ok(input.includes(data) && input.includes("read attachment"));
  });
  for (const withTool of [false, true]) test(format + (withTool ? " MCP round trip" : " streamed text"), async t => {
    const name = "mcp__fixture__read", marker = "工具结果🕰️";
    const server = await provider((request, n) => {
      if (n === 1 && withTool) return sse(format, { text: "查询", calls: [{ id: "one", name, args: { value: 1 } }] });
      const seen = JSON.stringify(request.body).includes(marker);
      return sse(format, { text: withTool && !seen ? "missing tool result" : "结果" + marker });
    });
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format, mcpTools: withTool ? [toolDef(name)] : [] }), {
      frame(f, { write }) { if (f.type === "mcpRequest") write({ mcpResult: { id: f.id, output: marker, isError: false } }); } });
    assert.deepEqual(result.frames.at(-1), { type: "done", input_tokens: 12, output_tokens: 3 }, JSON.stringify(result.frames.slice(-4)));
    assert.equal(result.text, (withTool ? "查询\n\n" : "") + "结果" + marker);
    assert.equal(server.requests.length, withTool ? 2 : 1);
    assert.deepEqual(result.frames.filter(f => f.type === "tool").map(f => f.call.status), withTool ? ["running", "completed"] : []);
    for (const req of server.requests) {
      assert.equal(req.path, "/fixture" + endpoint);
      assert.equal(req.headers.authorization, "Bearer test-secret");
      if (format === "anthropicMessages") { assert.equal(req.headers["x-api-key"], "test-secret"); assert.ok(req.headers["anthropic-version"]); }
      assert.equal(req.body.temperature, 0.2);
      assert.deepEqual(req.body.tools.map(tool => tool.function?.name ?? tool.name).sort(), withTool ? ["current_datetime", name] : ["current_datetime"]);
    }
  });
}
