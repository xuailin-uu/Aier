import assert from "node:assert/strict";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";
import { questionInput } from "../dist/test-modules/tools.js";

const question = { question: "选择交付范围？", options: [
  { label: "单项目", description: "仅处理当前目录" },
  { label: "多项目", description: "同时更新相关项目" },
], recommendedIndex: 0 };

test("clarification requires unique bounded choices and a valid recommendation", () => {
  for (const args of [
    { questions: [] }, { questions: [question, question] },
    { questions: [{ ...question, options: [question.options[0]] }] },
    { questions: [{ ...question, options: Array(3).fill(question.options[0]) }] },
    { questions: [{ ...question, recommendedIndex: 2 }] },
  ]) assert.equal(questionInput.safeParse(args).success, false);
  assert.equal(questionInput.safeParse({ questions: [question] }).success, true);
});

test("answers reach the next model step and a second clarification does not reopen the panel", async t => {
  const server = await provider((_request, n) => sse("chatCompletions", n < 3
    ? { calls: [{ id: "clarify-" + n, name: "ask_user_question", args: { questions: [question] } }] }
    : { text: "完成" }));
  t.after(() => server.close());
  const output = JSON.stringify({ answers: [{ question: question.question, answer: "单项目", source: "choice" }] });
  const { frames, text } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type === "questionRequest") {
      assert.deepEqual(event.questions, [question]);
      assert.equal(event.callId, "clarify-1");
      write({ questionResult: { id: event.id, output, isError: false } });
    }
  } });
  assert.equal(text, "完成");
  assert.equal(frames.filter(f => f.type === "questionRequest").length, 1);
  assert.ok(server.requests[1].body.messages.some(m => m.tool_call_id === "clarify-1" && m.content === output));
});

test("an interactive run can ask 49 distinct batches", async t => {
  const batches = 49;
  const server = await provider((_request, n) => sse("chatCompletions", n <= batches
    ? { calls: [{ id: "batch-" + n, name: "ask_user_question", args: {
      questions: [{ ...question, question: "选择范围 " + n + "？" }],
    } }] }
    : { text: "完成" }));
  t.after(() => server.close());
  const { frames, text } = await runSidecar(config(server.url), { frame(event, { write }) {
    if (event.type === "questionRequest") {
      write({ questionResult: { id: event.id, output: '{"answers":[{"answer":"单项目"}]}', isError: false } });
    }
  } });
  assert.equal(frames.filter(f => f.type === "questionRequest").length, batches);
  assert.equal(text, "完成");
});

for (const format of ["chatCompletions", "responses", "anthropicMessages"]) {
  test(format + " routes an explicit three-question interview through one native call", async t => {
    const questions = ["用途？", "基础？", "目标？"].map(title => ({ ...question, question:title }));
    const server = await provider((_request, n) => sse(format, n === 1
      ? { calls: [{id:"interview",name:"ask_user_question",args:{questions}}] }
      : { text:"从基础概念开始。" }));
    t.after(() => server.close());
    const {frames,text} = await runSidecar(config(server.url,{format,messages:[{role:"user",content:"我现在想对大模型进行相关了解，向我提出 3 个问题来确定更准确的方向"}]}),{
      frame(f,{write}) {
        if (f.type === "questionRequest") {
          assert.deepEqual(f.questions,questions);
          write({questionResult:{id:f.id,output:'{"answers":["学习","入门","实践"]}',isError:false}});
        }
      },
    });
    assert.equal(text,"从基础概念开始。");
    const body=server.requests[0].body;
    assert.deepEqual(body.tools.map(t=>t.function?.name??t.name),["ask_user_question"]);
    assert.deepEqual(body.tool_choice, format === "anthropicMessages" ? {type:"any"} : "required");
    assert.equal(frames.filter(f=>f.type==="questionRequest").length,1);
    assert.ok(server.requests[1].body.tools.length>1);
  });
}

test("an unsolicited inline request for customer input is corrected before completion", async t=>{
  const server=await provider((_request,n)=>sse("chatCompletions", n===1 ? {text:"你希望先学习什么？"}
    : n===2 ? {calls:[{id:"repair",name:"ask_user_question",args:{questions:[question]}}]} : {text:"已收到。"}));
  t.after(()=>server.close());
  const {frames}=await runSidecar(config(server.url),{frame(f,{write}){
    if(f.type==="questionRequest") write({questionResult:{id:f.id,output:"回答",isError:false}});
  }});
  assert.deepEqual(frames.filter(f=>f.type==="textSnapshot").map(f=>f.text),[""]);
  assert.equal(server.requests[1].body.tool_choice,"required");
  assert.equal(frames.filter(f=>f.type==="questionRequest").length,1);
  assert.equal(frames.at(-1).type,"done");
});

for (const format of ["anthropicMessages", "responses", "chatCompletions"]) {
  test(format + " retains the answer before an optional follow-up question", async t => {
    const text = "处理完成，文件已保存。你希望继续吗？";
    const server = await provider(() => sse(format, { text }));
    t.after(() => server.close());
    const result = await runSidecar(config(server.url, { format }));
    assert.equal(result.frames.at(-1).type, "done");
    assert.equal(result.text, text);
    assert.equal(server.requests.length, 1);
    assert.ok(!result.frames.some(frame => frame.type === "textSnapshot"));
  });
}
