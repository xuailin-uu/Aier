import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import path from "node:path";

const dist = process.env.TOOLS_DESKTOP_TEST_AGENT_DIST ?? fileURLToPath(new URL("../dist/", import.meta.url));
if (!path.isAbsolute(dist)) throw Error("The test resource directory must be absolute");
export const bundled = [path.join(dist, process.platform === "win32" ? "node.exe" : "node"),
  "--max-old-space-size=224", "--v8-pool-size=2", path.join(dist, "runtime.mjs")];
export const toolDef = name => ({ name, description: "Read fixture value", inputSchema: {
  type: "object", properties: { value: { type: "number" } }, required: ["value"], additionalProperties: false } });
export const config = (baseUrl, options = {}) => ({ model: "fixture-model", apiKey: "test-secret", baseUrl,
  format: "chatCompletions", parameters: { temperature: 0.2, max_tokens: 128 }, contextLimit: 16000,
  // Most existing fixtures pin the previous wire contract. New contract tests omit this field.
  toolProtocol: "legacy", messages: [{ role: "user", content: "Query the fixture." }], ...options });

export async function provider(respond) {
  const requests = [];
  const server = createServer(async (req, res) => {
    try {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const request = { path: req.url, headers: req.headers, body: JSON.parse(Buffer.concat(chunks)) };
      requests.push(request);
      const response = await respond(request, requests.length);
      res.writeHead(response.status ?? 200, { "content-type": response.status ? "application/json" : "text/event-stream",
        connection: "close", ...response.headers });
      if (response.chunks) {
        for await (const part of response.chunks) res.write(part);
      }
      res.end(response.data);
    } catch { res.writeHead(500); res.end("{}"); }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return { url: "http://127.0.0.1:" + server.address().port + "/fixture", requests,
    async close() { const closed = once(server, "close"); server.close(); server.closeAllConnections(); await closed; } };
}

export async function runSidecar(payload, { command = bundled, cwd, frame, initial = [], expectCrash = false, writeInitial, onSpawn, acceptImage, timeoutMs = 25000, environment = process.env } = {}) {
  const start = performance.now();
  const child = spawn(command[0], command.slice(1), { cwd, windowsHide: true, stdio: ["pipe", "pipe", "pipe"],
    env: { ...environment, NODE_OPTIONS: "", NODE_PATH: "", NODE_DISABLE_COMPILE_CACHE: "1", UV_THREADPOOL_SIZE: "2",
      LANGSMITH_TRACING: "false", LANGCHAIN_TRACING_V2: "false" } });
  const frames = [], timings = {};
  let stderrBytes = 0;
  child.stderr.on("data", data => { stderrBytes += data.length; });
  child.stdin.on("error", () => {});
  const closed = once(child, "close");
  const write = value => child.stdin.write(JSON.stringify(value) + "\n");
  const timeout = setTimeout(() => child.kill(), timeoutMs);
  const cancel = () => child.stdin.end();
  const lines = createInterface({ input: child.stdout });
  try {
    onSpawn?.(child.pid);
    if (writeInitial) writeInitial(child.stdin);
    else child.stdin.write([payload, ...initial].map(value => JSON.stringify(value)).join("\n") + "\n");
    for await (const line of lines) {
      const event = JSON.parse(line);
      frames.push(event);
      const elapsed = performance.now() - start;
      if (event.type === "diagnostic" && event.stage === "runtime") timings.ready ??= elapsed;
      if (event.type === "diagnostic" && event.stage === "model" && event.outcome === "started") timings.model ??= elapsed;
      if (event.type === "delta") timings.firstText ??= elapsed;
      if (event.type === "done" || event.type === "error") {
        timings.terminal = elapsed;
        child.stdin.end();
      }
      if (event.type === "generatedImage") {
        const decision = await acceptImage?.(event);
        write({ storageResult: { id: event.requestId, ...(decision ?? { value: true }) } });
      }
      await frame?.(event, { write, cancel, frames });
    }
    const [code, signal] = await closed;
    if (expectCrash) assert.ok(signal || code !== 0, "expected forced process exit");
    else {
    assert.equal(signal, null, "sidecar terminated before clean exit");
    assert.equal(code, 0, "sidecar failed before protocol completion, stderr bytes " + stderrBytes);
    }
    timings.reaped = performance.now() - start;
    const text = frames.reduce((visible, event) =>
      event.type === "textSnapshot" ? event.text : event.type === "delta" ? visible + event.text : visible, "");
    return { frames, timings, pid: child.pid, text, stderrBytes };
  } finally {
    clearTimeout(timeout);
    lines.close();
    child.stdin.destroy();
    if (child.exitCode === null && !child.signalCode) child.kill();
    await closed;
  }
}

export function sse(format, { text = "", calls = [], truncated = false, serverSearch = false, images = [] } = {}) {
  const events = [];
  const send = (type, object) => events.push((format === "chatCompletions" ? "" : "event: " + type + "\n") +
    "data: " + JSON.stringify(object) + "\n\n");
  if (format === "chatCompletions") {
    const chunk = (delta, finish_reason, usage) => send("", { id: "chat", object: "chat.completion.chunk", model: "fixture-model",
      created: 1, choices: [{ index: 0, delta, finish_reason }], usage });
    chunk({ role: "assistant", content: text || undefined, tool_calls: calls.length ? calls.map((c, index) => ({
      index, id: c.id, type: "function", function: { name: c.name, arguments: JSON.stringify(c.args) } })) : undefined }, null);
    chunk({}, truncated ? "length" : calls.length ? "tool_calls" : "stop", { prompt_tokens: 12, completion_tokens: 3, total_tokens: 15 });
    events.push("data: [DONE]\n\n");
  } else if (format === "anthropicMessages") {
    const event = (type, data) => send(type, { type, ...data });
    event("message_start", { message: { id: "msg", type: "message", role: "assistant", model: "fixture-model",
      content: [], stop_reason: null, usage: { input_tokens: 12, output_tokens: 0 } } });
    let index = 0;
    if (serverSearch) {
      for (const content_block of [
        { type: "server_tool_use", id: "ws", name: "web_search", input: {} },
        { type: "web_search_tool_result", tool_use_id: "ws", content: [{ type: "web_search_result", url: "https://example.org/", title: "Example", encrypted_content: "hidden" }] },
      ]) {
        event("content_block_start", { index, content_block });
        if (content_block.type === "server_tool_use") {
          for (const partial_json of ['{"query":', '"fixtures"}']) event("content_block_delta", { index, delta: { type: "input_json_delta", partial_json } });
        }
        event("content_block_stop", { index: index++ });
      }
    }
    if (text) {
      event("content_block_start", { index, content_block: { type: "text", text: "" } });
      event("content_block_delta", { index, delta: { type: "text_delta", text } });
      event("content_block_stop", { index: index++ });
    }
    for (const call of calls) {
      event("content_block_start", { index, content_block: { type: "tool_use", id: call.id, name: call.name, input: {} } });
      event("content_block_delta", { index, delta: { type: "input_json_delta", partial_json: JSON.stringify(call.args) } });
      event("content_block_stop", { index: index++ });
    }
    event("message_delta", { delta: { stop_reason: truncated ? "max_tokens" : calls.length ? "tool_use" : "end_turn" }, usage: { output_tokens: 3 } });
    event("message_stop", {});
  } else {
    const response = { id: "resp", object: "response", created_at: 1, model: "fixture-model", status: "in_progress", output: [] };
    const event = (type, data) => send(type, { type, sequence_number: events.length, ...data });
    event("response.created", { response });
    for (const [index, data] of images.entries()) {
      const item = { type: "image_generation_call", id: "image_" + index, status: "in_progress", result: null };
      event("response.output_item.added", { output_index: index, item });
      item.status = "completed";
      item.result = data;
      event("response.output_item.done", { output_index: index, item });
      response.output.push(item);
    }
    if (serverSearch) {
      const item = { type: "web_search_call", id: "ws", status: "in_progress" };
      event("response.output_item.added", { output_index: 0, item });
      item.status = "completed";
      item.action = { type: "search", query: "fixtures", sources: [{ type: "url", url: "https://example.org/" }] };
      event("response.output_item.done", { output_index: 0, item });
      response.output.push(item);
    }
    if (text) {
      const item = { type: "message", id: "msg", role: "assistant", status: "in_progress", content: [] };
      const indices = { item_id: item.id, output_index: response.output.length, content_index: 0 };
      event("response.output_item.added", { output_index: response.output.length, item });
      event("response.content_part.added", { ...indices, part: { type: "output_text", text: "", annotations: [] } });
      event("response.output_text.delta", { ...indices, delta: text });
      event("response.output_text.done", { ...indices, text });
      item.content = [{ type: "output_text", text, annotations: [] }]; item.status = "completed";
      event("response.output_item.done", { output_index: response.output.length, item });
      response.output.push(item);
    }
    for (const c of calls) {
      const index = response.output.length;
      const item = { type: "function_call", id: "fc_" + c.id, call_id: c.id, name: c.name, arguments: "" };
      event("response.output_item.added", { output_index: index, item });
      item.arguments = JSON.stringify(c.args);
      event("response.function_call_arguments.delta", { item_id: item.id, output_index: index, delta: item.arguments });
      event("response.function_call_arguments.done", { item_id: item.id, output_index: index, arguments: item.arguments });
      event("response.output_item.done", { output_index: index, item });
      response.output.push(item);
    }
    response.status = truncated ? "incomplete" : "completed";
    if (truncated) response.incomplete_details = { reason: "max_output_tokens" };
    response.usage = { input_tokens: 12, output_tokens: 3, total_tokens: 15 };
    event("response." + response.status, { response });
  }
  return { data: events.join("") };
}
