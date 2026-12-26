import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

function messages(items, truncated = false) {
  const response = { id: "resp", object: "response", status: "in_progress", model: "fixture-model", output: [] };
  const events = [];
  const send = (type, data) => events.push("event: " + type + "\ndata: " +
    JSON.stringify({ type, sequence_number: events.length, ...data }) + "\n\n");
  send("response.created", { response });
  for (const [output_index, [phase, ...parts]] of items.entries()) {
    const item = { type: "message", id: "msg_" + output_index, role: "assistant", phase, status: "in_progress", content: [] };
    const index = { output_index, item_id: item.id, content_index: 0 };
    send("response.output_item.added", { output_index, item });
    for (const delta of parts) send("response.output_text.delta", { ...index, delta });
    item.content.push({ type: "output_text", text: parts.join(""), annotations: [] });
    item.status = "completed";
    send("response.output_item.done", { output_index, item });
    response.output.push(item);
  }
  response.status = truncated ? "incomplete" : "completed";
  if (truncated) response.incomplete_details = { reason: "max_output_tokens" };
  response.usage = { input_tokens: 12, output_tokens: 3, total_tokens: 15 };
  send("response." + response.status, { response });
  return { data: events.join("") };
}

async function run(t, respond, parameters = {}) {
  const server = await provider(respond);
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format: "responses", parameters }));
  assert.equal(result.frames.at(-1).type, "done", JSON.stringify(result.frames.at(-1)));
  return { ...result, requests: server.requests };
}

test("Responses separates independent commentary and final messages, preserving text deltas and existing breaks", async t => {
  const result = await run(t, () => messages([
    ["commentary", "正在", "读取。", "下一句。"],
    ["commentary", "", "已读", "取。\n\n"],
    ["commentary", "已核对。"],
    ["final_answer", "完成", "。"],
  ]));
  assert.equal(result.text, "正在读取。下一句。\n\n已读取。\n\n已核对。\n\n完成。");
});

for (const streamed of [0, 1]) {
  test("Responses fills only missing trailing messages when " + streamed + " items streamed", async t => {
    const result = await run(t, () => {
      const { data } = messages([["commentary", "处理。"], ["final_answer", "最终答复。"]]);
      return { data: data.split("\n\n").filter(line => line.startsWith("event: response.completed")
        || (streamed && line.includes('"output_index":0'))).join("\n\n") };
    });
    assert.equal(result.text, "处理。\n\n最终答复。");
    assert.equal(result.requests.length, 1);
  });
}

test("a terminal message fills an exact streamed prefix without duplicating deltas", async t => {
  const result = await run(t, () => {
    const { data } = messages([["final_answer", "第一", "段。", "\n\n第二段。"]]);
    return { data: data.split("\n\n").filter(line => !line.includes('"delta":"\\n\\n第二段。"')).join("\n\n") };
  });
  assert.equal(result.text, "第一段。\n\n第二段。");
  assert.equal(result.requests.length, 1);
});

test("a filtered terminal frame cannot supply missing deltas", async t => {
  const { data } = messages([["final_answer", "filtered-text"]], true);
  const server = await provider(() => ({
    data: data.slice(data.indexOf("event: response.incomplete")).replace("max_output_tokens", "content_filter"),
  }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format: "responses" }));
  assert.equal(result.frames.at(-1).code, "ai.content_filtered");
  assert.equal(result.text, "");
  assert.equal(server.requests.length, 1);
});

test("Responses leaves unlabelled fragments, code and single-line final answers unchanged", async t => {
  const result = await run(t, () => messages([
    [undefined, "hello"], [undefined, " world\n"],
    ["commentary", "```js\nconst name = '"], ["final_answer", "ok';\n```\n"],
    ["final_answer", "A。B。", "C。"],
  ]));
  assert.equal(result.text, "hello world\n```js\nconst name = 'ok';\n```\nA。B。C。");
});

test("Responses preserves structured output across message items", async t => {
  const result = await run(t, () => messages([["commentary", '{"a":"'], ["final_answer", 'b"}']]),
    { text: { format: { type: "json_object" } } });
  assert.equal(result.text, '{"a":"b"}');
});

test("Responses sends the visible paragraphs as the draft and keeps the continuation anchor exact", async t => {
  const result = await run(t, (_, n) => n === 1
    ? messages([["commentary", "已读取。"], ["final_answer", "还需要"]], true)
    : sse("responses", { text: "还需要核对。" }));
  assert.equal(result.requests.length, 2);
  assert.ok(JSON.stringify(result.requests[1].body.input).includes("已读取。\\n\\n还需要"));
  assert.equal(result.text, "已读取。\n\n还需要核对。");
});
