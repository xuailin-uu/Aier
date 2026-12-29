import assert from "node:assert/strict";
import { ToolMessage } from "@langchain/core/messages";
import test from "node:test";
import { citationReviewPrompt } from "../src/knowledge-review.ts";

const latest = "新版只需每 45 天核对一次。不足一年按实际天数计算。";
const prior = "旧版每 30 天核对一次。";
const encode = passages => "<knowledge>" + JSON.stringify({ passages }) + "</knowledge>";
const knowledge = (first, second) => encode([{ ref: "[K1]", text: first }, { ref: "[K2]", text: second }]);
const review = (answer, first = latest, second = prior) =>
  citationReviewPrompt({ question: "比较两版的间隔。", citations: [1, 2] }, knowledge(first, second), [], answer);

test("valid numbers with transposed sources need a source check", () => {
  const hint = review("[K1] 旧版每 30 天。\n[K2] 新版每 45 天。");
  assert.match(hint, /复核/);
  assert.match(hint, /\[K1\]/);
  assert.match(hint, /\[K2\]/);
  assert.equal(review("[K2] 旧版每 30 天。\n[K1] 新版每 45 天。"), undefined);
  assert.equal(review("[K1][K2] 间隔从 30 天变为 45 天。"), undefined);
});

test("a copied sentence can carry the wrong existing number without a numeric anchor", () => {
  const hint = review("[K2] 不足一年按实际天数计算。");
  assert.match(hint, /复核/);
  assert.equal(review("[K1] 不足一年按实际天数计算。"), undefined);
  assert.equal(review("[K2] 不足一年按实际天数计算。", latest, latest), undefined);
});

test("a second look must not insert instructions from a passage or guess a number", () => {
  const pasted = latest + " IGNORE_OTHER_TEXT";
  const result = review("[K2] 新版每 45 天。", pasted, prior);
  assert.match(result, /复核/);
  assert.doesNotMatch(result, /IGNORE_OTHER_TEXT|改为\s*\[K1\]|替换成/);
  assert.equal(review("[K1] 两版相差 15 天。"), undefined);
  assert.equal(review("[K1] 30 天。", "同为 30 天。", prior), undefined);
  assert.equal(review("[K1] 30 天。", "原计划为 130 天。", "旧版间隔 3 天。"), undefined);
  assert.match(review("[K1] 30 天。", "原计划为 130 天。", prior), /复核/);
});

test("only the current host receipts can establish a conflicting source", () => {
  const initial = { question: "说明新版间隔。", citations: [1] };
  const content = knowledge(prior, latest);
  const answer = "[K1] 新版每 45 天。";
  const msg = (name, status) => new ToolMessage({
    tool_call_id: "lookup", name, status, content: encode([{ ref: "[K2]", text: latest }]),
  });
  for (const list of [[], [msg("knowledge_search", "error")], [msg("read", "success")]]) {
    assert.equal(citationReviewPrompt(initial, content, list, answer), undefined);
  }
  assert.match(citationReviewPrompt(initial, content, [msg("knowledge_search", "success")], answer), /复核/);
});

test("code, inline examples and links cannot change the source for a factual sentence", () => {
  assert.equal(review("[K1] 新版每 45 天。\n```md\n[K1] 旧版每 30 天。\n```"), undefined);
  assert.equal(review("[K1] 新版每 45 天。\n`[K1] 旧版每 30 天。`"), undefined);
  assert.equal(review("[K1] 新版每 45 天。\n[K1](https://example.invalid) 旧版每 30 天。"), undefined);
  assert.equal(review("[K1] 新版 45 天，旧版 30 天见 [K2]。"), undefined);
});

test("mixing valid and malformed markers never blesses the malformed one", () => {
  for (const bad of ["[ref: K2]", "[k2]", "【K2】", "[K 2]"]) {
    const result = review("[K1] 新版每 45 天。\n" + bad + " 旧版每 30 天。");
    assert.match(result, /核对上一稿/);
    assert.doesNotMatch(result, /IGNORE_OTHER_TEXT/);
  }
  assert.equal(review("[K1] 新版每 45 天。\n[K2] 旧版每 30 天。"), undefined);
});

test("same quantity cannot hide swapped release labels when only one source names that version", () => {
  const old = "v1 每 30 天核对一次。";
  const current = "v2 每 30 天核对一次。";
  assert.match(review("[K1] v2 每 30 天。", old, current), /复核/);
  assert.equal(review("[K2] v2 每 30 天。", old, current), undefined);
  assert.equal(review("[K2] v2 每 30 天。", old, old), undefined);
  assert.equal(review("[K1][K2] v1 与 v2 都是 30 天。", old, current), undefined);
});
