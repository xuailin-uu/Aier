// This is an offline sensitivity check, independent of model generation. A
// detected conflict is a reason to recheck, never a corrected answer.
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { createInterface } from "node:readline";
import { join } from "node:path";
import { citationReviewPrompt } from "../../agent-runtime/src/knowledge-review.ts";

const [report, destination] = process.argv.slice(2);
if (!report || !destination) throw Error("Expected a verified report directory and a new diagnostic output path");
const sha = text => createHash("sha256").update(text).digest("hex");
const details = [];
for await (const line of createInterface({input:createReadStream(join(report,"scores.jsonl"),"utf8")})) {
  if (!line) continue;
  const row = JSON.parse(line);
  if (!"BCD".includes(row.g) || !row.m.success) continue;
  if (sha(row.answer) !== row.answerSHA) throw Error("Answer changed for " + row.id);
  const citations = Object.keys(row.refs).map(Number);
  const passages = citations.map(n => ({ ref: "[K" + n + "]", text: row.refs[n].text }));
  // Exclude separate version checks. Supply only originally admitted text
  // and its number, no reference labels, question answers or grading flags.
  const original = "<knowledge>" + JSON.stringify({passages}).replaceAll("<","\\u003c") + "</knowledge>";
  const hint = citationReviewPrompt({ question: "", citations }, original, [], row.answer);
  const review = hint?.startsWith("复核每条结论的引用编号") ?? false;
  details.push({ id:row.id, answerSHA:row.answerSHA, review,
    note:review ? hint : null, audit:row.audit?.finding ?? null });
}
const flagged = details.filter(r => r.review);
const mistakes = details.filter(r => r.audit === "错引已核实");
const summary = { kind:"offlineAssociationReview", eligible:details.length, requested:flagged.length,
  confirmedMisbindings:mistakes.length, caught:mistakes.filter(r=>r.review).length,
  sourceHash:sha(await readFile(new URL("../../agent-runtime/src/knowledge-review.ts",import.meta.url))) };
console.log(JSON.stringify(summary));
await writeFile(destination, JSON.stringify({summary,details},null,2)+"\n",{flag:"wx"});
