import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const name = "create_scheduled_task";
const session = () => ({ task: randomUUID(), thread: randomUUID(), resume: false });
const args = {
  prompt: "搜索最新的 AI 新闻，附上来源链接", webSearch: true,
  rule: { kind: "weekly", weekdays: [1, 5], time: "09:00" }, model: "模型 B",
  generation: { temperature: 0.5, maxTokens: 2048 },
};
function frame(event, { write }) {
  if (event.type === "storage") {
    write({ storageResult: { id: event.id, value: event.request.op === "admit" ? 1 : null } });
  }
  if (event.type === "sandboxRequest") {
    write({ sandboxResult: { id: event.id, output: '{"id":"task-created","nextRun":"2027-01-01T09:00:00+08:00"}', isError: false } });
  }
}
for (const format of ["chatCompletions", "responses", "anthropicMessages"]) {
  test(format + " advertises the schedule tool and round-trips the host receipt", async t => {
    const server = await provider((_, index) => sse(format, index === 1
      ? { calls: [{ id: "schedule-1", name, args }] } : { text: "定时任务已创建" }));
    t.after(() => server.close());
    const { frames, text } = await runSidecar(config(server.url, {
      format, scheduledRun: false, session: session(),
      messages: [{ role: "user", content: "每周一和周五早上九点，用模型 B 搜索最新 AI 新闻，温度 0.5，最大输出 2048。" }],
    }), { frame });
    assert.equal(text, "定时任务已创建");
    assert.ok(server.requests[0].body.tools.some(tool => (tool.function ?? tool).name === name));
    assert.deepEqual(frames.filter(e => e.type === "sandboxRequest").map(e => e.arguments), [args]);
    assert.match(JSON.stringify(server.requests[1].body), /task-created/);
  });
}

test("scheduled execution cannot schedule another run", async t => {
  const server = await provider(() => sse("chatCompletions", { text: "已完成" }));
  t.after(() => server.close());
  const { text } = await runSidecar(config(server.url, { scheduledRun: true, session: session() }), { frame });
  assert.equal(text, "已完成");
  assert.ok(server.requests[0].body.tools.every(tool => tool.function.name !== name));
});
