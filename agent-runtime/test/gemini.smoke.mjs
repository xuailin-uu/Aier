import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

test("Gemini native SSE, auth, reasoning, tool signature replay and defaults", async t => {
  const server = await provider((_, n) => {
    const parts = n === 1 ? [{ thought:true, text:"检查时间" }, { functionCall:{name:"current_datetime", args:{}}, thoughtSignature:"opaque" }] : [{text:"完成"}];
    return {data:"data: " + JSON.stringify({candidates:[{content:{parts},finishReason:"STOP"}]}) + "\n\n"};
  });
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, { format:"gemini", model:"models/gemini-test", parameters:{temperature:0,generationConfig:{topK:3}} }));
  assert.equal(result.frames.at(-1).type,"done", JSON.stringify(result.frames.at(-1)));
  assert.equal(result.text,"完成", JSON.stringify(result.frames.at(-1)));
  const [first, second] = server.requests;
  assert.equal(first.path,"/fixture/models/gemini-test:streamGenerateContent?alt=sse");
  assert.equal(first.headers["x-goog-api-key"],"test-secret");
  assert.equal(first.headers.authorization,undefined);
  assert.deepEqual(first.body.generationConfig,{temperature:0,topK:3});
  assert.ok(first.body.tools[0].functionDeclarations.length);
  assert.ok(second.body.contents.some(c=>c.parts.some(p=>p.thoughtSignature==="opaque")));
  assert.equal(result.frames.find(f=>f.type==="reasoning")?.text,"检查时间");
});

for (const code of [429, 503, "eof", 401]) {
  test("Gemini SSE retry policy for " + code, async t => {
    const server = await provider((_, n) => {
      const interrupted = code === "eof" && n === 1;
      const data = n === 1 && !interrupted ? { error: { code, message: "private upstream" } }
        : { candidates: [{ content: { parts: [{ text: interrupted ? "已经" : "已经完成" }] },
          ...(!interrupted && { finishReason: "STOP" }) }] };
      return { data: "data: " + JSON.stringify(data) + "\n\n" };
    });
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: "gemini", parameters: {},
      runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(server.requests.length, code === 401 ? 1 : 2);
    assert.doesNotMatch(JSON.stringify(result.frames), /private upstream/);
    if (code === 401) assert.equal(result.frames.at(-1).code, "ai.authentication_failed");
    else {
      assert.equal(result.text, "已经完成");
      assert.deepEqual(result.frames.filter(f => f.type === "reconnecting").map(f => f.attempt), [1, 0]);
    }
  });
}

for (const block of [{ promptFeedback: { blockReason: "SAFETY" } }, { candidates: [{ finishReason: "SAFETY" }] }]) {
  test("Gemini never retries a filtered " + (block.promptFeedback ? "prompt" : "response"), async t => {
    const server = await provider(() => ({ data: "data: " + JSON.stringify(block) + "\n\n" }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format: "gemini", parameters: {},
      runtimeParameters: { RETRY_BASE_MS: 100 } }));
    assert.equal(server.requests.length, 1);
    assert.equal(result.frames.at(-1).code, "ai.content_filtered");
    assert.ok(!result.frames.some(frame => frame.type === "reconnecting" || frame.type === "tool"));
  });
}

test("Responses summary is separate from assistant text", async t => {
  const server = await provider(() => {
    const response = sse("responses",{text:"完成"});
    const type = "response.reasoning_summary_text.delta";
    response.data = "event: "+type+"\ndata: "+JSON.stringify({type,delta:"整理方案",summary_index:0,output_index:0,item_id:"rs_1"})+"\n\n"+response.data;
    return response;
  });
  t.after(()=>server.close());
  const result = await runSidecar(config(server.url,{format:"responses",model:"GPT-5",parameters:{reasoning:{summary:"auto"}}}));
  assert.equal(result.text,"完成");
  assert.equal(result.frames.find(f=>f.type==="reasoning")?.text,"整理方案");
});

for (const [model, deltas] of [
  ["MiniMax-M2", [{content:"<th"},{content:"ink>规划</thi"},{content:"nk>"}]],
  ["qwen3", [{reasoning_content:"规划"}]],
  ["deepseek-v4", [{reasoning:"规划"}]],
  ["glm-4.6", [{reasoning_details:[{text:"规划"},{type:"encrypted",data:"secret"}]}]],
]) test(model+" streams only displayable reasoning separately", async t => {
  const server = await provider(() => {
    const frames = [...deltas,{content:"正文 <think>示例</think>"}].map((delta,i)=>({
      choices:[{index:0,delta:{...delta,...(i===0 ? {role:"assistant"}:{})},finish_reason:i===deltas.length?"stop":null}]
    }));
    return { data:frames.map(frame=>"data: "+JSON.stringify(frame)+"\n\n").join("")+"data: [DONE]\n\n" };
  });
  t.after(()=>server.close());
  const result = await runSidecar(config(server.url,{model}));
  assert.equal(result.frames.at(-1).type,"done");
  assert.equal(result.text,"正文 <think>示例</think>");
  assert.equal(result.frames.filter(f=>f.type==="reasoning").map(f=>f.text).join(""),"规划");
});
