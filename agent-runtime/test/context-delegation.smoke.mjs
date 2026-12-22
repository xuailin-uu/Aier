import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

// The SDK's locked tokenizer ships these ranks locally. Never fetch vocabulary or use fixture usage as a bill.
const requireCore = createRequire(import.meta.resolve("@langchain/core/utils/tiktoken"));
const { Tiktoken } = requireCore("js-tiktoken/lite");
const encoding = new Tiktoken(requireCore("js-tiktoken/ranks/cl100k_base"));
const files = ["events", "routing", "archive"];
const assignment = "Read /project/events.txt, /project/routing.txt and /project/archive.txt in order. Report ticket, zone and the archive receipt.";
const call = (id, name, args) => ({ id, name, args });
const field = (text, name) => text.match(new RegExp("\\b" + name + "=([A-Za-z0-9_-]+)"))?.[0];
const receiptIn = text => {
  const match = /read_evidence\s+(\{[^{}\n]+\})/.exec(text);
  if (!match) throw Error("Actionable evidence receipt missing");
  const { source, call, offset } = JSON.parse(match[1]);
  assert.equal(typeof source, "string");
  assert.equal(typeof call, "string");
  assert.equal(offset, 0);
  return "read_evidence " + JSON.stringify({ source, call, offset });
};

function modelContext(body) {
  return body.messages.map(message => Array.isArray(message.content) ? message.content.map(block => block.text).join("\n") : message.content).join("\n");
}

function report(text) {
  const ticket = field(text, "ticket");
  const zone = field(text, "zone");
  assert.ok(ticket && zone, "Both findings must be present in the model request");
  return [ticket, zone, receiptIn(text)].join("\n");
}

function caseData(index) {
  const noise = "AUDIT_NOISE normal periodic sample\n";
  const samples = noise.repeat(46 + index * 9);
  // Pair both lanes on the same IDs while keeping each run's host store isolated.
  const ids = Array.from({ length: 6 }, (_, i) => `aeed8263-09a0-4f0d-a626-3c6fe1${String(index * 100 + i).padStart(6, "0")}`);
  return { ids, noise, ticket: "ticket=CASE_" + index, zone: "zone=WEST_" + index, blind: "blind=OBS_" + index,
    files: [samples + "ticket=CASE_" + index, samples + "zone=WEST_" + index,
      noise.repeat(28) + " blind=OBS_" + index + "\n" + ("archived optional details ".repeat(5) + "\n").repeat(65)] };
}

