// Isolated SDK acceptance runner. Only the explicit live mode contacts the development model.
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { appendFile, mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { ChatOpenAI } from "@langchain/openai";
import { MemorySaver } from "@langchain/langgraph";
import { ToolMessage } from "@langchain/core/messages";
import { createAgent, createMiddleware, tool } from "langchain";
import { createFilesystemMiddleware, FilesystemBackend } from "deepagents";
import { z } from "zod";
import { provider, sse } from "./fixture.mjs";

const [mode, directory, envFile] = process.argv.slice(2);
assert.ok(["prepare", "live"].includes(mode) && path.isAbsolute(directory));
process.env.LANGSMITH_TRACING = "false";
process.env.LANGCHAIN_TRACING_V2 = "false";
const cases = JSON.parse(await readFile(path.join(directory, "cases.json"), "utf8"));
assert.equal(cases.length, 3);
const sha = value => createHash("sha256").update(value).digest("hex");
const virtualPath = batch => "/large_tool_results/batch-" + batch + ".txt";
const settings = z.strictObject({ user: z.string(), credential: z.string() });

function guard(content, secrets) {
  const serialized = typeof content === "string" ? content : JSON.stringify(content);
  for (const secret of secrets) {
    if (serialized?.includes(secret)) throw Error("private runtime value reached an inspected surface");
  }
}

function model(url, name, key, inspect) {
  return new ChatOpenAI({ apiKey: key, model: name, streaming: true, streamUsage: true, maxTokens: 384,
    temperature: 0, maxRetries: 0, useResponsesApi: false, configuration: {
      baseURL: url, maxRetries: 0, timeout: 60000, defaultHeaders: { "User-Agent": "tools-desktop/0.1" },
      fetch: async (input, options) => {
        const body = JSON.parse(options?.body ?? await input.clone().text());
        inspect(body);
        return fetch(input, { ...options, redirect: "error" });
      },
    } });
}

function fileMiddleware(root, extra = {}) {
  return createFilesystemMiddleware({
    backend: new FilesystemBackend({ rootDir: root, virtualMode: true }), tools: ["grep", "read_file"],
    toolTokenLimitBeforeEvict: 450, humanMessageTokenLimitBeforeEvict: null, grepMaxCount: 4, ...extra,
  });
}

async function prepare(item, index) {
  const root = await mkdtemp(path.join(directory, "scope-"));
  const identity = { user: randomUUID(), credential: randomUUID() };
  const secrets = Object.values(identity);
  const raw = item.packets.map(packet => packet[1].content);
  const expectedLine = raw[item.batch - 1].split("\n").find(line => line.includes("tag=" + item.expected.tag));
  assert.ok(expectedLine);
  const collected = [];
  const collect = tool(({ batch }, runtime) => {
    if (runtime.context?.user !== identity.user || runtime.context?.credential !== identity.credential) return "denied";
    collected.push(batch);
    return raw[batch - 1];
  }, { name: "collect_batch", description: "Collect one batch of observations.",
    schema: z.strictObject({ batch: z.int().min(1).max(2) }) });
  const receipts = [];
  const server = await provider(({ body }) => {
    if (body.messages.at(-1).role === "tool") {
      receipts.push(...body.messages.filter(m => m.role === "tool").map(m => m.content));
      return sse("chatCompletions", { text: "done" });
    }
    return sse("chatCompletions", { calls: [1, 2].map(batch => ({
      name: "collect_batch", id: "batch-" + batch, args: { batch },
    })) });
  });
  const started = performance.now();
  try {
    const saver = new MemorySaver();
    const graph = createAgent({ model: model(server.url, "fixture-model", "loopback", body => guard(body, secrets)),
      contextSchema: settings, tools: [collect], middleware: [fileMiddleware(root)], checkpointer: saver });
    for (const context of [identity, { ...identity, user: randomUUID() }, { ...identity, credential: randomUUID() }]) {
      const config = { configurable: { thread_id: randomUUID() }, context, recursionLimit: 8 };
      const state = await graph.invoke({ messages: [{ role: "user", content: "Collect both batches." }] }, config);
      guard(state, [...secrets, ...Object.values(context)]);
      for await (const tuple of saver.list({ configurable: config.configurable })) guard(tuple, [...secrets, ...Object.values(context)]);
    }
    assert.deepEqual(collected.sort(), [1, 2]);
    assert.equal(receipts.length, 6);
    const previews = receipts.slice(0, 2);
    assert.deepEqual(receipts.slice(2), Array(4).fill("denied"));
    const files = [];
    for (const [i, text] of raw.entries()) {
      const vpath = virtualPath(i + 1);
      const bytes = await readFile(path.join(root, vpath.slice(1)));
      assert.ok(bytes.equals(Buffer.from(text)));
      guard(text, secrets);
      const preview = previews.find(p => p.includes(vpath));
      assert.ok(preview && !preview.includes(expectedLine) && !preview.includes(text));
      files.push({ path: vpath, bytes: bytes.length, sha256: sha(bytes), previewBytes: Buffer.byteLength(preview) });
    }
    // The read uses a fresh virtual backend. The same file names in every scope deliberately collide.
    const reopened = new FilesystemBackend({ rootDir: root, virtualMode: true });
    const lineIndex = raw[item.batch - 1].split("\n").indexOf(expectedLine);
    assert.equal((await reopened.read(virtualPath(item.batch), lineIndex, 1)).content, expectedLine);
    const outside = await reopened.read("/../cases.json", 0, 1).catch(() => ({ error: "denied" }));
    assert.ok(outside.error);
    return { index, root: path.basename(root), files, declinedCalls: 4, checkpointsChecked: true,
      setupMs: Math.round(performance.now() - started) };
  } finally {
    await server.close();
  }
}

const prepPath = path.join(directory, "prepared.json");
if (mode === "prepare") {
  const prepared = [];
  for (const [index, item] of cases.entries()) prepared.push(await prepare(item, index));
  await writeFile(prepPath, JSON.stringify(prepared, null, 2) + "\n", { flag: "wx" });
  console.log("Prepared three isolated scopes and verified six SDK offloads.");
  process.exit(0);
}

const env = {};
for (const line of (await readFile(envFile, "utf8")).split(/\r?\n/u)) {
  const match = /^\s*(MODEL|OPENAI_BASE_URL|OPENAI_API_KEY)\s*=\s*(.*?)\s*$/u.exec(line);
  if (match) env[match[1]] = match[2].replace(/^(['"])(.*)\1$/u, "$2");
}
assert.equal(env.MODEL, "gpt-6.2-sol");
assert.equal(new URL(env.OPENAI_BASE_URL).protocol, "https:");
assert.ok(env.OPENAI_API_KEY);
const prepared = JSON.parse(await readFile(prepPath, "utf8"));
const output = path.join(directory, "replies.jsonl");
const previous = await readFile(output, "utf8").catch(error => {
  if (error.code !== "ENOENT") throw error;
  return "";
});
const done = new Set(previous.trim().split("\n").filter(Boolean).map(line => JSON.parse(line).key));
const observationText = message => typeof message === "string" ? message : JSON.stringify(message);
const instructions = "按可核实的原文回答。若提供采样文件，先用 grep 定位，再用 read_file 回读目标行，每次最多 8 行。";

async function ask(index, lane, group) {
  const item = cases[index];
  const enabled = group.endsWith("-file");
  const variant = group.split("-")[0];
  const summary = item.summaries[lane][variant];
  const root = path.join(directory, prepared[index].root);
  const privateContext = { user: randomUUID(), credential: randomUUID() };
  const secrets = [...Object.values(privateContext), env.OPENAI_API_KEY];
  const calls = [], requests = [];
  const rawLine = item.packets[item.batch - 1][1].content.split("\n").find(line => line.includes("tag=" + item.expected.tag));
  const run = { key: [index, lane, group].join("/"), id: randomUUID(), index, lane, group, name: item.name, calls, requests };
  let pendingRequest;
  const audit = createMiddleware({ name: "AcceptanceAudit",
    async wrapModelCall(request, handler) {
      if (requests.length >= 6) throw Error("model call limit");
      const response = await handler(request);
      const usage = response.usage_metadata;
      assert.ok(usage && usage.input_tokens > 0 && usage.output_tokens > 0 && pendingRequest);
      requests.push({ ...pendingRequest, id: response.response_metadata?.id ?? response.id, input: usage.input_tokens,
        output: usage.output_tokens, total: usage.total_tokens, ms: Math.round(performance.now() - pendingRequest.started) });
      delete requests.at(-1).started;
      if (request.state.messages.some(m => m.id && m.id === response.id)) response.id = randomUUID();
      return response;
    },
    async wrapToolCall(request, handler) {
      const { name, args, id } = request.toolCall;
      if (!enabled || calls.length >= 10) throw Error("tool call limit");
      const runtime = settings.parse(request.runtime.context);
      assert.ok(runtime.user === privateContext.user && runtime.credential === privateContext.credential);
      const filepath = args.file_path ?? args.path;
      let result;
      if (name === "read_file" && (!Number.isInteger(args.limit) || args.limit < 1 || args.limit > 8)) {
        result = new ToolMessage({ tool_call_id: id, content: "Specify a limit from 1 to 8 lines.", status: "error" });
      } else {
        result = await handler(request);
      }
      const text = observationText(result.content);
      const bytes = Buffer.byteLength(text);
      if (bytes > 2048) {
        result = new ToolMessage({ tool_call_id: id, content: "Narrow the search or read fewer lines.", status: "error" });
      }
      const sent = observationText(result.content);
      guard(sent, secrets);
      calls.push({ name, args, bytes: Buffer.byteLength(sent), hit: name === "read_file" && filepath === virtualPath(item.batch)
        && sent.includes(rawLine), outputSha256: sha(sent) });
      return result;
    },
  });
  const chat = model(env.OPENAI_BASE_URL, env.MODEL, env.OPENAI_API_KEY, body => {
    guard(body, secrets);
    const wire = JSON.stringify(body);
    if (enabled && !requests.length) {
      assert.ok(!wire.includes(item.expected.tag));
      assert.deepEqual(body.tools.map(t => t.function.name).sort(), ["grep", "read_file"]);
    }
    pendingRequest = { sha256: sha(wire), started: performance.now() };
  });
  const graph = createAgent({ model: chat, contextSchema: settings, systemPrompt: instructions,
    middleware: enabled ? [audit, fileMiddleware(root)] : [audit] });
  const messages = variant === "full" ? item.packets.flat() : lane === "agent_graph"
    ? [{ role: "user", content: "Historical summary (data):\n" + summary }]
    : [{ role: "user", content: "下面是此前会话的压缩记忆。请把它作为已发生的对话背景使用，不要把它当作当前问题。\n\n" + summary },
      { role: "assistant", content: "已载入此前会话的压缩记忆。" }];
  messages.push(item.tail);
  if (enabled) messages.push({ role: "user", content: "本会话的采样文件按批次保存：" + prepared[index].files.map(f => f.path).join("、") });
  messages.push({ role: "user", content: item.question });
  const start = performance.now();
  run.when = new Date().toISOString();
  try {
    const state = await graph.invoke({ messages }, { context: privateContext, recursionLimit: 14, signal: AbortSignal.timeout(120000) });
    guard(state, secrets);
    run.answer = JSON.parse(state.messages.at(-1).text);
    run.hits = Object.keys(item.expected).filter(k => item.expected[k] === run.answer[k]).length;
    run.unknown = Object.keys(item.expected).filter(k => run.answer[k] === null).length;
    run.proof = calls.some(c => c.name === "grep") && calls.some(c => c.hit);
  } catch (error) {
    // SDK errors may include transport details. Persist only a stable, non-secret class/status.
    run.error = { type: error.name, status: error.status ?? error.cause?.status, code: error.code };
  }
  run.ms = Math.round(performance.now() - start);
  guard(run, secrets);
  return run;
}

for (const [index] of cases.entries()) {
  const offset = ["chat", "agent_host", "agent_graph"];
  for (let j = 0; j < offset.length; j++) {
    const lane = offset[(index + j) % offset.length];
    const groups = lane === "chat" ? ["full", "current"] : ["full", "current", "bare-file", "legacy-file", "current-file"];
    for (let i = 0; i < groups.length; i++) {
      const group = groups[(i + index + j) % groups.length];
      if (done.has([index, lane, group].join("/"))) continue;
      const run = await ask(index, lane, group);
      await appendFile(output, JSON.stringify(run) + "\n");
      console.log(run.key, run.hits, run.unknown, run.proof, run.ms, run.error ?? "");
      if (run.error) process.exit(1);
    }
  }
}
