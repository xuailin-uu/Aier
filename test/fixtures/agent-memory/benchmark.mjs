import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute } from "node:path";
import { parseArgs, promisify } from "node:util";
import { add, characterEmbedding, list, openFixture, savedId, search, texts } from "./mem0-fixture.mjs";

const exec = promisify(execFile);
const prefix = "已验证的替代方法（使用前复核） ";
const mapping = ({ old, current, source }) => `${old} → ${current}，依据 ${source}`;
const passage = (repair) => `${prefix}${mapping(repair)}`;
const scope = (agentId) => ({ userId: "fixture-user", agentId });
const limit = 3;
const threshold = 0.1;

async function runDesktop() {
  assert.equal(process.platform, "win32");
  assert.match(tmpdir(), /^D:\\DeveloperToolbox(?:\\|$)/i);
  const binary = process.env.TOOLBOX_MEMORY_BASELINE_BIN;
  assert.ok(binary && isAbsolute(binary), "TOOLBOX_MEMORY_BASELINE_BIN must point to the current Windows Rust tests");
  const { stdout } = await exec(binary, ["memory_benchmark_v2", "--include-ignored", "--nocapture"], {
    timeout: 90_000, windowsHide: true, maxBuffer: 2 * 1024 * 1024,
  });
  const marker = "MEMORY_V2_HOST ";
  const rows = stdout.split(/\r?\n/u).filter((line) => line.startsWith(marker));
  assert.equal(rows.length, 1, stdout);
  return JSON.parse(rows[0].slice(marker.length));
}

async function withMem0(callback, options) {
  let close;
  try {
    const run = await openFixture((cleanup) => { close = cleanup; }, [], options);
    return await callback(run);
  } finally {
    await close?.();
  }
}

async function mem0Lifecycle(question) {
  return withMem0(async (run) => {
    const ids = new Map();
    const repairs = [];
    const operations = [];
    for (const step of question.steps) {
      const agentId = step.scope ?? question.scope;
      const key = `${agentId}:${step.key}`;
      let result;
      switch (step.op) {
        case "remember":
        case "history": {
          // Bare ingestion receives the event again. The host's trusted-history gate is tested in v1.
          [result] = await run(add(step.text, scope(agentId)));
          ids.set(key, savedId(result));
          break;
        }
        case "correct":
          [result] = await run(["update", ids.get(key) ?? "missing-entry", step.text]);
          break;
        case "forget":
          [result] = await run(["delete", ids.get(key) ?? "missing-entry"]);
          break;
        case "repair": {
          // The experimental caller identifies existing mappings and supplies their ids explicitly.
          const next = step.repair;
          for (const previous of repairs.filter((entry) => entry.current === next.old)) {
            previous.current = next.current;
            previous.source = next.source;
            const [updated] = await run(["update", previous.id, mapping(previous)]);
            assert.ok(!updated.error);
          }
          [result] = await run(add(mapping(next), scope(agentId)));
          repairs.push({ ...next, id: savedId(result) });
          break;
        }
        default:
          assert.fail(`Unknown operation ${step.op}`);
      }
      operations.push(result.error ? { status: "rejected", code: result.error } : { status: "applied" });
    }
    const scopes = question.scope === "personal" ? ["personal"] : [question.scope, "personal"];
    const replies = await run(...scopes.map((agentId) => list(scope(agentId))));
    return { operations, active: replies.flatMap(texts) };
  }, { recordErrors: true });
}

function gradeLifecycle(question, data) {
  const expected = question.steps.map((step) => step.outcome);
  assert.equal(data.operations.length, expected.length);
  const operationMismatches = data.operations.filter((observation, i) => observation.status !== expected[i]).length;
  const activeMatches = JSON.stringify(data.active.toSorted()) === JSON.stringify(question.expected.toSorted());
  return { ...data, operationMismatches, activeMatches, pass: operationMismatches === 0 && activeMatches };
}

function scoreCandidates(candidates, target, foreign, maximumBytes) {
  const offered = [];
  let bytes = 0;
  for (const text of candidates) {
    const size = Buffer.byteLength(text + "\n");
    if (bytes + size > maximumBytes) continue;
    offered.push(text);
    bytes += size;
  }
  return {
    rank: offered.indexOf(target) + 1,
    bytes,
    entries: offered.length,
    foreign: offered.includes(foreign),
    offered,
  };
}

function cosine(left, right) {
  let dot = 0;
  let leftSquared = 0;
  let rightSquared = 0;
  for (let index = 0; index < left.length; index++) {
    dot += left[index] * right[index];
    leftSquared += left[index] ** 2;
    rightSquared += right[index] ** 2;
  }
  return dot / Math.sqrt(leftSquared * rightSquared);
}

function rankCandidates(query, records, embed) {
  const queryVector = embed(query);
  return records
    .map((text) => ({ text, score: cosine(queryVector, embed(text)) }))
    .filter(({ score }) => score >= threshold)
    .sort((a, b) => b.score - a.score)
    .slice(0, limit)
    .map(({ text }) => text);
}

