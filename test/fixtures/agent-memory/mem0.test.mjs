import assert from "node:assert/strict";
import { test } from "node:test";
import suite from "./cases.json" with { type: "json" };
import {
  add, list, openFixture as openMemory, otherProject, personal, project, savedId, search, texts,
} from "./mem0-fixture.mjs";

const openFixture = (t, facts) => openMemory((cleanup) => t.after(cleanup), facts);

function memoryCase(id, run) {
  const question = suite.cases[id];
  test(`Mem0 ${id} ${question.title}`, { timeout: 90_000 }, (t) => run(t, question));
}

memoryCase("M01", async (t, { fact, query }) => {
  const run = await openFixture(t);
  const id = savedId((await run(add(fact)))[0]);
  const [stored, recalled] = await run(list(), search(query));
  assert.equal(savedId(stored), id);
  assert.deepEqual(texts(recalled), [fact]);
});

memoryCase("M02", async (t, { old, current, query }) => {
  const run = await openFixture(t);
  const id = savedId((await run(add(old)))[0]);
  await run(["update", id, current]);
  const [stored, recalled] = await run(list(), search(query));
  assert.equal(savedId(stored), id);
  assert.deepEqual(texts(stored), [current]);
  assert.deepEqual(texts(recalled), [current]);
});

memoryCase("M03", async (t, { fact, query }) => {
  const run = await openFixture(t);
  const id = savedId((await run(add(fact, personal)))[0]);
  assert.deepEqual(texts((await run(search(query, personal)))[0]), [fact]);
  await run(["delete", id]);
  const [stored, recalled] = await run(list(personal), search(query, personal));
  assert.deepEqual(texts(stored), []);
  assert.deepEqual(texts(recalled), []);
});

memoryCase("M04", async (t, question) => {
  const run = await openFixture(t);
  await run(add(question.projectA), add(question.projectB, otherProject), add(question.personal, personal));
  const [a, b, shared] = await run(
    search(question.query), search(question.query, otherProject), search(question.query, personal),
  );
  assert.deepEqual(texts(a), [question.projectA]);
  assert.deepEqual(texts(b), [question.projectB]);
  assert.deepEqual(texts(shared), [question.personal]);
  const [unknown] = await run(list({ ...project, userId: "other-user" }));
  assert.deepEqual(texts(unknown), []);
});

memoryCase("M05", async (t, { original, intermediate, current, queries, distractors }) => {
  const run = await openFixture(t);
  const initial = `${original} → ${intermediate}`;
  const latest = `${original} → ${current}`;
  const id = savedId((await run(add(initial)))[0]);
  assert.deepEqual(texts((await run(list()))[0]), [initial]);
  await run(["update", id, latest], add(`${intermediate} → ${current}`));
  const [stored, foreign, ...clean] = await run(list(), list(otherProject), ...queries.map((query) => search(query)));
  assert.deepEqual(texts(stored).sort(), [latest, `${intermediate} → ${current}`].sort());
  assert.deepEqual(texts(foreign), []);
  assert.ok(texts(clean[0]).includes(latest));
  await run(...distractors.map((fact) => add(fact)));
  const noisy = await run(...queries.map((query) => search(query)));
  for (const [corpus, replies] of [["shared", clean], ["with-distractors", noisy]]) {
    for (const [index, reply] of replies.entries()) {
      const result = texts(reply);
      assert.ok(!result.includes(initial));
      t.diagnostic(JSON.stringify({ corpus, query: queries[index], rank: result.indexOf(latest) + 1, result }));
    }
  }
});

memoryCase("M06", async (t, { old, current }) => {
  const run = await openFixture(t, [old, current]);
  await run(add(old, project, true));
  await run(add(current, project, true));
  const [stored] = await run(list());
  assert.deepEqual(texts(stored).sort(), [old, current].sort());
  t.diagnostic("原生 add 保留两条冲突值");
});

memoryCase("M07", async (t, { old, current, stale }) => {
  const run = await openFixture(t);
  const id = savedId((await run(add(old)))[0]);
  await run(["update", id, current]);
  await run(["update", id, stale]);
  const [stored] = await run(list());
  assert.deepEqual(texts(stored), [stale]);
  t.diagnostic("原生 update 接受同一 ID 的迟到写入");
});

memoryCase("M08", async (t, { fact }) => {
  const run = await openFixture(t, [fact, fact]);
  const id = savedId((await run(add(fact, personal, true)))[0]);
  await run(["delete", id]);
  const [history, stored] = await run(["history", id], list(personal));
  assert.ok(JSON.stringify(history).includes(fact), JSON.stringify(history));
  assert.deepEqual(texts(stored), []);
  await run(add(fact, personal, true));
  assert.deepEqual(texts((await run(list(personal)))[0]), [fact]);
  t.diagnostic("原生 delete 后历史仍包含原值，主动重新摄取会恢复旧条目");
});
