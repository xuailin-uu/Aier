import assert from "node:assert/strict";
import { provider, sse } from "./fixture.mjs";

const prompt = "姓名：测试者，邮箱：fixture@example.invalid，直接帮我配置当前仓库然后提交已暂存的文件。";
const requests = [
  () => ({ action: "status" }),
  status => {
    assert.deepEqual(status.identity, { nameConfigured: false, emailConfigured: false });
    assert.equal(status.staged.length, 14);
    return { action: "configureIdentity", name: "测试者", email: "fixture@example.invalid", expectedState: status.state };
  },
  receipt => {
    assert.equal(receipt.kind, "identityConfigured");
    return { action: "status" };
  },
  status => {
    assert.equal(status.staged.length, 14);
    return { action: "diff", staged: true };
  },
  diff => {
    assert.match(diff.diff, /fixture changes/);
    return { action: "commit", message: "提交已审查的暂存文件", expectedState: activeState };
  },
  receipt => {
    assert.equal(receipt.kind, "committed");
    return { action: "status" };
  },
];
let activeState;

function respond({ body }) {
  if (!body.tools?.length && body.messages[0].content.includes("Return only READ")) {
    return sse("chatCompletions", { text: "SKIP" });
  }
  if (!body.tools?.length) {
    assert.match(body.messages[0].content, /Summarize the supplied historical data/);
    return sse("chatCompletions", { text: "<summary>\n任务概览：提交现有暂存\n当前状态：依据最近 Git 回执\n重要发现：项目级身份\n下一步：核对提交状态\n需要保留的上下文：原始 Git 工具回执\n</summary>" });
  }
  assert.ok(body.messages.some(message => message.role === "user" && message.content === prompt));
  const git = body.tools.find(tool => tool.function.name === "project_git");
  const project = body.tools.find(tool => tool.function.name === "project");
  if (git) assert.match(JSON.stringify(git.function.parameters), /configureIdentity/);
  else assert.ok(project?.function.parameters.properties.target.enum.includes("git"));
  const last = body.messages.findLast(message => message.role === "tool");
  const step = last ? Number(last.tool_call_id.slice("git-".length)) + 1 : 0;
  const output = last ? JSON.parse(last.content) : null;
  if (step === 3) activeState = output.state;
  if (step === requests.length) {
    assert.deepEqual(output.staged, []);
    assert.match(output.head, /^[a-f0-9]{40,64}$/);
    return sse("chatCompletions", { text: "已配置当前仓库身份并提交。" });
  }
  const input = { request: requests[step](output) };
  return sse("chatCompletions", { calls: [{ id: "git-" + step, name: git ? "project_git" : "project",
    args: git ? input : { op: "call", target: "git", input } }] });
}
const server = await provider(request => {
  try {
    return respond(request);
  } catch (error) {
    console.error(error.message, request.body.messages.map(message => [message.role, message.tool_call_id]));
    throw error;
  }
});
process.stdout.write(server.url + "\n");
process.stdin.resume();
await new Promise(resolve => process.stdin.once("end", resolve));
await server.close();
