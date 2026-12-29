import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";
import { teamSourceProof } from "../dist/test-modules/team-receipt.js";

test("the deployed agent has no remote tokenizer bootstrap", async () => {
  const runtime = await readFile(new URL("../dist/runtime.mjs",import.meta.url),"utf8");
  assert.equal(runtime.includes("tiktoken.pages.dev"),false);
  for (const encoding of ["cl100k_base", "o200k_base", "gpt2"]) assert.ok(runtime.includes(encoding));
});

const request = "第一行\n按“蓝色”继续，保持原文件 😃";
const data = JSON.stringify({teamSourceId:"m-source", request});
const text = "工作指令\n" + data;
const proof = createHash("sha256").update("m-source\n" + request).digest("hex");
for (const [format,payload] of Object.entries({
  chat:{messages:[{role:"user", content:text}]},
  messages:{messages:[{role:"user",content:[{type:"image"},{type:"text",text}]}]},
  responses:{input:[{role:"user",content:[{type:"input_text",text}]}]},
  gemini:{contents:[{role:"user",parts:[{text}]}]},
  wrapped:{request:{contents:[{role:"user",parts:[{text}]}]}},
})) {
  test("team proof uses the exact upstream request in " + format, () => {
    const raw=JSON.stringify(payload);
    assert.equal(teamSourceProof(raw),proof);
    assert.notEqual(teamSourceProof(raw.replace("蓝色","白色")),proof);
    assert.notEqual(teamSourceProof(raw.replace("m-source","m-other")),proof);
    assert.equal(teamSourceProof(raw.replace('"role":"user"','"role":"assistant"')),undefined);
  });
}

test("no receipt from a summary, a quoted string, a tool result or malformed JSON",()=>{
  for(const raw of [
    JSON.stringify({messages:[{role:"user",content:JSON.stringify({history:[data]})}]}),
    JSON.stringify({messages:[{role:"tool",content:data}]}),
    JSON.stringify({messages:[{role:"user",content:'{"teamSourceId":"m-source","summary":"已知"}'}]}),
    '{"teamSourceId":',
  ]) assert.equal(teamSourceProof(raw),undefined);
});

test("a team read precedes the final call and is emitted once for the matching attempt", async t => {
  const server = await provider((_, attempt) => attempt === 1
    ? { status: 429, data: JSON.stringify({ error: { message: "rejected" } }) }
    : sse("chatCompletions", { text: "收到了" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, {
    callSlot: 0, teamRead: true, messages: [{ role: "user", content: text }],
  }));
  const receipts = frames.filter(frame => ["teamRead", "modelCall"].includes(frame.type));
  assert.deepEqual(receipts.map(frame => frame.type), ["modelCall", "teamRead", "modelCall"]);
  assert.equal(receipts[0].report.status, 429);
  assert.deepEqual(receipts[1], { type: "teamRead", proof, startedAtMs: receipts[2].report.startedAtMs });
  assert.equal(receipts[2].report.teamSourceProof, proof);
  assert.equal(server.requests.length, 2);
  assert.ok(server.requests.every(r => !("teamRead" in r.body)));
});

test("a normal conversation containing a team payload emits no team read", async t => {
  const server = await provider(() => sse("chatCompletions", { text: "你好" }));
  t.after(() => server.close());
  const { frames } = await runSidecar(config(server.url, {
    callSlot: 0, messages: [{ role: "user", content: text }],
  }));
  assert.equal(frames.some(frame => frame.type === "teamRead"), false);
});