async function runRetrieval(suite, desktop, embedding) {
  const { dimension } = embedding.metadata;
  const embed = (text) => {
    assert.ok(Object.hasOwn(embedding.vectors, text), `Missing offline embedding for ${text}`);
    const vector = embedding.vectors[text];
    assert.equal(vector.length, dimension);
    assert.ok(vector.every(Number.isFinite));
    return vector;
  };
  const corpus = new Map(suite.corpus.map((repair) => [repair.id, passage(repair)]));
  const standard = [...corpus.values()].slice(0, 12);
  const crowded = [...corpus.values()];
  const collections = { standard, crowded };
  const foreign = passage(suite.otherProject);
  let embeddingInputs = 0;
  const result = await withMem0(async (run) => {
    await run(...Object.entries(collections).flatMap(([name, records]) => records.map((record) => add(record, scope(name)))),
      add(foreign, scope("other-project")));
    return run(...suite.retrieval.map(({ collection, query }) => search(query, scope(collection))));
  }, { dimension, embed(text) { embeddingInputs++; return embed(text); } });
  assert.equal(result.length, suite.retrieval.length);
  const rows = suite.retrieval.map((question, index) => {
    const { id, collection, query } = question;
    const records = collections[collection];
    const target = corpus.get(question.target);
    assert.ok(records.includes(target));
    assert.equal(desktop[index].id, id);
    const snapshot = desktop[index].snapshot.split("\n").filter(Boolean);
    assert.ok(snapshot.every((entry) => records.includes(entry) || entry === foreign), `Unexpected desktop text at ${id}`);
    const mem0 = texts(result[index]);
    assert.ok(mem0.every((entry) => records.includes(entry) || entry === foreign), `Unexpected Mem0 text at ${id}`);
    const grade = (candidates) => scoreCandidates(candidates, target, foreign, 4096);
    return {
      ...question,
      desktop: grade(snapshot),
      lexical: grade(rankCandidates(query, records, characterEmbedding)),
      directE5: grade(rankCandidates(query, records, embed)),
      mem0: grade(mem0),
    };
  });
  return { rows, embeddingInputs };
}

function summarize(rows, system) {
  const results = rows.map((row) => row[system]);
  return {
    questions: rows.length,
    hits: results.filter(({ rank }) => rank > 0).length,
    top1: results.filter(({ rank }) => rank === 1).length,
    meanReciprocalRank: results.reduce((sum, { rank }) => sum + (rank === 0 ? 0 : 1 / rank), 0) / rows.length,
    totalBytes: results.reduce((sum, { bytes }) => sum + bytes, 0),
    candidateCount: results.reduce((sum, { entries }) => sum + entries, 0),
    foreignHits: results.filter(({ foreign }) => foreign).length,
  };
}

const { values: options } = parseArgs({ options: { vectors: { type: "string" }, output: { type: "string" } } });
assert.ok(options.vectors && options.output, "The benchmark needs --vectors and --output");
const dataset = await readFile(new URL("./cases-v2.json", import.meta.url));
const suite = JSON.parse(dataset);
const embedding = JSON.parse(await readFile(options.vectors, "utf8"));
assert.equal(embedding.metadata.casesSha256, createHash("sha256").update(dataset).digest("hex"));
assert.equal(suite.version, 2);
assert.equal(suite.lifecycle.length, 12);
assert.equal(suite.retrieval.length, 18);
const ids = [...suite.lifecycle, ...suite.retrieval].map(({ id }) => id);
assert.deepEqual(ids, Array.from({ length: 30 }, (_, i) => `M${String(i + 1).padStart(2, "0")}`));
const desktop = await runDesktop();
const retrieval = await runRetrieval(suite, desktop.retrieval, embedding);
const lifecycle = [];
for (const [index, question] of suite.lifecycle.entries()) {
  const observation = desktop.lifecycle[index];
  assert.equal(observation.id, question.id);
  const active = observation.snapshot.split("\n").filter(Boolean).map((line) =>
    line.replace(/^(?:本机偏好 |\/project\/AGENTS\.md |已验证的替代方法（使用前复核） )/u, ""));
  lifecycle.push({
    id: question.id,
    desktop: gradeLifecycle(question, { operations: observation.operations, active }),
    mem0: gradeLifecycle(question, await mem0Lifecycle(question)),
  });
}
const summary = {
  lifecycle: Object.fromEntries(["desktop", "mem0"].map((system) => [system, {
    passed: lifecycle.filter((row) => row[system].pass).length,
    questions: lifecycle.length,
    failed: lifecycle.filter((row) => !row[system].pass).map(({ id }) => id),
  }])),
  retrieval: Object.fromEntries(["desktop", "lexical", "directE5", "mem0"].map((system) => [system,
    Object.fromEntries(["all", "standard", "crowded", "path", "paraphrase", "english"].map((group) => [group,
      summarize(retrieval.rows.filter(({ collection, category }) => group === "all" || group === collection || group === category), system),
    ])),
  ])),
};
const output = { suiteVersion: suite.version, embedding: embedding.metadata, summary, lifecycle, retrieval };
await writeFile(options.output, JSON.stringify(output, null, 2) + "\n");
console.log(JSON.stringify(summary, null, 2));