async function exercise(sample, delegated) {
  const [thread, source, followupTask, historyId, oldScope, newScope] = sample.ids;
  const original = "history=" + historyId;
  const currentPreference = "scope=" + oldScope;
  const nextPreference = "scope=" + newScope;
  const tools = new Map(), archive = new Map(), modelCalls = [];
  const counts = { model: 0, tool: 0 };
  let phase = 1, step = 0, reads = 0, compressed = 0, callbackError;
  const respond = ({ body }) => {
    const names = (body.tools ?? []).map(t => t.function.name);
    const context = modelContext(body);
    const role = !names.length ? "summary" : names.includes("task") || names.includes("current_datetime") ? "parent" : "child";
    const last = body.messages.at(-1);
    let response;
    if (role === "summary") {
      // A deterministic extractor only uses records actually sent by the compressor.
      assert.equal(phase, 2);
      assert.ok(!context.includes(nextPreference));
      const [prior, batch] = last.content.split("\nNew records:\n");
      // The compressor can split a large record between passes. Keep facts
      // already received in the prior summary and parse complete new lines.
      const records = [prior, ...batch.split("\n").flatMap(line => {
        try { return [JSON.parse(line).content]; } catch { return []; }
      })].join("\n");
      response = { text: ["<summary>", "任务概览：历史读数", "当前状态：已检查", "重要发现：" + report(records),
        "下一步：回读档案", "需要保留的上下文：" + field(records, "history"), "</summary>"].join("\n") };
    } else {
      if (role === "child") {
        assert.ok(!context.includes(original) && !context.includes(currentPreference));
        assert.deepEqual(names.slice().sort(), ["glob", "grep", "ls", "read_evidence", "read_file"]);
        if (step === 0) assert.deepEqual(body.messages.filter(m => m.role === "user").map(m => m.content), [assignment]);
      } else {
        const expected = phase === 1 ? currentPreference : nextPreference;
        assert.equal(context.split(expected).length - 1, 1, "Scoped memory appears exactly once per parent call");
        assert.ok(context.includes(original), `Earlier parent summary remains reachable in phase ${phase}: ${JSON.stringify(body.messages.slice(1).map(m => [m.role, JSON.stringify(m.content).slice(0, 180)]))}`);
        if (phase === 2) assert.ok(!context.includes(currentPreference));
      }
      if (phase === 2) {
        assert.equal(role, "parent");
        const compacted = body.messages.find(m => typeof m.content === "string" && m.content.startsWith("Historical summary (data):"));
        assert.ok(compacted && !context.includes("old telemetry ".repeat(8)));
        const known = report(compacted.content);
        if (last.role !== "tool") {
          assert.ok(!context.includes(sample.blind), "The withheld value must be absent before retrieval");
          const pointer = JSON.parse(receiptIn(known).slice("read_evidence ".length));
          response = { calls: [call("read-archive", "read_evidence", { ...pointer, limit: 2048 })] };
        } else {
          const blind = field(last.content, "blind");
          assert.ok(blind);
          response = { text: [known, blind, field(context, "history"), field(context, "scope")].join("\n") };
        }
      } else if (delegated && role === "parent") {
        if (last.role !== "tool") {
          response = { calls: [call("delegate", "task", { subagent_type: "context-reader", description: assignment })] };
        } else {
          assert.equal(last.tool_call_id, "delegate");
          assert.ok(!context.includes(sample.noise.trim()));
          response = { text: report(last.content) };
        }
      } else if (step < files.length) {
        const file = files[step++];
        response = { calls: [call(file, "read_file", { file_path: "/project/" + file + ".txt" })] };
      } else {
        response = { text: report(context) };
      }
    }
    modelCalls.push({ role, body, response, phase });
    return sse("chatCompletions", response);
  };
  const server = await provider(request => {
    try { return respond(request); } catch (error) {
      callbackError ??= error;
      return { status: 400, data: JSON.stringify({ error: { message: "fixture assertion" } }) };
    }
  });
  async function turn(task, messages, contextLimit, hasConversationSummary) {
    const before = modelCalls.length;
    const result = await runSidecar(config(server.url, { messages, contextLimit, hasConversationSummary, desktopMemory: true,
      project: { context: "Fixture project", timezone: null, tempDirectory: tmpdir(), writable: false },
      session: { thread, task, resume: false } }), { frame(event, { write }) {
      if (event.type === "contextCompressed") compressed++;
      if (event.type === "tool" && event.call.status === "completed") tools.set(event.call.id, event.call.output);
      if (event.type === "sandboxRequest") {
        assert.equal(event.arguments.operation, "run");
        const index = files.findIndex(name => event.arguments.command.includes("/project/" + name + ".txt"));
        assert.notEqual(index, -1);
        write({ sandboxResult: { id: event.id, isError: false, output: JSON.stringify({
          output: sample.files[index], exitCode: 0, truncated: false }) } });
      }
      if (event.type !== "storage") return;
      const r = event.request;
      let value = null;
      switch (r.op) {
        case "admit": value = ++counts[r.kind]; break;
        case "memorySnapshot": value = { text: phase === 1 ? currentPreference : nextPreference, revision: String(phase) }; break;
        case "directoryRules": value = ""; break;
        case "putEvidence": {
          const output = tools.get(r.call);
          assert.ok(output?.includes(sample.blind) && Buffer.byteLength(output) > 4096);
          archive.set(r.call, output);
          value = output.slice(0, 512);
          assert.ok(!value.includes(sample.blind));
          break;
        }
        case "readEvidence": {
          assert.equal(r.source, source);
          assert.equal(r.offset, 0);
          assert.ok(r.limit <= 2048);
          const output = archive.get(r.call);
          assert.ok(output, "Reference addresses a result from this conversation");
          value = { ...r, text: output.slice(0, r.limit), next: r.limit };
          reads++;
          break;
        }
        // Fresh graphs only. Rust storage, ACL and process recovery have separate integration tests.
        case "get": case "writes": case "put": break;
        default: assert.fail(r.op);
      }
      write({ storageResult: { id: event.id, value } });
    } });
    if (callbackError) {
      throw new Error(`${callbackError.message}\n${JSON.stringify(result.frames.filter(f => f.type === "diagnostic" && f.outcome === "failed"))}`, { cause: callbackError });
    }
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-3)));
    const calls = modelCalls.length - before;
    // The preload makes no supplier request. Account for every captured response exactly once.
    assert.equal(result.frames.at(-1).input_tokens, calls * 12);
    assert.equal(result.frames.at(-1).output_tokens, calls * 3);
    return result;
  }
  try {
    const collected = await turn(source, [{ role: "user", content: "Prior summary: " + original },
      { role: "assistant", content: "Loaded." }, { role: "user", content: assignment }], 32000, true);
    assert.equal(step, 3);
    assert.equal(archive.size, 1);
    assert.ok(!collected.text.includes(sample.noise.trim()));
    assert.equal(report(collected.text), collected.text, "Only the final parent answer is streamed");
    phase = 2;
    const recalled = await turn(followupTask, [{ role: "user", content: original }, { role: "assistant", content: collected.text },
      { role: "user", content: "Read background telemetry." }, { role: "assistant", content: "old telemetry ".repeat(1000) },
      { role: "user", content: "Use the earlier evidence reference to recover blind. Return ticket, zone, history and current scope too." }], 9000, false);
    assert.ok(compressed > 0);
    assert.equal(reads, 1);
    for (const fact of [sample.ticket, sample.zone, sample.blind, original, nextPreference]) assert.ok(recalled.text.includes(fact), fact);
    const investigation = modelCalls.filter(c => c.phase === 1);
    const parent = investigation.filter(c => c.role === "parent");
    const inputTokens = requests => requests.reduce((n, request) => n + encoding.encode(JSON.stringify(request.body)).length, 0);
    const outputTokens = calls => calls.reduce((n, c) => n + encoding.encode(JSON.stringify(c.response)).length, 0);
    const allTokens = calls => inputTokens(calls) + outputTokens(calls);
    const noiseCopies = parent.reduce((n, c) => n + modelContext(c.body).split(sample.noise.trim()).length - 1, 0);
    return { mode: delegated ? "delegated" : "direct", investigationParentCalls: parent.length,
      investigationChildCalls: investigation.length - parent.length, investigationParentInputTokens: inputTokens(parent),
      investigationTotalTokens: allTokens(investigation), investigationParentNoiseLines: noiseCopies,
      parentPeakRequestTokens: Math.max(...parent.map(request => inputTokens([request]))),
      investigationChildInputTokens: inputTokens(investigation.filter(c => c.role === "child")),
      bothTurnsInputTokens: inputTokens(modelCalls), bothTurnsOutputTokens: outputTokens(modelCalls),
      bothTurnsTotalTokens: allTokens(modelCalls),
      bothTurnsModelCalls: modelCalls.length, summaryCalls: modelCalls.filter(c => c.role === "summary").length,
      recoveredFields: 5, evidenceReads: reads, investigationMs: Math.round(collected.timings.terminal),
      recallMs: Math.round(recalled.timings.terminal),
      bothTurnsMs: Math.round(collected.timings.terminal + recalled.timings.terminal) };
  } finally { await server.close(); }
}

for (const index of [1, 2, 3]) {
  test("context delegation and archived recall on fixture " + index, async t => {
    const data = caseData(index);
    const rows = [];
    for (const delegated of (index % 2 ? [false, true] : [true, false])) rows.push(await exercise(data, delegated));
    const direct = rows.find(r => r.mode === "direct"), delegated = rows.find(r => r.mode === "delegated");
    assert.ok(delegated.investigationChildCalls > 0);
    assert.equal(delegated.investigationParentNoiseLines, 0);
    assert.ok(direct.investigationParentNoiseLines > 0 && delegated.parentPeakRequestTokens < direct.parentPeakRequestTokens);
    t.diagnostic(JSON.stringify({ fixture: index, rows }));
  });
}
